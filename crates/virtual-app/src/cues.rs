//! Carrying out cues and snapshot recalls in the running show.
//!
//! When a cue fires is `virtual_core::cue`'s business. What it does goes
//! through the same journaled paths as the operator's own hands.

use std::time::Instant;

use virtual_core::cue::{CueAction, CueControl};
use virtual_core::{ClockSource, ControlTarget, ControlUpdate};
use virtual_media::{CLIPS_PER_DECK, ClipAddress, DeckId, DeckTransport, FourDeckMixer};
use virtual_session::{CommandOperation, CommandOrigin};

use crate::mix::{Fade, Mix};
use crate::structural::StructuralSnapshot;
use crate::ui::UiState;
use crate::{State, performance_control_snapshot};

/// Seconds between the points a long fade leaves in the journal, so that a
/// recovered session is never far from the look it was in.
const FADE_JOURNAL_SECONDS: f64 = 1.0;

/// A fade under way, and what the journal knows of it.
pub(crate) struct RunningFade {
    pub fade: Fade,
    origin: CommandOrigin,
    journaled: Mix,
    journaled_at: f64,
    last_step: f64,
}

/// Follows the armed timeline, to tell which frames playback has run through.
#[derive(Default)]
pub(crate) struct TimelineWatch {
    last: Option<u64>,
    rolling: bool,
}

impl TimelineWatch {
    /// The stretch just played, as `from..to`. The frame playback starts on is
    /// part of it. A jump is not playback: only the frame it lands on counts.
    fn stretch(&mut self, armed: bool, rolling: bool, frame: u64, fps: f64) -> Option<(u64, u64)> {
        let was_rolling = std::mem::replace(&mut self.rolling, armed && rolling);
        if !armed {
            self.last = None;
            return None;
        }
        let advanced = self
            .last
            .filter(|last| frame > *last && (frame - last) as f64 <= fps);
        let playing = rolling || (was_rolling && advanced.is_some());
        if !playing {
            // Paused: starting again from this same frame does not replay it.
            self.last = self.last.filter(|last| *last == frame);
            return None;
        }
        if self.last == Some(frame) {
            return None;
        }
        self.last = Some(frame);
        Some((advanced.map_or(frame, |last| last + 1), frame + 1))
    }

    /// Playback was started at `frame` by a cue, which must not call itself.
    fn started_at(&mut self, frame: u64) {
        self.last = Some(frame);
        self.rolling = true;
    }
}

impl State {
    fn show_seconds(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.performance_started)
            .as_secs_f64()
    }

    pub(crate) fn process_cues(&mut self, now: Instant) {
        self.step_fade(now);
        let seconds = self.show_seconds(now);
        let editor = &self.ui.session_editor;
        let fps = self.ui.sequence.rate().fps();
        let cues = &mut self.ui.cues;
        let played = cues.timeline.stretch(
            editor.armed,
            editor.playing && editor.shuttle > 0.0,
            editor.frame,
            fps,
        );
        cues.runner.settle(&cues.list);
        for id in cues.runner.tick(&cues.list, self.tempo, seconds, played) {
            self.fire_cue(id, now);
        }
    }

    /// The operator's cue controls. Already journaled by the control gateway.
    pub(crate) fn cue_control(&mut self, control: CueControl, now: Instant) {
        let seconds = self.show_seconds(now);
        let cues = &mut self.ui.cues;
        let was_held = cues.runner.held();
        if let Err(message) = cues
            .runner
            .control(control, &cues.list, self.tempo, seconds)
        {
            cues.status = message.to_owned();
            return;
        }
        cues.status.clear();
        let held = cues.runner.held();
        let editor = &mut self.ui.session_editor;
        if held && !was_held {
            if editor.armed && editor.playing && !cues.rehearse {
                editor.playing = false;
                editor.seek_requested = true;
                cues.resume_timeline = true;
            }
        } else if was_held && !held {
            let resume = std::mem::take(&mut cues.resume_timeline);
            if resume && editor.armed && control != CueControl::Cancel {
                editor.playing = true;
                editor.last_tick = None;
                editor.seek_requested = true;
            }
        }
        if control == CueControl::Cancel {
            self.stop_fade(now);
        }
    }

    pub(crate) fn stand_by_cue(&mut self, id: u64, now: Instant) {
        let cues = &mut self.ui.cues;
        cues.runner.stand_by(&cues.list, id);
        if cues.runner.standby() == Some(id) {
            self.record_show_operation(
                CommandOrigin::Operator,
                now,
                CommandOperation::External {
                    kind: "cue_standby".to_owned(),
                    payload: serde_json::json!({ "id": id }),
                },
            );
        }
    }

    fn fire_cue(&mut self, id: u64, now: Instant) {
        let Some(cue) = self.ui.cues.list.get(id).cloned() else {
            return;
        };
        let origin = CommandOrigin::Automation(format!("cue {}", cue.number));
        let rehearse = self.ui.cues.rehearse;
        self.record_show_operation(
            origin.clone(),
            now,
            CommandOperation::External {
                kind: if rehearse {
                    "cue_rehearsed"
                } else {
                    "cue_fired"
                }
                .to_owned(),
                payload: serde_json::json!({
                    "id": cue.id, "number": cue.number, "name": cue.name,
                }),
            },
        );
        let mut problems = Vec::new();
        if !rehearse {
            for action in &cue.actions {
                if let Err(problem) = self.run_cue_action(*action, cue.fade, &origin, now) {
                    problems.push(problem);
                }
            }
        }
        let seconds = self.show_seconds(now);
        self.ui.cues.note(&cue, seconds, rehearse, &problems);
        self.window.request_redraw();
    }

    fn run_cue_action(
        &mut self,
        action: CueAction,
        fade: f32,
        origin: &CommandOrigin,
        now: Instant,
    ) -> Result<(), String> {
        match action {
            CueAction::LaunchClip { deck, slot } => {
                let deck = crate::deck_id(deck).ok_or("There is no such deck")?;
                let slot = usize::from(slot);
                self.launch_for_cue(&[ClipAddress { deck, slot }], origin, now)
            }
            CueAction::LaunchScene { slot } => {
                let scene = DeckId::ALL.map(|deck| ClipAddress {
                    deck,
                    slot: usize::from(slot),
                });
                self.launch_for_cue(&scene, origin, now)
            }
            CueAction::GeneratorLook { deck, id } => {
                let deck = crate::deck_id(deck).ok_or("There is no such deck")?;
                if self.ui.session_editor.armed {
                    return Err("The timeline has the decks".to_owned());
                }
                let look = self
                    .ui
                    .generator_studio
                    .look(id)
                    .ok_or("The generator look was deleted")?
                    .clone();
                self.record_show_operation(
                    origin.clone(),
                    now,
                    CommandOperation::SetParameter {
                        path: format!("deck.{}.generator", deck.index()),
                        value: virtual_graph::ParameterValue::Text(
                            look.settings.pattern.id().to_owned(),
                        ),
                    },
                );
                self.launches.cancel(deck);
                match &mut self.mixer.deck_mut(deck).state {
                    // Already generating: change over without a restart.
                    virtual_media::DeckState::Generator(settings) => *settings = look.settings,
                    _ => self.connect_generator(deck, look.settings),
                }
                Ok(())
            }
            CueAction::Snapshot { id } => {
                self.recall_snapshot(id, f64::from(fade), origin.clone(), now)
            }
            CueAction::Blackout { on } => {
                self.dispatch_control_update(
                    ControlUpdate {
                        target: ControlTarget::MasterBlackout,
                        value: f32::from(on),
                    },
                    origin.clone(),
                    now,
                );
                Ok(())
            }
            CueAction::Freeze { on } => {
                self.dispatch_control_update(
                    ControlUpdate {
                        target: ControlTarget::MasterFreeze,
                        value: f32::from(on),
                    },
                    origin.clone(),
                    now,
                );
                Ok(())
            }
            CueAction::Tempo { bpm } => {
                if self.ui.midi_clock_source == ClockSource::MidiInput
                    && self.midi_clock.source().is_some()
                {
                    return Err("The tempo follows the MIDI clock".to_owned());
                }
                self.apply_tempo(bpm, origin.clone(), now);
                Ok(())
            }
            CueAction::TimelinePlay { from } => {
                let duration = self.ui.sequence.duration();
                let editor = &mut self.ui.session_editor;
                let frame = match from {
                    Some(frame) => frame,
                    // At the end there is nothing left to play from there.
                    None if editor.frame >= duration => 0,
                    None => editor.frame,
                };
                if frame >= duration {
                    return Err("The timeline ends before that frame".to_owned());
                }
                editor.frame = frame;
                editor.fractional = 0.0;
                editor.audio_frame = None;
                editor.last_tick = None;
                editor.shuttle = 1.0;
                editor.armed = true;
                editor.playing = true;
                editor.seek_requested = true;
                self.ui.cues.timeline.started_at(frame);
                Ok(())
            }
            CueAction::TimelineStop => {
                self.release_timeline();
                Ok(())
            }
        }
    }

    /// Launch now: the cue has already waited for its own beat or bar.
    fn launch_for_cue(
        &mut self,
        addresses: &[ClipAddress],
        origin: &CommandOrigin,
        now: Instant,
    ) -> Result<(), String> {
        if self.ui.session_editor.armed {
            return Err("The timeline has the decks".to_owned());
        }
        let ready: Vec<_> = addresses
            .iter()
            .copied()
            .filter(|address| self.clips.movie(*address).is_some())
            .collect();
        let Some(first) = ready.first() else {
            return Err("There is no clip to launch".to_owned());
        };
        let slot = first.slot as u8;
        let (operation, target) = if addresses.len() == 1 {
            let deck = first.deck.index() as u8;
            (
                CommandOperation::LaunchClip { deck, slot },
                ControlTarget::ClipLaunch { deck, slot },
            )
        } else {
            (
                CommandOperation::LaunchScene { slot },
                ControlTarget::SceneLaunch(slot),
            )
        };
        self.record_show_operation(origin.clone(), now, operation);
        for address in ready {
            self.launches.cancel(address.deck);
            self.launch_clip(address);
        }
        self.publish_osc_control(ControlUpdate { target, value: 1.0 });
        Ok(())
    }

    pub(crate) fn recall_snapshot_at(&mut self, index: usize, now: Instant) {
        let result = match self.ui.cues.snapshots.get(index) {
            Some(snapshot) => {
                let id = snapshot.id;
                let seconds = f64::from(self.ui.cues.recall_seconds);
                let origin = CommandOrigin::Automation(format!("snapshot {}", index + 1));
                self.recall_snapshot(id, seconds, origin, now)
            }
            None => Err(format!("There is no snapshot {}", index + 1)),
        };
        if let Err(error) = result {
            self.ui.cues.status = error;
        }
    }

    pub(crate) fn recall_snapshot(
        &mut self,
        id: u64,
        seconds: f64,
        origin: CommandOrigin,
        now: Instant,
    ) -> Result<(), String> {
        let snapshot = self
            .ui
            .cues
            .snapshots
            .iter()
            .find(|snapshot| snapshot.id == id)
            .cloned()
            .ok_or("Its snapshot no longer exists")?;
        // A new recall takes over from wherever the last one has got to.
        self.stop_fade(now);
        self.record_show_operation(
            origin.clone(),
            now,
            CommandOperation::External {
                kind: "snapshot_recall".to_owned(),
                payload: serde_json::json!({
                    "id": id, "name": snapshot.name, "seconds": seconds,
                }),
            },
        );
        let current = Mix::capture(&self.ui, &self.mixer);
        let target = snapshot.mix.within(snapshot.scope, &current);
        if seconds <= 0.0 {
            target.apply(&mut self.ui, &mut self.mixer);
            self.journal_mix(&current, &target, &origin, now);
            return Ok(());
        }
        let fade = Fade::new(snapshot.name, &current, target, seconds);
        let start = fade.begin();
        start.apply(&mut self.ui, &mut self.mixer);
        self.journal_mix(&current, &start, &origin, now);
        let at = self.show_seconds(now);
        self.ui.cues.fade = Some(RunningFade {
            fade,
            origin,
            journaled: start,
            journaled_at: at,
            last_step: at,
        });
        Ok(())
    }

    fn step_fade(&mut self, now: Instant) {
        let seconds = self.show_seconds(now);
        let Some(mut running) = self.ui.cues.fade.take() else {
            return;
        };
        let elapsed = seconds - std::mem::replace(&mut running.last_step, seconds);
        if self.ui.cues.runner.held() {
            self.ui.cues.fade = Some(running);
            return;
        }
        let current = Mix::capture(&self.ui, &self.mixer);
        let (next, arrived) = running.fade.step(&current, elapsed);
        next.apply(&mut self.ui, &mut self.mixer);
        if arrived || seconds - running.journaled_at >= FADE_JOURNAL_SECONDS {
            self.journal_mix(&running.journaled, &next, &running.origin, now);
            running.journaled = next;
            running.journaled_at = seconds;
        }
        if !arrived {
            self.ui.cues.fade = Some(running);
        }
    }

    /// Leave a running fade where it is.
    fn stop_fade(&mut self, now: Instant) {
        if let Some(running) = self.ui.cues.fade.take() {
            let current = Mix::capture(&self.ui, &self.mixer);
            self.journal_mix(&running.journaled, &current, &running.origin, now);
        }
    }

    /// Record everything that differs between two mixes. `after` is the one
    /// the mixer holds, before and after this call.
    fn journal_mix(&mut self, before: &Mix, after: &Mix, origin: &CommandOrigin, now: Instant) {
        if before == after {
            return;
        }
        let (operations, changed) = mix_operations(
            &mut self.ui,
            &mut self.mixer,
            &self.transports,
            before,
            after,
        );
        for operation in operations {
            self.record_show_operation(origin.clone(), now, operation);
        }
        for (target, value) in changed {
            self.publish_osc_control(ControlUpdate { target, value });
        }
    }
}

/// The commands that take a session from one mix to another, and the controls
/// that changed on the way. Leaves the mixer holding `after`.
fn mix_operations(
    ui: &mut UiState,
    mixer: &mut FourDeckMixer,
    transports: &[DeckTransport; 4],
    before: &Mix,
    after: &Mix,
) -> (Vec<CommandOperation>, Vec<(ControlTarget, f32)>) {
    // The journal knows the operator's mutes, never the timeline's.
    let shown = ui.bypassed;
    let saved = ui.session_editor.saved_bypass.take();
    let mut look = |mix: &Mix| {
        mix.apply(ui, mixer);
        (
            StructuralSnapshot::capture(ui, mixer),
            performance_control_snapshot(ui, mixer, transports),
        )
    };
    let (structure_before, controls_before) = look(before);
    let (structure_after, controls_after) = look(after);
    if saved.is_some() {
        ui.session_editor.saved_bypass = Some(ui.bypassed);
        ui.bypassed = shown;
    }
    let mut operations = structure_before.commands_to(&structure_after);
    let changed: Vec<_> = controls_after
        .into_iter()
        .filter(|(target, value)| {
            controls_before
                .get(target)
                .is_none_or(|before| before.to_bits() != value.to_bits())
        })
        .collect();
    operations.extend(
        changed
            .iter()
            .map(|(target, value)| CommandOperation::ControlValue {
                target: *target,
                value: *value,
            }),
    );
    (operations, changed)
}

const _: () = assert!(CLIPS_PER_DECK == 8, "cues address eight slots");

#[cfg(test)]
mod tests {
    use super::*;

    /// A session recovered from the journal has to be in the recalled mix.
    #[test]
    fn a_recall_is_journaled_so_that_recovery_ends_in_the_same_mix() {
        use virtual_render::{LayerBlendMode, MasterEffectKind};
        use virtual_session::{SessionState, ShowCommand};
        let transports = [DeckTransport::default(); 4];
        let mut ui = UiState::default();
        let mut mixer = FourDeckMixer::default();
        let before = Mix::capture(&ui, &mixer);
        let mut after = before.clone();
        after.master.crossfader = 0.9;
        after.master.opacity = 0.4;
        after.master.layer_order = [1, 3, 0, 2];
        after.master.pinned_deck = Some(DeckId::ALL[1]);
        after.master.effects.slots[1].kind = MasterEffectKind::Blur;
        for (index, deck) in after.decks.iter_mut().enumerate() {
            deck.level = 0.1 + index as f32 * 0.2;
            deck.blend_mode = LayerBlendMode::Add;
            deck.transform.rotation = 0.125;
            deck.transform.crop[2] = 0.25;
            deck.effects.bloom = 0.75;
            deck.effects.slots.swap(0, 1);
            deck.lfos.lanes[1].enabled = true;
            deck.lfos.lanes[1].depth = 0.5;
        }
        let slots = &before.decks[0].effects.slots;
        assert_ne!(slots[0], slots[1], "swapping them has to be a change");
        after.decks[2].bypassed = true;
        // The timeline holds the decks and shows its own mutes meanwhile.
        ui.bypassed = [true; 4];
        ui.session_editor.saved_bypass = Some([false; 4]);
        let (operations, changed) =
            mix_operations(&mut ui, &mut mixer, &transports, &before, &after);
        assert_eq!(ui.bypassed, [true; 4], "what is on screen does not change");
        assert_eq!(Mix::capture(&ui, &mixer), after);
        assert!(changed.contains(&(ControlTarget::Crossfader, 0.9)));

        let mut session = SessionState::default();
        for (sequence, operation) in operations.into_iter().enumerate() {
            session
                .apply(&ShowCommand {
                    sequence: sequence as u64,
                    command_id: sequence as u64,
                    origin: CommandOrigin::Automation("cue 1".into()),
                    execute_at: Default::default(),
                    operation,
                })
                .unwrap();
        }
        let mut ui = UiState::default();
        let mut mixer = FourDeckMixer::default();
        crate::structural::apply_session_parameters(&mut ui, &mut mixer, &session.parameters);
        let recovered = Mix::capture(&ui, &mixer);
        // Faders come back through the control gateway; compare the rest here
        // and the faders by what the session holds for them.
        assert_eq!(recovered.master.layer_order, after.master.layer_order);
        assert_eq!(recovered.master.effects, after.master.effects);
        for (got, want) in recovered.decks.iter().zip(&after.decks) {
            assert_eq!(got.transform, want.transform);
            assert_eq!(got.blend_mode, want.blend_mode);
            assert_eq!(got.effects.slots, want.effects.slots);
            assert_eq!(got.bypassed, want.bypassed);
        }
        for (target, value) in changed {
            assert_eq!(
                session
                    .parameters
                    .get(&virtual_session::control_parameter_path(target)),
                Some(&virtual_graph::ParameterValue::Scalar(f64::from(value))),
                "{target:?}"
            );
        }
    }

    #[test]
    fn the_watch_reports_every_played_frame_once_and_jumps_only_where_they_land() {
        let mut watch = TimelineWatch::default();
        let mut play = |armed, rolling, frame| watch.stretch(armed, rolling, frame, 30.0);
        assert_eq!(play(false, true, 5), None, "only an armed timeline counts");
        assert_eq!(play(true, false, 10), None);
        assert_eq!(play(true, true, 10), Some((10, 11)), "where it starts");
        assert_eq!(play(true, true, 10), None);
        assert_eq!(play(true, true, 13), Some((11, 14)), "no frame is skipped");
        assert_eq!(play(true, false, 13), None);
        assert_eq!(play(true, true, 13), None, "resuming does not repeat it");
        assert_eq!(play(true, true, 400), Some((400, 401)), "a jump");
        assert_eq!(play(true, true, 200), Some((200, 201)), "back");
        // The last stretch before the end still counts, though it has stopped.
        assert_eq!(play(true, false, 203), Some((201, 204)));
        assert_eq!(play(true, false, 210), None, "a scrub is not playback");
        assert_eq!(play(true, true, 203), Some((203, 204)));
    }

    #[test]
    fn a_cue_on_the_frame_it_plays_from_does_not_call_itself() {
        let mut watch = TimelineWatch::default();
        watch.started_at(100);
        assert_eq!(watch.stretch(true, true, 100, 30.0), None);
        assert_eq!(watch.stretch(true, true, 101, 30.0), Some((101, 102)));
    }
}
