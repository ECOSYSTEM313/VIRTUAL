//! The Cues workspace, the snapshot list, and Show Mode's cue strip.

use virtual_core::cue::{
    Cue, CueAction, CueActivity, CueControl, CueList, CueRunner, CueStart, MAX_CUE_ACTIONS,
    MAX_CUE_SECONDS,
};
use virtual_core::sequence::ShowSequence;
use virtual_core::{ControlTarget, MAPPED_SNAPSHOTS};
use virtual_io::MAX_SNAPSHOTS;
use virtual_media::{CLIPS_PER_DECK, ClipAddress, ClipBank, DeckId, FourDeckMixer};

use super::theme::{ThemePalette, fonts};
use super::{MidiMapUi, UiAction, UiState, Workspace, mappable, widgets};
use crate::cues::{RunningFade, TimelineWatch};
use crate::mix::{Mix, MixScope, Snapshot};

const UNDO_STEPS: usize = 100;
const LOG_LINES: usize = 12;

/// Everything an edit in this workspace can change.
type Book = (CueList, Vec<Snapshot>);

pub(crate) struct CueState {
    pub list: CueList,
    pub runner: CueRunner,
    pub snapshots: Vec<Snapshot>,
    pub fade: Option<RunningFade>,
    pub timeline: TimelineWatch,
    /// Cues keep their timing but touch nothing. Never on in Show Mode.
    pub rehearse: bool,
    /// Hold paused the timeline; releasing it starts it again.
    pub resume_timeline: bool,
    /// How long a snapshot takes when it is recalled by hand.
    pub recall_seconds: f32,
    pub status: String,
    /// What fired lately, oldest first.
    log: Vec<String>,
    selected: Option<u64>,
    undo: Vec<Book>,
    redo: Vec<Book>,
    /// Where an edit still in the operator's hands began.
    pending: Option<Book>,
}

impl Default for CueState {
    fn default() -> Self {
        Self::new(CueList::default(), Vec::new())
    }
}

impl CueState {
    pub fn new(list: CueList, snapshots: Vec<Snapshot>) -> Self {
        let mut runner = CueRunner::default();
        runner.settle(&list);
        Self {
            selected: list.cues.first().map(|cue| cue.id),
            list,
            runner,
            snapshots,
            fade: None,
            timeline: TimelineWatch::default(),
            rehearse: false,
            resume_timeline: false,
            recall_seconds: 0.0,
            status: String::new(),
            log: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            pending: None,
        }
    }

    /// Drop whatever is waiting or fading, as when the session is replaced.
    pub fn halt(&mut self) {
        let clock = virtual_core::TempoClock::new(120.0, 4);
        let _ = self
            .runner
            .control(CueControl::Cancel, &self.list, clock, 0.0);
        self.fade = None;
        self.resume_timeline = false;
        self.timeline = TimelineWatch::default();
        self.status.clear();
    }

    pub fn note(&mut self, cue: &Cue, seconds: f64, rehearsed: bool, problems: &[String]) {
        let mut line = format!(
            "{}:{:04.1}  {}",
            (seconds / 60.0) as u64,
            seconds % 60.0,
            title(cue)
        );
        if rehearsed {
            line.push_str(" · rehearsed");
        }
        self.status = if problems.is_empty() {
            String::new()
        } else {
            let status = format!("Cue {}: {}", cue.number, problems.join(" · "));
            line.push_str(&format!(" · {}", problems.join(" · ")));
            status
        };
        if self.log.len() == LOG_LINES {
            self.log.remove(0);
        }
        self.log.push(line);
    }

    fn book(&self) -> Book {
        (self.list.clone(), self.snapshots.clone())
    }

    /// One undo step for everything done between touching a control and
    /// letting go of it.
    fn track(&mut self, before: Book, busy: bool) {
        if self.pending.is_none() && (self.list != before.0 || self.snapshots != before.1) {
            self.pending = Some(before);
            self.redo.clear();
        }
        if !busy {
            self.settle_edit();
        }
    }

    fn settle_edit(&mut self) {
        if let Some(before) = self.pending.take() {
            if self.undo.len() == UNDO_STEPS {
                self.undo.remove(0);
            }
            self.undo.push(before);
        }
    }

    pub fn undo(&mut self) {
        self.settle_edit();
        if let Some(book) = self.undo.pop() {
            let now = self.book();
            self.redo.push(now);
            (self.list, self.snapshots) = book;
        }
    }

    pub fn redo(&mut self) {
        self.settle_edit();
        if let Some(book) = self.redo.pop() {
            let now = self.book();
            self.undo.push(now);
            (self.list, self.snapshots) = book;
        }
    }

    fn add_snapshot(&mut self, name: Option<String>, mix: Mix) -> Option<u64> {
        if self.snapshots.len() >= MAX_SNAPSHOTS {
            self.status = format!("A show holds up to {MAX_SNAPSHOTS} snapshots");
            return None;
        }
        let id = self.snapshots.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.snapshots.push(Snapshot {
            id,
            name: name.unwrap_or_else(|| format!("Look {id}")),
            scope: MixScope::default(),
            mix,
        });
        Some(id)
    }

    fn add_cue(&mut self) -> Option<&mut Cue> {
        let Some(id) = self.list.insert(self.selected) else {
            self.status = "The cue list is full".to_owned();
            return None;
        };
        self.selected = Some(id);
        self.list.cues.iter_mut().find(|cue| cue.id == id)
    }
}

impl UiState {
    /// Whether the cue controls are on screen, so their keys may act.
    pub(crate) fn cue_keys(&self) -> bool {
        !self.cues.list.is_empty() && (self.show_mode || self.workspace == Workspace::Cues)
    }

    /// Undo and redo in the Cues workspace.
    pub(crate) fn cue_undo_key(
        &mut self,
        code: winit::keyboard::KeyCode,
        modifiers: winit::keyboard::ModifiersState,
    ) -> bool {
        if self.workspace != Workspace::Cues
            || self.show_mode
            || code != winit::keyboard::KeyCode::KeyZ
            || !(modifiers.control_key() || modifiers.super_key())
        {
            return false;
        }
        if modifiers.shift_key() {
            self.cues.redo();
        } else {
            self.cues.undo();
        }
        true
    }
}

fn title(cue: &Cue) -> String {
    format!("{}  {}", cue.number, cue.name)
}

/// What will go wrong when each cue fires, in list order. The list is walked
/// as it would be performed, to know when the timeline holds the decks.
pub(super) fn problems(state: &UiState, clips: &ClipBank) -> Vec<(u64, String)> {
    let cues = &state.cues;
    let duration = state.sequence.duration();
    let mut armed = false;
    let mut problems = Vec::new();
    for cue in cues.list.cues.iter().filter(|cue| cue.enabled) {
        let mut found = Vec::new();
        if let Some(frame) = cue.at_frame {
            armed = true;
            if frame >= duration {
                found.push("the timeline ends before its frame".to_owned());
            }
        }
        for action in &cue.actions {
            match *action {
                CueAction::LaunchClip { .. }
                | CueAction::LaunchScene { .. }
                | CueAction::GeneratorLook { .. }
                    if armed =>
                {
                    found.push("the timeline has the decks".to_owned());
                }
                CueAction::LaunchClip { deck, slot } => {
                    let address = address(deck, slot);
                    if let Some(problem) = clip_problem(clips, address) {
                        found.push(problem);
                    }
                }
                CueAction::LaunchScene { slot } => {
                    let scene = DeckId::ALL.map(|deck| address(deck.index() as u8, slot));
                    let used: Vec<_> = scene
                        .into_iter()
                        .filter(|address| {
                            clips.movie(*address).is_some() || clips.path(*address).is_some()
                        })
                        .collect();
                    if used.is_empty() {
                        found.push(format!("scene {} is empty", slot + 1));
                    }
                    found.extend(
                        used.into_iter()
                            .filter_map(|address| clip_problem(clips, address)),
                    );
                }
                CueAction::GeneratorLook { id, .. } => {
                    if state.generator_studio.look(id).is_none() {
                        found.push("its generator look was deleted".to_owned());
                    }
                }
                CueAction::Snapshot { id } => {
                    match cues.snapshots.iter().find(|snapshot| snapshot.id == id) {
                        None => found.push("its snapshot was deleted".to_owned()),
                        Some(snapshot) => {
                            if let Some(package) = missing_package(state, snapshot) {
                                found.push(format!("effect \"{package}\" is not installed"));
                            }
                        }
                    }
                }
                CueAction::TimelinePlay { from } => {
                    armed = true;
                    if from.unwrap_or(0) >= duration {
                        found.push(if duration == 0 {
                            "the timeline is empty".to_owned()
                        } else {
                            "the timeline ends before its start frame".to_owned()
                        });
                    }
                }
                CueAction::TimelineStop => armed = false,
                CueAction::Blackout { .. } | CueAction::Freeze { .. } | CueAction::Tempo { .. } => {
                }
            }
        }
        if !found.is_empty() {
            problems.push((cue.id, found.join(" · ")));
        }
    }
    problems
}

fn address(deck: u8, slot: u8) -> ClipAddress {
    ClipAddress {
        deck: DeckId::ALL[usize::from(deck.min(3))],
        slot: usize::from(slot),
    }
}

fn clip_problem(clips: &ClipBank, address: ClipAddress) -> Option<String> {
    let name = format!("clip {}{}", address.deck.label(), address.slot + 1);
    let slot = clips.slot(address)?;
    if slot.error.is_some() {
        Some(format!("{name} is offline"))
    } else if slot.movie.is_none() {
        Some(if slot.pending_path.is_some() {
            format!("{name} is still loading")
        } else {
            format!("{name} is empty")
        })
    } else {
        None
    }
}

fn missing_package<'a>(state: &UiState, snapshot: &'a Snapshot) -> Option<&'a str> {
    let deck = snapshot
        .mix
        .decks
        .iter()
        .enumerate()
        .filter(|(index, _)| snapshot.scope.effects && snapshot.scope.decks[*index])
        .map(|(_, deck)| deck.package.package_id.as_str())
        .find(|id| !id.is_empty() && state.deck_effect_packages.iter().all(|p| p.id != *id));
    deck.or_else(|| {
        snapshot
            .mix
            .master
            .effects
            .slots
            .iter()
            .filter(|_| snapshot.scope.master)
            .map(|slot| slot.package_id.as_str())
            .find(|id| !id.is_empty() && state.effect_packages.iter().all(|p| p.id != *id))
    })
}

fn control_button(
    ui: &mut egui::Ui,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
    control: CueControl,
    enabled: bool,
    button: egui::Button<'_>,
    hint: &str,
) {
    if mappable(ui, midi_map, ControlTarget::Cue(control), actions, |ui| {
        ui.add_enabled(enabled, button).on_hover_text(hint)
    })
    .clicked()
    {
        actions.push(UiAction::Cue(control));
    }
}

/// Go, large, and the quieter controls beside it.
fn go_button(
    ui: &mut egui::Ui,
    cues: &CueState,
    palette: ThemePalette,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
    size: egui::Vec2,
) {
    let held = cues.runner.held();
    let ready = held || cues.runner.standby().is_some();
    let color = if held {
        palette.warning
    } else {
        palette.success
    };
    let text = egui::RichText::new(if held { "RESUME" } else { "GO" })
        .font(fonts::semibold(ui.ctx(), if held { 15.0 } else { 22.0 }))
        .color(if ready {
            egui::Color32::WHITE
        } else {
            palette.muted_text
        });
    let mut button = egui::Button::new(text).min_size(size);
    if ready {
        button = button
            .fill(palette.control_tint(color, 0.55))
            .stroke(egui::Stroke::new(1.5, color));
    }
    control_button(
        ui,
        midi_map,
        actions,
        CueControl::Go,
        ready,
        button,
        "Fire the next cue, on its own beat or bar (Enter)",
    );
}

fn small_controls(
    ui: &mut egui::Ui,
    cues: &CueState,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    let busy = cues.runner.activity() != CueActivity::Idle || cues.fade.is_some();
    let some = !cues.list.is_empty();
    for (control, enabled, hint) in [
        (
            CueControl::Previous,
            some,
            "Make the cue before it the next one. Nothing fires (Page Up)",
        ),
        (
            CueControl::Next,
            some,
            "Skip to the cue after it. Nothing fires (Page Down)",
        ),
        (
            CueControl::Hold,
            some,
            "Pause waits, follows, fades and the armed timeline; again to resume",
        ),
        (
            CueControl::Cancel,
            busy || cues.runner.held(),
            "Drop what is waiting, following or fading. What has happened stays",
        ),
    ] {
        let button = egui::Button::new(control.label())
            .selected(control == CueControl::Hold && cues.runner.held());
        control_button(ui, midi_map, actions, control, enabled, button, hint);
    }
}

/// What the runner is busy with, in one line.
fn activity(cues: &CueState, palette: ThemePalette) -> (String, egui::Color32) {
    let mut parts = Vec::new();
    match cues.runner.activity() {
        CueActivity::Waiting(id) => {
            if let Some(cue) = cues.list.get(id) {
                parts.push(format!(
                    "{} waits for the {}",
                    cue.number,
                    if cue.start == CueStart::Bar {
                        "bar"
                    } else {
                        "beat"
                    }
                ));
            }
        }
        CueActivity::Following(seconds) => parts.push(format!("Next cue in {seconds:.1} s")),
        CueActivity::Idle => {}
    }
    if let Some(running) = &cues.fade {
        parts.push(format!(
            "{} {:.0}% · {:.1} s",
            running.fade.name,
            running.fade.progress() * 100.0,
            running.fade.remaining()
        ));
    }
    let text = parts.join(" · ");
    if cues.runner.held() {
        let text = if text.is_empty() {
            "HELD".to_owned()
        } else {
            format!("HELD · {text}")
        };
        (text, palette.warning)
    } else if !text.is_empty() {
        (text, palette.accent)
    } else if !cues.status.is_empty() {
        (cues.status.clone(), palette.warning)
    } else {
        (String::new(), palette.muted_text)
    }
}

/// How a cue starts and carries on, briefly.
fn timing(cue: &Cue, sequence: &ShowSequence) -> String {
    let mut parts = Vec::new();
    match cue.start {
        CueStart::Immediate => {}
        CueStart::Beat => parts.push("beat".to_owned()),
        CueStart::Bar => parts.push("bar".to_owned()),
    }
    if cue.fade > 0.0 {
        parts.push(format!("fade {:.1}s", cue.fade));
    }
    if let Some(follow) = cue.follow {
        parts.push(format!("then {follow:.1}s"));
    }
    if let Some(frame) = cue.at_frame {
        parts.push(sequence.timecode(frame));
    }
    parts.join(" · ")
}

/// Show Mode's cue view: readable from arm's length in the dark.
pub(super) fn draw_strip(
    ui: &mut egui::Ui,
    state: &UiState,
    clips: &ClipBank,
    palette: ThemePalette,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    let cues = &state.cues;
    let next = cues.runner.standby().and_then(|id| cues.list.get(id));
    let current = cues.runner.current().and_then(|id| cues.list.get(id));
    let (doing, doing_color) = activity(cues, palette);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        go_button(
            ui,
            cues,
            palette,
            midi_map,
            actions,
            egui::vec2(116.0, 64.0),
        );
        let side = 270.0;
        let width = (ui.available_width() - side - 14.0).max(160.0);
        ui.allocate_ui_with_layout(
            egui::vec2(width, 64.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_width(width);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    widgets::title(ui, "Next");
                    if let Some(cue) = next {
                        ui.small(timing(cue, &state.sequence));
                        if let Some((_, problem)) = problems(state, clips)
                            .into_iter()
                            .find(|(id, _)| *id == cue.id)
                        {
                            ui.colored_label(palette.danger, problem);
                        }
                    }
                });
                let (text, color) = match next {
                    Some(cue) => (title(cue), palette.strong_text),
                    None => ("End of the list".to_owned(), palette.muted_text),
                };
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(text)
                            .font(fonts::semibold(ui.ctx(), 24.0))
                            .color(color),
                    )
                    .truncate(),
                );
                if let Some(cue) = next.filter(|cue| !cue.notes.is_empty()) {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(cue.notes.replace('\n', " · "))
                                .size(14.0)
                                .color(palette.text),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&cue.notes);
                }
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(side, 64.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_width(side);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(current.map_or_else(
                            || "No cue has fired yet".to_owned(),
                            |cue| format!("Now  {}", title(cue)),
                        ))
                        .color(palette.success),
                    )
                    .truncate(),
                );
                ui.add(egui::Label::new(egui::RichText::new(doing).color(doing_color)).truncate());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    small_controls(ui, cues, midi_map, actions);
                });
            },
        );
    });
}

pub(super) fn draw_workspace(
    ui: &mut egui::Ui,
    state: &mut UiState,
    mixer: &FourDeckMixer,
    clips: &ClipBank,
    palette: ThemePalette,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    let problems = problems(state, clips);
    // Worked on apart from the state it is captured from.
    let mut cues = std::mem::take(&mut state.cues);
    let before = cues.book();
    draw_transport(ui, &mut cues, palette, midi_map, actions);
    ui.add_space(6.0);
    ui.columns(2, |columns| {
        draw_list(
            &mut columns[0],
            state,
            &mut cues,
            mixer,
            clips,
            &problems,
            palette,
            actions,
        );
        egui::ScrollArea::vertical()
            .id_salt("cue-editor")
            .auto_shrink([false, false])
            .show(&mut columns[1], |ui| {
                draw_editor(ui, state, &mut cues, clips, &problems, palette, actions);
                draw_snapshots(ui, state, &mut cues, mixer, midi_map, actions);
            });
    });
    let busy = ui.input(|input| input.pointer.any_down()) || ui.ctx().egui_wants_keyboard_input();
    cues.track(before, busy);
    cues.runner.settle(&cues.list);
    state.cues = cues;
}

fn draw_transport(
    ui: &mut egui::Ui,
    cues: &mut CueState,
    palette: ThemePalette,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    widgets::card(ui, "", |ui| {
        ui.horizontal(|ui| {
            go_button(ui, cues, palette, midi_map, actions, egui::vec2(84.0, 48.0));
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    small_controls(ui, cues, midi_map, actions);
                    ui.separator();
                    ui.checkbox(&mut cues.rehearse, "Rehearse").on_hover_text(
                        "Run the list with its real timing without touching Program. \
                         Show Mode turns this off.",
                    );
                });
                let (text, color) = activity(cues, palette);
                let line = if !text.is_empty() {
                    egui::RichText::new(text).color(color)
                } else if let Some(last) = cues.log.last() {
                    egui::RichText::new(last).weak()
                } else {
                    egui::RichText::new("Enter fires the next cue here and in Show Mode").weak()
                };
                let line = ui.add(egui::Label::new(line).truncate());
                if !cues.log.is_empty() {
                    line.on_hover_text(cues.log.join("\n"));
                }
            });
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_list(
    ui: &mut egui::Ui,
    state: &mut UiState,
    cues: &mut CueState,
    mixer: &FourDeckMixer,
    clips: &ClipBank,
    problems: &[(u64, String)],
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        widgets::title(ui, "Cue list");
        if ui
            .button("Record cue")
            .on_hover_text("Add a cue that brings back what is on now: clips, generators and mix")
            .clicked()
        {
            record_cue(state, cues, mixer, clips);
        }
        if ui
            .button("Add empty")
            .on_hover_text("Add a cue after the selected one")
            .clicked()
        {
            cues.add_cue();
        }
    });
    if cues.list.is_empty() {
        ui.add_space(8.0);
        ui.weak("Set up a look in Perform, then record it here as a cue. Go steps through the list in order.");
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("cue-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for cue in &cues.list.cues {
                let response = draw_row(ui, state, cues, cue, problems, palette);
                if response.clicked() {
                    // Applied after the list is drawn.
                    ui.data_mut(|data| data.insert_temp(row_id(), cue.id));
                }
                if response.double_clicked() {
                    actions.push(UiAction::StandByCue(cue.id));
                }
            }
        });
    if let Some(id) = ui.data_mut(|data| data.remove_temp::<u64>(row_id())) {
        cues.selected = Some(id);
    }
}

fn row_id() -> egui::Id {
    egui::Id::new("cue-row-clicked")
}

fn draw_row(
    ui: &mut egui::Ui,
    state: &UiState,
    cues: &CueState,
    cue: &Cue,
    problems: &[(u64, String)],
    palette: ThemePalette,
) -> egui::Response {
    let height = widgets::button_height(ui) + 4.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    let standby = cues.runner.standby() == Some(cue.id);
    let current = cues.runner.current() == Some(cue.id);
    let problem = problems.iter().find(|(id, _)| *id == cue.id);
    let painter = ui.painter().with_clip_rect(rect);
    let fill = if cues.selected == Some(cue.id) {
        palette.surface_tint(palette.accent, 0.22)
    } else if response.hovered() {
        palette.control
    } else {
        palette.surface
    };
    painter.rect_filled(rect, 3.0, fill);
    if standby || current {
        let mut mark = rect;
        mark.set_width(4.0);
        painter.rect_filled(
            mark,
            2.0,
            if standby {
                palette.accent
            } else {
                palette.success
            },
        );
    }
    let font = egui::TextStyle::Button.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let color = if cue.enabled {
        palette.text
    } else {
        palette.idle
    };
    let middle = rect.center().y;
    painter.text(
        egui::pos2(rect.left() + 12.0, middle),
        egui::Align2::LEFT_CENTER,
        &cue.number,
        fonts::semibold(ui.ctx(), font.size),
        if cue.enabled {
            palette.strong_text
        } else {
            palette.idle
        },
    );
    // Right to left: state, trouble, timing; the name takes what is left.
    let mut right = rect.right() - 8.0;
    let mut tag = |text: &str, color| {
        if !text.is_empty() {
            let drawn = painter.text(
                egui::pos2(right, middle),
                egui::Align2::RIGHT_CENTER,
                text,
                small.clone(),
                color,
            );
            right = drawn.left() - 8.0;
        }
    };
    if standby {
        tag("NEXT", palette.accent);
    } else if current {
        tag("NOW", palette.success);
    }
    if problem.is_some() {
        tag("CHECK", palette.danger);
    }
    tag(&timing(cue, &state.sequence), palette.muted_text);
    let left = rect.left() + 56.0;
    let mut name = egui::text::LayoutJob::simple_singleline(cue.name.clone(), font, color);
    name.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(20.0));
    let galley = painter.layout_job(name);
    painter.galley(
        egui::pos2(left, middle - galley.size().y / 2.0),
        galley,
        color,
    );
    let mut hint = cue
        .actions
        .iter()
        .map(|action| describe(*action, state, cues))
        .collect::<Vec<_>>()
        .join("\n");
    if let Some((_, problem)) = problem {
        hint = format!("Check: {problem}\n{hint}");
    }
    response.on_hover_text(format!("{hint}\nDouble-click to make it the next cue"))
}

fn describe(action: CueAction, state: &UiState, cues: &CueState) -> String {
    match action {
        CueAction::LaunchClip { deck, slot } => {
            format!("Launch clip {}{}", super::deck_label(deck), slot + 1)
        }
        CueAction::LaunchScene { slot } => format!("Launch scene {}", slot + 1),
        CueAction::GeneratorLook { deck, id } => format!(
            "Generator {} on deck {}",
            state
                .generator_studio
                .look(id)
                .map_or("look (deleted)", |look| look.name.as_str()),
            super::deck_label(deck)
        ),
        CueAction::Snapshot { id } => format!("Recall {}", snapshot_name(cues, id)),
        CueAction::Blackout { on } => format!("Blackout {}", if on { "on" } else { "off" }),
        CueAction::Freeze { on } => format!("Freeze {}", if on { "on" } else { "off" }),
        CueAction::Tempo { bpm } => format!("Tempo {bpm:.1}"),
        CueAction::TimelinePlay { from: None } => "Play the timeline".to_owned(),
        CueAction::TimelinePlay { from: Some(frame) } => {
            format!("Play the timeline from {}", state.sequence.timecode(frame))
        }
        CueAction::TimelineStop => "Release the timeline".to_owned(),
    }
}

fn snapshot_name(cues: &CueState, id: u64) -> &str {
    cues.snapshots
        .iter()
        .find(|snapshot| snapshot.id == id)
        .map_or("a deleted snapshot", |snapshot| snapshot.name.as_str())
}

fn record_cue(state: &mut UiState, cues: &mut CueState, mixer: &FourDeckMixer, clips: &ClipBank) {
    let mut wanted = Vec::new();
    if state.session_editor.armed {
        wanted.push(CueAction::TimelinePlay {
            from: Some(state.session_editor.frame),
        });
    } else {
        for deck in DeckId::ALL {
            if let virtual_media::DeckState::Generator(settings) = &mixer.deck(deck).state {
                if let Some(id) = state.generator_studio.look_for(settings) {
                    wanted.push(CueAction::GeneratorLook {
                        deck: deck.index() as u8,
                        id,
                    });
                }
            } else if let Some(slot) = clips.active(deck) {
                wanted.push(CueAction::LaunchClip {
                    deck: deck.index() as u8,
                    slot: slot as u8,
                });
            }
        }
    }
    let Some(cue) = cues.add_cue() else {
        return;
    };
    let (id, name) = (cue.id, format!("Cue {}", cue.number));
    if let Some(snapshot) = cues.add_snapshot(Some(name), Mix::capture(state, mixer)) {
        wanted.push(CueAction::Snapshot { id: snapshot });
    }
    if let Some(cue) = cues.list.cues.iter_mut().find(|cue| cue.id == id) {
        cue.actions = wanted;
    }
}

/// Keep text within what a project file accepts, counted in bytes.
pub(super) fn fit(text: &mut String, bytes: usize) {
    if text.len() > bytes {
        let end = (0..=bytes)
            .rev()
            .find(|end| text.is_char_boundary(*end))
            .unwrap_or(0);
        text.truncate(end);
    }
}

fn seconds(value: &mut f32) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .range(0.0..=MAX_CUE_SECONDS)
        .speed(0.05)
        .fixed_decimals(1)
        .suffix(" s")
}

/// A frame of the open sequence, shown and typed as timecode or frames.
fn frame_value<'a>(frame: &'a mut u64, sequence: &'a ShowSequence) -> egui::DragValue<'a> {
    egui::DragValue::new(frame)
        .range(0..=sequence.duration().max(1) - 1)
        .custom_formatter(|value, _| sequence.timecode(value.max(0.0) as u64))
}

fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        widgets::label_cell(ui, label, 64.0);
        add(ui);
    });
}

fn draw_editor(
    ui: &mut egui::Ui,
    state: &UiState,
    cues: &mut CueState,
    clips: &ClipBank,
    problems: &[(u64, String)],
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    let Some(at) = cues.selected.and_then(|id| cues.list.position(id)) else {
        return;
    };
    let snapshots: Vec<(u64, String)> = cues
        .snapshots
        .iter()
        .map(|snapshot| (snapshot.id, snapshot.name.clone()))
        .collect();
    let count = cues.list.cues.len();
    let cue = &mut cues.list.cues[at];
    let id = cue.id;
    // Moves and removals wait until the cue itself has been drawn.
    let mut swap = None;
    let mut remove = false;
    let mut duplicate = false;
    widgets::card(ui, "Cue", |ui| {
        ui.push_id(id, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut cue.number).desired_width(48.0))
                    .on_hover_text("Number, as you call it. It does not set the order.");
                fit(&mut cue.number, 16);
                ui.add(
                    egui::TextEdit::singleline(&mut cue.name)
                        .hint_text("Name")
                        .desired_width(f32::INFINITY),
                );
                fit(&mut cue.name, 256);
            });
            ui.add(
                egui::TextEdit::multiline(&mut cue.notes)
                    .hint_text("Notes, shown before the cue fires")
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            fit(&mut cue.notes, 4096);
            if let Some((_, problem)) = problems.iter().find(|(cue, _)| *cue == id) {
                ui.colored_label(palette.danger, format!("Check: {problem}"));
            }
            row(ui, "Starts", |ui| {
                egui::ComboBox::from_id_salt("cue-start")
                    .width(104.0)
                    .selected_text(cue.start.label())
                    .show_ui(ui, |ui| {
                        for start in CueStart::ALL {
                            ui.selectable_value(&mut cue.start, start, start.label());
                        }
                    });
                ui.checkbox(&mut cue.enabled, "Enabled")
                    .on_hover_text("Go passes over a cue that is off");
            });
            row(ui, "Fade", |ui| {
                ui.add(seconds(&mut cue.fade))
                    .on_hover_text("How long its snapshot takes to arrive");
            });
            row(ui, "Then", |ui| {
                let mut on = cue.follow.is_some();
                if ui
                    .checkbox(&mut on, "call the next")
                    .on_hover_text("Call the next cue by itself, this long after this one fires")
                    .changed()
                {
                    cue.follow = on.then_some(5.0);
                }
                if let Some(follow) = &mut cue.follow {
                    ui.add(seconds(follow));
                }
            });
            row(ui, "Timeline", |ui| {
                let mut on = cue.at_frame.is_some();
                if ui
                    .checkbox(&mut on, "fire at")
                    .on_hover_text(
                        "Also fire when the armed timeline plays through this frame, \
                         exactly there and without waiting for a beat",
                    )
                    .changed()
                {
                    cue.at_frame = on.then_some(state.session_editor.frame);
                }
                if let Some(frame) = &mut cue.at_frame {
                    ui.add(frame_value(frame, &state.sequence));
                    if ui
                        .small_button("Playhead")
                        .on_hover_text("Use the frame the timeline is on")
                        .clicked()
                    {
                        *frame = state.session_editor.frame;
                    }
                }
            });
            ui.separator();
            let mut gone = None;
            for (index, action) in cue.actions.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text("Remove this action")
                            .clicked()
                        {
                            gone = Some(index);
                        }
                        draw_action(ui, action, state, clips, &snapshots);
                    });
                });
            }
            if let Some(index) = gone {
                cue.actions.remove(index);
            }
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(cue.actions.len() < MAX_CUE_ACTIONS, |ui| {
                    ui.menu_button("Add action", |ui| {
                        for (label, action) in [
                            ("Launch clip", CueAction::LaunchClip { deck: 0, slot: 0 }),
                            ("Launch scene", CueAction::LaunchScene { slot: 0 }),
                            (
                                "Generator look",
                                CueAction::GeneratorLook {
                                    deck: 0,
                                    id: state
                                        .generator_studio
                                        .looks
                                        .first()
                                        .map_or(0, |look| look.id),
                                },
                            ),
                            (
                                "Recall snapshot",
                                CueAction::Snapshot {
                                    id: snapshots.first().map_or(0, |(id, _)| *id),
                                },
                            ),
                            ("Play timeline", CueAction::TimelinePlay { from: None }),
                            ("Release timeline", CueAction::TimelineStop),
                            ("Blackout", CueAction::Blackout { on: true }),
                            ("Freeze", CueAction::Freeze { on: true }),
                            ("Tempo", CueAction::Tempo { bpm: state.bpm }),
                        ] {
                            let possible = !matches!(
                                action,
                                CueAction::Snapshot { id: 0 }
                                    | CueAction::GeneratorLook { id: 0, .. }
                            );
                            if ui.add_enabled(possible, egui::Button::new(label)).clicked() {
                                cue.actions.push(action);
                                ui.close();
                            }
                        }
                    });
                });
                if ui
                    .button("Stand by")
                    .on_hover_text("Make this the cue the next Go fires")
                    .clicked()
                {
                    actions.push(UiAction::StandByCue(id));
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(at > 0, egui::Button::new("Up")).clicked() {
                    swap = Some(at - 1);
                }
                if ui
                    .add_enabled(at + 1 < count, egui::Button::new("Down"))
                    .clicked()
                {
                    swap = Some(at + 1);
                }
                duplicate = ui.button("Duplicate").clicked();
                remove = ui.button("Delete").clicked();
            });
        });
    });
    if let Some(other) = swap {
        cues.list.cues.swap(at, other);
    }
    if duplicate && let Some(copy) = cues.list.duplicate(id) {
        cues.selected = Some(copy);
    }
    if remove {
        cues.list.cues.remove(at);
        cues.selected = cues
            .list
            .cues
            .get(at)
            .or(cues.list.cues.last())
            .map(|cue| cue.id);
    }
}

fn draw_action(
    ui: &mut egui::Ui,
    action: &mut CueAction,
    state: &UiState,
    clips: &ClipBank,
    snapshots: &[(u64, String)],
) {
    let switch = |ui: &mut egui::Ui, name: &str, on: &mut bool| {
        ui.label(name);
        ui.selectable_value(on, true, "On");
        ui.selectable_value(on, false, "Off");
    };
    match action {
        CueAction::LaunchClip { deck, slot } => {
            ui.label("Clip");
            for other in DeckId::ALL {
                ui.selectable_value(deck, other.index() as u8, other.label());
            }
            let name = |slot: u8| {
                let name = clips
                    .path(address(*deck, slot))
                    .and_then(|path| path.file_stem())
                    .map(|name| name.to_string_lossy().into_owned());
                format!("{} · {}", slot + 1, name.as_deref().unwrap_or("empty"))
            };
            let names: Vec<_> = (0..CLIPS_PER_DECK as u8).map(name).collect();
            combo(ui, "slot", names[usize::from(*slot)].clone(), |ui| {
                for (index, name) in names.into_iter().enumerate() {
                    ui.selectable_value(slot, index as u8, name);
                }
            });
        }
        CueAction::LaunchScene { slot } => {
            ui.label("Scene");
            combo(ui, "scene", (*slot + 1).to_string(), |ui| {
                for index in 0..CLIPS_PER_DECK as u8 {
                    ui.selectable_value(slot, index, (index + 1).to_string());
                }
            });
        }
        CueAction::GeneratorLook { deck, id } => {
            ui.label("Generator");
            for other in DeckId::ALL {
                ui.selectable_value(deck, other.index() as u8, other.label());
            }
            let looks = &state.generator_studio;
            let name = looks.look(*id).map_or("deleted", |look| look.name.as_str());
            combo(ui, "look", name.to_owned(), |ui| {
                for look in &looks.looks {
                    ui.selectable_value(id, look.id, &look.name);
                }
            });
        }
        CueAction::Snapshot { id } => {
            ui.label("Snapshot");
            let name = snapshots
                .iter()
                .find(|(snapshot, _)| snapshot == id)
                .map_or("deleted", |(_, name)| name.as_str());
            combo(ui, "snapshot", name.to_owned(), |ui| {
                for (snapshot, name) in snapshots {
                    ui.selectable_value(id, *snapshot, name);
                }
            });
        }
        CueAction::Blackout { on } => switch(ui, "Blackout", on),
        CueAction::Freeze { on } => switch(ui, "Freeze", on),
        CueAction::Tempo { bpm } => {
            ui.label("Tempo");
            ui.add(
                egui::DragValue::new(bpm)
                    .range(20.0..=400.0)
                    .speed(0.25)
                    .fixed_decimals(1)
                    .suffix(" BPM"),
            );
        }
        CueAction::TimelinePlay { from } => {
            ui.label("Play timeline");
            let mut on = from.is_some();
            if ui
                .checkbox(&mut on, "from")
                .on_hover_text("Off plays on from wherever the playhead is")
                .changed()
            {
                *from = on.then_some(state.session_editor.frame);
            }
            if let Some(frame) = from {
                ui.add(frame_value(frame, &state.sequence));
            }
        }
        CueAction::TimelineStop => {
            ui.label("Release timeline")
                .on_hover_text("Stop the timeline and give the decks back");
        }
    }
}

fn combo(ui: &mut egui::Ui, salt: &str, text: String, add: impl FnOnce(&mut egui::Ui)) {
    egui::ComboBox::from_id_salt(salt)
        .width((ui.available_width() - 8.0).clamp(60.0, 200.0))
        .selected_text(text)
        .truncate()
        .show_ui(ui, add);
}

/// The scope toggles after the decks: name, meaning, and the switch itself.
fn scope_parts(scope: &mut MixScope) -> [(&'static str, &'static str, &mut bool); 5] {
    [
        (
            "Mix",
            "Levels, buses, blend modes, mutes, crossfader and layers",
            &mut scope.mix,
        ),
        (
            "Motion",
            "Position, scale, crop and rotation",
            &mut scope.motion,
        ),
        (
            "Effects",
            "Deck effects and effect packages",
            &mut scope.effects,
        ),
        ("Modulation", "LFOs and routes", &mut scope.modulation),
        (
            "Master",
            "Master level and master effects",
            &mut scope.master,
        ),
    ]
}

fn scope_label(mut scope: MixScope) -> String {
    if scope == MixScope::default() {
        return "Everything".to_owned();
    }
    let decks: String = DeckId::ALL
        .iter()
        .filter(|deck| scope.decks[deck.index()])
        .map(|deck| deck.label())
        .collect();
    let parts = scope_parts(&mut scope)
        .iter()
        .filter(|(.., on)| **on)
        .map(|(name, ..)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{decks} · {parts}")
}

fn draw_snapshots(
    ui: &mut egui::Ui,
    state: &UiState,
    cues: &mut CueState,
    mixer: &FourDeckMixer,
    midi_map: &MidiMapUi,
    actions: &mut Vec<UiAction>,
) {
    widgets::card(ui, "Snapshots", |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Capture")
                .on_hover_text(
                    "Store the mix as it stands: levels, motion, effects and master. \
                     What the decks play is not part of it.",
                )
                .clicked()
            {
                cues.add_snapshot(None, Mix::capture(state, mixer));
            }
            ui.label("Recall over");
            ui.add(seconds(&mut cues.recall_seconds)).on_hover_text(
                "For recalls by hand, MIDI and OSC. A cue uses its own fade. \
                 A fader you move during a fade stays yours.",
            );
        });
        let current = (!cues.snapshots.is_empty()).then(|| Mix::capture(state, mixer));
        let mut remove = None;
        for (index, snapshot) in cues.snapshots.iter_mut().enumerate() {
            ui.push_id(snapshot.id, |ui| {
                ui.separator();
                ui.horizontal(|ui| {
                    widgets::label_cell(ui, &(index + 1).to_string(), 20.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut snapshot.name)
                            .desired_width((ui.available_width() - 4.0).max(60.0)),
                    );
                    fit(&mut snapshot.name, 256);
                });
                ui.horizontal(|ui| {
                    let recall = |ui: &mut egui::Ui| {
                        ui.button("Recall").on_hover_ui(|ui| {
                            // Only worked out while someone is looking.
                            let Some(current) = &current else { return };
                            let next = snapshot.mix.within(snapshot.scope, current);
                            let changes = current.changes(&next);
                            ui.label(if changes.is_empty() {
                                "Changes nothing: this is the mix now".to_owned()
                            } else {
                                format!("Changes\n{}", changes.join("\n"))
                            });
                        })
                    };
                    let target = u8::try_from(index)
                        .ok()
                        .filter(|index| *index < MAPPED_SNAPSHOTS)
                        .map(ControlTarget::SnapshotRecall);
                    let response = match target {
                        Some(target) => mappable(ui, midi_map, target, actions, recall),
                        None => recall(ui),
                    };
                    if response.clicked() {
                        actions.push(UiAction::RecallSnapshot(snapshot.id));
                    }
                    if ui
                        .button("Update")
                        .on_hover_text("Replace it with the mix as it stands")
                        .clicked()
                        && let Some(current) = &current
                    {
                        snapshot.mix = current.clone();
                    }
                    if ui
                        .small_button("×")
                        .on_hover_text("Delete this snapshot")
                        .clicked()
                    {
                        remove = Some(index);
                    }
                    draw_scope(ui, &mut snapshot.scope);
                });
            });
        }
        if let Some(index) = remove {
            cues.snapshots.remove(index);
        }
    });
}

fn draw_scope(ui: &mut egui::Ui, scope: &mut MixScope) {
    use egui::containers::menu::{MenuButton, MenuConfig};
    let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    MenuButton::new(scope_label(*scope))
        .config(config)
        .ui(ui, |ui| {
            ui.small("What a recall changes");
            ui.horizontal(|ui| {
                for deck in DeckId::ALL {
                    ui.checkbox(&mut scope.decks[deck.index()], deck.label());
                }
            });
            for (name, hint, on) in scope_parts(scope) {
                ui.checkbox(on, name).on_hover_text(hint);
            }
        })
        .0
        .on_hover_text("What a recall changes. The rest of the mix is left alone.");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(state: &mut UiState, actions: Vec<CueAction>) -> u64 {
        let id = state.cues.list.insert(None).unwrap();
        let cue = state.cues.list.cues.last_mut().unwrap();
        cue.actions = actions;
        id
    }

    #[test]
    fn trouble_is_found_before_the_cue_is_fired() {
        let mut state = UiState::default();
        let mut clips = ClipBank::default();
        let lost = address(0, 2);
        clips.begin_restore(lost, "/lost.mov".into());
        let clip = |deck, slot| CueAction::LaunchClip { deck, slot };
        cue(&mut state, vec![CueAction::Blackout { on: false }]);
        cue(&mut state, vec![clip(0, 2)]);
        cue(&mut state, vec![clip(1, 0)]);
        cue(&mut state, vec![CueAction::LaunchScene { slot: 4 }]);
        cue(&mut state, vec![CueAction::Snapshot { id: 9 }]);
        cue(&mut state, vec![CueAction::TimelinePlay { from: None }]);
        cue(&mut state, vec![clip(0, 2)]);
        cue(&mut state, vec![CueAction::TimelineStop, clip(0, 2)]);
        cue(&mut state, vec![clip(1, 0)]);
        state.cues.list.cues[8].enabled = false;
        let found = problems(&state, &clips);
        let said = |id: u64| {
            found
                .iter()
                .find(|(cue, _)| *cue == id)
                .map(|(_, problem)| problem.as_str())
        };
        assert_eq!(said(1), None);
        assert_eq!(said(2), Some("clip A3 is still loading"));
        assert_eq!(said(3), Some("clip B1 is empty"));
        assert_eq!(said(4), Some("scene 5 is empty"));
        assert_eq!(said(5), Some("its snapshot was deleted"));
        assert_eq!(said(6), Some("the timeline is empty"));
        assert_eq!(said(7), Some("the timeline has the decks"));
        assert_eq!(said(8), Some("clip A3 is still loading"));
        assert_eq!(said(9), None, "a cue that is off cannot go wrong");
        clips.fail_restore(lost, "/lost.mov".into(), "gone".into());
        assert_eq!(problems(&state, &clips)[0].1, "clip A3 is offline");
    }

    #[test]
    fn a_recorded_cue_brings_back_the_clips_and_the_mix() {
        let mut state = UiState::default();
        let mixer = FourDeckMixer::default();
        let mut clips = ClipBank::default();
        clips.restore_active(DeckId::ALL[2], Some(5));
        state.crossfader = 0.8;
        let mut cues = std::mem::take(&mut state.cues);
        record_cue(&mut state, &mut cues, &mixer, &clips);
        assert_eq!(
            cues.list.cues[0].actions,
            [
                CueAction::LaunchClip { deck: 2, slot: 5 },
                CueAction::Snapshot { id: 1 },
            ]
        );
        assert_eq!(cues.snapshots[0].mix.master.crossfader, 0.8);
        assert_eq!(cues.snapshots[0].name, "Cue 1");
        // On the timeline, the cue is the place in it.
        state.session_editor.armed = true;
        state.session_editor.frame = 77;
        record_cue(&mut state, &mut cues, &mixer, &clips);
        assert_eq!(
            cues.list.cues[1].actions[0],
            CueAction::TimelinePlay { from: Some(77) }
        );
        assert!(cues.list.validate().is_ok());
    }

    #[test]
    fn a_recorded_cue_keeps_what_a_generator_was_drawing() {
        use virtual_generate::{GeneratorSettings, RecursivePattern};
        let mut state = UiState::default();
        let mut mixer = FourDeckMixer::default();
        let clips = ClipBank::default();
        let settings = GeneratorSettings {
            pattern: RecursivePattern::Plexus,
            glow: 0.5,
            ..Default::default()
        };
        mixer.deck_mut(DeckId::ALL[1]).state =
            virtual_media::DeckState::Generator(settings.clone());
        let mut cues = std::mem::take(&mut state.cues);
        record_cue(&mut state, &mut cues, &mixer, &clips);
        // The same picture again needs no second look.
        record_cue(&mut state, &mut cues, &mixer, &clips);
        assert_eq!(state.generator_studio.looks.len(), 1);
        let look = state.generator_studio.looks[0].clone();
        assert_eq!(look.settings, settings);
        let wanted = CueAction::GeneratorLook {
            deck: 1,
            id: look.id,
        };
        assert_eq!(cues.list.cues[0].actions[0], wanted);
        assert_eq!(cues.list.cues[1].actions[0], wanted);
        state.cues = cues;
        assert_eq!(problems(&state, &clips), []);
        state.generator_studio.looks.clear();
        let found = problems(&state, &clips);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1, "its generator look was deleted");
    }

    #[test]
    fn one_press_is_one_undo_step() {
        let mut cues = CueState::default();
        let before = cues.book();
        cues.add_cue();
        cues.track(before, false);
        for (step, fade) in [1.0, 2.0, 3.0].into_iter().enumerate() {
            let before = cues.book();
            cues.list.cues[0].fade = fade;
            cues.track(before, step < 2);
        }
        cues.undo();
        assert_eq!(cues.list.cues[0].fade, 0.0);
        cues.undo();
        assert!(cues.list.is_empty());
        cues.redo();
        cues.redo();
        assert_eq!(cues.list.cues[0].fade, 3.0);
        // Undoing while the pointer is still down undoes that edit.
        let before = cues.book();
        cues.list.cues[0].fade = 9.0;
        cues.track(before, true);
        cues.undo();
        assert_eq!(cues.list.cues[0].fade, 3.0);
    }

    #[test]
    fn text_is_cut_to_what_a_project_accepts() {
        let mut text = "ééééééééé".to_owned();
        fit(&mut text, 16);
        assert_eq!(text, "éééééééé");
        fit(&mut text, 3);
        assert_eq!(text, "é");
    }

    #[test]
    fn cue_keys_only_act_where_the_cues_can_be_seen() {
        let mut state = UiState {
            workspace: Workspace::Cues,
            ..Default::default()
        };
        assert!(!state.cue_keys(), "no cues, no keys");
        cue(&mut state, Vec::new());
        assert!(state.cue_keys());
        state.workspace = Workspace::Performance;
        assert!(!state.cue_keys());
        state.show_mode = true;
        assert!(state.cue_keys());
    }
}
