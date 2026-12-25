//! The mix as one value: capture it, recall part of it, fade to it.
//!
//! A mix is how the decks are blended and treated. What they play (clips,
//! cameras, generators), blackout and freeze are not part of it.
//!
//! Hands win. While a fade runs, a fader the operator (or an envelope, or a
//! controller) moves leaves the fade and stays where it was put, and a deck
//! whose switches are changed leaves it altogether.

use virtual_media::{CrossfadeBus, DeckId, FourDeckMixer};
use virtual_render::{
    DeckEffects, DeckLfos, DeckPackageSlot, DeckTransform, LayerBlendMode, MasterEffectChain,
    MasterEffectKind, MasterModulation,
};

use crate::ui::UiState;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeckMix {
    pub level: f32,
    pub bus: CrossfadeBus,
    pub solo: bool,
    pub bypassed: bool,
    /// Treats what is beneath the deck instead of showing its source.
    pub adjustment: bool,
    pub transform: DeckTransform,
    pub blend_mode: LayerBlendMode,
    pub effects: DeckEffects,
    pub package: DeckPackageSlot,
    pub lfos: DeckLfos,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MasterMix {
    pub crossfader: f32,
    pub equal_power: bool,
    pub opacity: f32,
    pub layer_order: [u8; 4],
    pub pinned_deck: Option<DeckId>,
    pub effects: MasterEffectChain,
    pub modulation: MasterModulation,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mix {
    pub decks: [DeckMix; 4],
    pub master: MasterMix,
}

/// The part of a mix a snapshot recalls.
pub(crate) type MixScope = virtual_io::SnapshotScopeProject;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snapshot {
    pub id: u64,
    pub name: String,
    pub scope: MixScope,
    pub mix: Mix,
}

/// The parts of a mix that are released separately: four decks and the master.
const PARTS: usize = 5;

impl DeckMix {
    pub fn capture(ui: &UiState, mixer: &FourDeckMixer, deck: DeckId) -> Self {
        let index = deck.index();
        Self {
            level: mixer.deck(deck).level,
            bus: mixer.deck(deck).bus,
            solo: ui.solo[index],
            bypassed: bypass(ui)[index],
            adjustment: ui.adjustments[index],
            transform: ui.transforms[index],
            blend_mode: ui.blend_modes[index],
            effects: ui.effects[index],
            package: ui.deck_packages[index].clone(),
            lfos: ui.lfos[index],
        }
    }

    pub fn apply(&self, ui: &mut UiState, mixer: &mut FourDeckMixer, deck: DeckId) {
        let index = deck.index();
        mixer.deck_mut(deck).level = self.level;
        mixer.deck_mut(deck).bus = self.bus;
        ui.solo[index] = self.solo;
        match &mut ui.session_editor.saved_bypass {
            Some(saved) => saved[index] = self.bypassed,
            None => ui.bypassed[index] = self.bypassed,
        }
        ui.adjustments[index] = self.adjustment;
        ui.transforms[index] = self.transform;
        ui.blend_modes[index] = self.blend_mode;
        ui.effects[index] = self.effects;
        ui.deck_packages[index] = self.package.clone();
        ui.lfos[index] = self.lfos;
    }

    fn faders(&mut self) -> Vec<&mut f32> {
        let DeckEffects {
            slots,
            contrast,
            saturation,
            hue,
            black_level,
            white_level,
            gamma,
            pixelate,
            luma_key,
            neon,
            fractal,
            spiral_fold,
            kali_fold,
            koch_fold,
            jitter,
            wave_distort,
            vortex_distort,
            block_jitter,
            rgb_jitter,
            julia_fold,
            polynomial_fold,
            find_edges,
            bit_reduction,
            blacklight,
            bloom,
            bloom_threshold,
            bloom_radius,
            bloom_chroma,
            mirror: _,
        } = &mut self.effects;
        let mut faders = vec![
            &mut self.level,
            &mut self.transform.scale,
            &mut self.transform.rotation,
            contrast,
            saturation,
            hue,
            black_level,
            white_level,
            gamma,
            pixelate,
            luma_key,
            neon,
            fractal,
            spiral_fold,
            kali_fold,
            koch_fold,
            jitter,
            wave_distort,
            vortex_distort,
            block_jitter,
            rgb_jitter,
            julia_fold,
            polynomial_fold,
            find_edges,
            bit_reduction,
            blacklight,
            bloom,
            bloom_threshold,
            bloom_radius,
            bloom_chroma,
            &mut self.package.mix,
        ];
        faders.extend(&mut self.transform.position);
        faders.extend(&mut self.transform.crop);
        faders.extend(slots.iter_mut().map(|slot| &mut slot.mix));
        faders.extend(self.package.parameters.iter_mut().map(|p| &mut p.value));
        faders.extend(self.package.modulation.iter_mut().map(|r| &mut r.amount));
        // An LFO's rate is a switch, not a fader: its phase is time × rate, so
        // gliding the rate would spin the modulation wildly.
        for lane in &mut self.lfos.lanes {
            faders.extend([&mut lane.depth, &mut lane.offset]);
        }
        faders.extend(self.lfos.routes.iter_mut().map(|route| &mut route.amount));
        faders
    }
}

/// The operator's deck mutes. While the timeline is armed it holds the decks'
/// own, and these are what it gives back.
fn bypass(ui: &UiState) -> [bool; 4] {
    ui.session_editor.saved_bypass.unwrap_or(ui.bypassed)
}

impl MasterMix {
    pub fn capture(ui: &UiState) -> Self {
        Self {
            crossfader: ui.crossfader,
            equal_power: ui.equal_power,
            opacity: ui.master_opacity,
            layer_order: ui.layer_order,
            pinned_deck: ui.pinned_deck,
            effects: ui.master_effects.clone(),
            modulation: ui.master_modulation,
        }
    }

    pub fn apply(&self, ui: &mut UiState) {
        ui.crossfader = self.crossfader;
        ui.equal_power = self.equal_power;
        ui.master_opacity = self.opacity;
        ui.layer_order = self.layer_order;
        ui.pinned_deck = self.pinned_deck;
        ui.master_effects = self.effects.clone();
        ui.master_modulation = self.modulation;
    }

    fn faders(&mut self) -> Vec<&mut f32> {
        let mut faders = vec![&mut self.crossfader, &mut self.opacity];
        for slot in &mut self.effects.slots {
            faders.extend([&mut slot.mix, &mut slot.amount, &mut slot.feedback]);
            faders.extend(slot.parameters.iter_mut().map(|p| &mut p.value));
        }
        for lfo in &mut self.modulation.lfos {
            faders.extend([&mut lfo.depth, &mut lfo.offset]);
        }
        faders.extend(self.modulation.routes.iter_mut().map(|r| &mut r.amount));
        faders
    }
}

impl Mix {
    pub fn capture(ui: &UiState, mixer: &FourDeckMixer) -> Self {
        Self {
            decks: DeckId::ALL.map(|deck| DeckMix::capture(ui, mixer, deck)),
            master: MasterMix::capture(ui),
        }
    }

    pub fn apply(&self, ui: &mut UiState, mixer: &mut FourDeckMixer) {
        for (deck, mix) in DeckId::ALL.into_iter().zip(&self.decks) {
            mix.apply(ui, mixer, deck);
        }
        self.master.apply(ui);
    }

    /// This mix where `scope` reaches, and `current` everywhere else.
    pub fn within(&self, scope: MixScope, current: &Self) -> Self {
        let mut result = current.clone();
        for (index, deck) in result.decks.iter_mut().enumerate() {
            if !scope.decks[index] {
                continue;
            }
            let stored = &self.decks[index];
            if scope.mix {
                deck.level = stored.level;
                deck.bus = stored.bus;
                deck.solo = stored.solo;
                deck.bypassed = stored.bypassed;
                deck.adjustment = stored.adjustment;
                deck.blend_mode = stored.blend_mode;
            }
            if scope.motion {
                deck.transform = stored.transform;
            }
            if scope.effects {
                deck.effects = stored.effects;
                let modulation = deck.package.modulation;
                deck.package = stored.package.clone();
                deck.package.modulation = modulation;
            }
            if scope.modulation {
                deck.lfos = stored.lfos;
                deck.package.modulation = stored.package.modulation;
            }
        }
        if scope.mix {
            result.master.crossfader = self.master.crossfader;
            result.master.equal_power = self.master.equal_power;
            result.master.layer_order = self.master.layer_order;
            result.master.pinned_deck = self.master.pinned_deck;
        }
        if scope.master {
            result.master.opacity = self.master.opacity;
            result.master.effects = self.master.effects.clone();
            if scope.modulation {
                result.master.modulation = self.master.modulation;
            }
        }
        result
    }

    /// What going from this mix to `next` changes, in the operator's words.
    pub fn changes(&self, next: &Self) -> Vec<String> {
        let mut changes = Vec::new();
        for (deck, (from, to)) in DeckId::ALL.iter().zip(self.decks.iter().zip(&next.decks)) {
            let mut parts = Vec::new();
            for (differs, name) in [
                (from.level != to.level, "level"),
                (from.bus != to.bus, "bus"),
                (from.solo != to.solo, "solo"),
                (from.bypassed != to.bypassed, "mute"),
                (from.adjustment != to.adjustment, "adjustment layer"),
                (from.blend_mode != to.blend_mode, "blend"),
                (from.transform != to.transform, "motion"),
                (
                    from.effects != to.effects || from.package != to.package,
                    "effects",
                ),
                (from.lfos != to.lfos, "modulation"),
            ] {
                if differs {
                    parts.push(name);
                }
            }
            if !parts.is_empty() {
                changes.push(format!("Deck {}: {}", deck.label(), parts.join(", ")));
            }
        }
        let (from, to) = (&self.master, &next.master);
        for (differs, name) in [
            (from.crossfader != to.crossfader, "Crossfader"),
            (from.equal_power != to.equal_power, "Crossfade curve"),
            (
                from.layer_order != to.layer_order || from.pinned_deck != to.pinned_deck,
                "Layers",
            ),
            (from.opacity != to.opacity, "Master level"),
            (from.effects != to.effects, "Master effects"),
            (from.modulation != to.modulation, "Master modulation"),
        ] {
            if differs {
                changes.push(name.to_owned());
            }
        }
        changes
    }

    fn faders(&mut self, part: usize) -> Vec<&mut f32> {
        match self.decks.get_mut(part) {
            Some(deck) => deck.faders(),
            None => self.master.faders(),
        }
    }

    fn values(&self, part: usize) -> Vec<f32> {
        self.clone()
            .faders(part)
            .into_iter()
            .map(|fader| *fader)
            .collect()
    }

    /// Whether one part of two mixes differs in anything but its faders.
    fn switches_differ(&self, other: &Self, part: usize) -> bool {
        let level = |mix: &Self| {
            let mut mix = mix.clone();
            for fader in mix.faders(part) {
                *fader = 0.0;
            }
            mix
        };
        let (a, b) = (level(self), level(other));
        match part {
            0..=3 => a.decks[part] != b.decks[part],
            _ => a.master != b.master,
        }
    }

    fn copy_part(&mut self, other: &Self, part: usize) {
        match part {
            0..=3 => self.decks[part] = other.decks[part].clone(),
            _ => self.master = other.master.clone(),
        }
    }
}

/// A mix on its way to another.
pub(crate) struct Fade {
    /// The snapshot it leads to.
    pub name: String,
    elapsed: f64,
    duration: f64,
    /// What was last written, so that another hand can be told apart.
    written: Mix,
    start: [Vec<f32>; PARTS],
    end: [Vec<f32>; PARTS],
    /// Faders somebody else has taken.
    taken: [Vec<bool>; PARTS],
    /// Parts whose switches somebody else has changed.
    left: [bool; PARTS],
    target: Mix,
}

impl Fade {
    /// Begin at `current`. Switches turn on at once and off at the end, so
    /// what they gate fades both ways.
    pub fn new(name: String, current: &Mix, target: Mix, seconds: f64) -> Self {
        // The switches to run the fade with, and the levels it starts and
        // ends at with them set that way.
        let mut start = target.clone();
        let mut end = target.clone();
        for index in 0..4 {
            let now = &current.decks[index];
            let to = &target.decks[index];
            let (from, until) = (&mut start.decks[index], &mut end.decks[index]);
            let lfos = from.lfos;
            *from = DeckMix {
                bus: to.bus,
                solo: to.solo,
                bypassed: to.bypassed,
                adjustment: to.adjustment,
                blend_mode: to.blend_mode,
                package: from.package.clone(),
                ..now.clone()
            };
            // Effect stages, flips and LFOs switch over; amounts carry on
            // from where they are.
            from.transform.flip_horizontal = to.transform.flip_horizontal;
            from.transform.flip_vertical = to.transform.flip_vertical;
            from.transform.source_mode = to.transform.source_mode;
            from.effects.slots = to.effects.slots;
            from.effects.mirror = to.effects.mirror;
            for (slot, was) in from.effects.slots.iter_mut().zip(now.effects.slots) {
                if slot.group == was.group {
                    slot.mix = if was.bypassed { 0.0 } else { was.mix };
                }
            }
            from.lfos = lfos;
            for (lane, was) in from.lfos.lanes.iter_mut().zip(now.lfos.lanes) {
                lane.depth = if was.enabled { was.depth } else { 0.0 };
                lane.offset = was.offset;
            }
            for (route, was) in from.lfos.routes.iter_mut().zip(now.lfos.routes) {
                let same = was.enabled && was.source == route.source && was.target == route.target;
                route.amount = if same { was.amount } else { 0.0 };
            }
            // A muted deck fades up from nothing, and one being muted fades
            // to nothing before the mute.
            if now.bypassed && !to.bypassed {
                from.level = 0.0;
            } else if to.bypassed && !now.bypassed {
                (from.bypassed, until.bypassed) = (false, false);
                until.level = 0.0;
            }
            if now.package.active() && to.package.package_id.is_empty() {
                until.package = now.package.clone();
                until.package.mix = 0.0;
                from.package = now.package.clone();
            } else if now.package.package_id == to.package.package_id
                && now.package.patch == to.package.patch
            {
                from.package.mix = if now.package.bypassed {
                    0.0
                } else {
                    now.package.mix
                };
                carry(&mut from.package.parameters, &now.package.parameters);
                if to.package.bypassed && !now.package.bypassed {
                    (from.package.bypassed, until.package.bypassed) = (false, false);
                    until.package.mix = 0.0;
                }
            } else {
                from.package.mix = 0.0;
            }
        }
        start.master.crossfader = current.master.crossfader;
        start.master.opacity = current.master.opacity;
        for ((from, until), now) in start
            .master
            .effects
            .slots
            .iter_mut()
            .zip(&mut end.master.effects.slots)
            .zip(&current.master.effects.slots)
        {
            let runs = |slot: &virtual_render::MasterEffectSlot| {
                slot.kind != MasterEffectKind::None && !slot.bypassed
            };
            let same = from.kind == now.kind && from.package_id == now.package_id;
            if runs(now) && !runs(until) {
                // On its way out: keep it running down to nothing.
                *from = now.clone();
                *until = now.clone();
                until.mix = 0.0;
            } else if same && runs(now) {
                (from.mix, from.amount, from.feedback) = (now.mix, now.amount, now.feedback);
                carry(&mut from.parameters, &now.parameters);
            } else {
                from.mix = 0.0;
            }
        }
        let modulation = &mut start.master.modulation;
        for (lfo, was) in modulation
            .lfos
            .iter_mut()
            .zip(current.master.modulation.lfos)
        {
            lfo.depth = if was.enabled { was.depth } else { 0.0 };
            lfo.offset = was.offset;
        }
        for (route, was) in modulation
            .routes
            .iter_mut()
            .zip(current.master.modulation.routes)
        {
            let same = was.enabled
                && (was.source, was.target_slot, was.parameter_key)
                    == (route.source, route.target_slot, route.parameter_key);
            route.amount = if same { was.amount } else { 0.0 };
        }
        let values = |mix: &Mix| std::array::from_fn(|part| mix.values(part));
        let (from, until): ([Vec<f32>; PARTS], [Vec<f32>; PARTS]) = (values(&start), values(&end));
        // A part the recall does not touch is nobody's but the operator's.
        let left = std::array::from_fn(|part| match part {
            0..=3 => current.decks[part] == target.decks[part],
            _ => current.master == target.master,
        });
        for (part, left) in left.iter().enumerate() {
            if *left {
                start.copy_part(current, part);
            }
        }
        Self {
            name,
            elapsed: 0.0,
            duration: seconds.max(0.0),
            taken: from.each_ref().map(|part| vec![false; part.len()]),
            start: from,
            end: until,
            // The first step writes this in full.
            written: start,
            left,
            target,
        }
    }

    pub fn progress(&self) -> f64 {
        if self.duration > 0.0 {
            (self.elapsed / self.duration).min(1.0)
        } else {
            1.0
        }
    }

    pub fn remaining(&self) -> f64 {
        (self.duration - self.elapsed).max(0.0)
    }

    /// Put the fade's first moment on the mixer.
    pub fn begin(&self) -> Mix {
        self.written.clone()
    }

    /// Move on by `seconds` from the mix as it stands. Returns the mix to
    /// apply and whether the fade has arrived.
    pub fn step(&mut self, current: &Mix, seconds: f64) -> (Mix, bool) {
        self.elapsed += seconds.max(0.0);
        let amount = self.progress() as f32;
        // Ease out of the old look and into the new one.
        let eased = amount * amount * (3.0 - 2.0 * amount);
        let mut next = current.clone();
        for part in 0..PARTS {
            if self.left[part] {
                continue;
            }
            let now = current.values(part);
            if now.len() != self.start[part].len() || current.switches_differ(&self.written, part) {
                self.left[part] = true;
                continue;
            }
            let written = self.written.values(part);
            let taken = &mut self.taken[part];
            for (index, value) in now.iter().enumerate() {
                taken[index] |= value.to_bits() != written[index].to_bits();
            }
            if amount >= 1.0 {
                // Arrive exactly, but for the faders others have taken.
                let kept: Vec<f32> = now;
                next.copy_part(&self.target, part);
                let mut faders = next.faders(part);
                if faders.len() == kept.len() {
                    for (index, fader) in faders.iter_mut().enumerate() {
                        if self.taken[part][index] {
                            **fader = kept[index];
                        }
                    }
                }
                continue;
            }
            for (index, fader) in next.faders(part).into_iter().enumerate() {
                if !taken[index] {
                    let (from, to) = (self.start[part][index], self.end[part][index]);
                    *fader = from + (to - from) * eased;
                }
            }
        }
        self.written = next.clone();
        (next, amount >= 1.0)
    }
}

/// Start matching parameters where they are now.
fn carry(
    from: &mut [virtual_render::EffectParameterValue],
    now: &[virtual_render::EffectParameterValue],
) {
    for parameter in from {
        if let Some(was) = now.iter().find(|was| was.id == parameter.id) {
            parameter.value = was.value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use virtual_render::{EffectParameterValue, MasterEffectSlot};

    fn current() -> Mix {
        Mix::capture(&UiState::default(), &FourDeckMixer::default())
    }

    /// A mix with something changed in every corner.
    fn other() -> Mix {
        let mut mix = current();
        mix.master.crossfader = 1.0;
        mix.master.opacity = 0.6;
        mix.master.layer_order = [3, 2, 1, 0];
        mix.master.pinned_deck = Some(DeckId::ALL[2]);
        mix.master.effects.slots[0] = MasterEffectSlot {
            kind: MasterEffectKind::Blur,
            mix: 0.8,
            amount: 0.4,
            ..Default::default()
        };
        mix.master.modulation.lfos[0].enabled = true;
        for (index, deck) in mix.decks.iter_mut().enumerate() {
            deck.level = 0.2 + index as f32 * 0.1;
            deck.blend_mode = LayerBlendMode::Add;
            deck.transform.scale = 0.5;
            deck.transform.position = [0.4, -0.2];
            deck.effects.contrast = 1.8;
            deck.effects.bloom = 0.7;
            deck.lfos.lanes[0].enabled = true;
            deck.lfos.lanes[0].depth = 0.9;
            deck.lfos.lanes[0].rate_hz = 3.0;
            deck.package.package_id = "some.package".into();
            deck.package.mix = 0.5;
            deck.package.parameters = vec![EffectParameterValue {
                id: "amount".into(),
                value: 4.0,
            }];
        }
        mix
    }

    #[test]
    fn a_mix_is_captured_and_put_back_whole() {
        let (mut ui, mut mixer) = (UiState::default(), FourDeckMixer::default());
        other().apply(&mut ui, &mut mixer);
        assert_eq!(Mix::capture(&ui, &mixer), other());
        // The armed timeline holds the decks' mutes; the operator's own are
        // kept aside and those are what a mix is about.
        ui.session_editor.saved_bypass = Some([false; 4]);
        ui.bypassed = [true; 4];
        let mut mix = Mix::capture(&ui, &mixer);
        assert!(!mix.decks[1].bypassed);
        mix.decks[1].bypassed = true;
        mix.apply(&mut ui, &mut mixer);
        assert_eq!(ui.bypassed, [true; 4]);
        assert_eq!(
            ui.session_editor.saved_bypass,
            Some([false, true, false, false])
        );
    }

    #[test]
    fn a_partial_recall_leaves_everything_else_alone() {
        let (now, stored) = (current(), other());
        let nothing = MixScope {
            decks: [true; 4],
            mix: false,
            motion: false,
            effects: false,
            modulation: false,
            master: false,
        };
        assert_eq!(stored.within(nothing, &now), now);
        assert_eq!(stored.within(MixScope::default(), &now), stored);
        let motion = stored.within(
            MixScope {
                decks: [false, true, false, false],
                motion: true,
                ..nothing
            },
            &now,
        );
        let mut want = now.clone();
        want.decks[1].transform = stored.decks[1].transform;
        assert_eq!(motion, want);
        let effects = stored.within(
            MixScope {
                effects: true,
                ..nothing
            },
            &now,
        );
        assert_eq!(effects.decks[0].effects, stored.decks[0].effects);
        assert_eq!(effects.decks[0].level, now.decks[0].level);
        assert_eq!(effects.decks[0].lfos, now.decks[0].lfos);
        assert_eq!(effects.master, now.master);
    }

    fn run(fade: &mut Fade, mix: &mut Mix, seconds: f64) -> bool {
        let (next, done) = fade.step(mix, seconds);
        *mix = next;
        done
    }

    #[test]
    fn a_fade_moves_every_fader_and_arrives_exactly() {
        let (now, stored) = (current(), other());
        let mut fade = Fade::new("look".into(), &now, stored.clone(), 2.0);
        let mut mix = fade.begin();
        // Faders start where they were; what is switched on starts at nothing.
        assert_eq!(mix.master.crossfader, now.master.crossfader);
        assert_eq!(mix.decks[0].level, now.decks[0].level);
        assert_eq!(mix.decks[0].effects.contrast, 1.0);
        assert_eq!(mix.decks[0].package.mix, 0.0);
        assert_eq!(mix.master.effects.slots[0].mix, 0.0);
        assert_eq!(mix.decks[0].lfos.lanes[0].depth, 0.0);
        // The rate is not swept: that would spin the phase.
        assert_eq!(mix.decks[0].lfos.lanes[0].rate_hz, 3.0);
        assert!(!run(&mut fade, &mut mix, 1.0));
        assert_eq!(mix.master.crossfader, 0.75);
        assert!((mix.decks[0].effects.contrast - 1.4).abs() < 1e-5);
        assert!((mix.decks[2].transform.scale - 0.75).abs() < 1e-5);
        assert!((fade.remaining() - 1.0).abs() < 1e-9);
        assert!(run(&mut fade, &mut mix, 1.5));
        assert_eq!(mix, stored);
        // No time at all is a cut.
        let mut cut = Fade::new("look".into(), &now, stored.clone(), 0.0);
        let mut mix = cut.begin();
        assert!(run(&mut cut, &mut mix, 0.0));
        assert_eq!(mix, stored);
        // And back, where everything switched on has to fade away first.
        let mut back = Fade::new("plain".into(), &stored, now.clone(), 1.0);
        let mut mix = back.begin();
        assert_eq!(mix.master.effects.slots[0], stored.master.effects.slots[0]);
        assert_eq!(mix.decks[0].package, stored.decks[0].package);
        run(&mut back, &mut mix, 0.5);
        assert_eq!(mix.master.effects.slots[0].mix, 0.4);
        assert_eq!(mix.decks[0].package.mix, 0.25);
        assert!(run(&mut back, &mut mix, 0.5));
        assert_eq!(mix, now);
    }

    #[test]
    fn muting_fades_the_deck_out_before_the_switch_and_unmuting_fades_it_in() {
        let now = current();
        let mut muted = now.clone();
        muted.decks[1].bypassed = true;
        let mut fade = Fade::new(String::new(), &now, muted.clone(), 1.0);
        let mut mix = fade.begin();
        run(&mut fade, &mut mix, 0.5);
        assert!(!mix.decks[1].bypassed);
        assert_eq!(mix.decks[1].level, now.decks[1].level * 0.5);
        run(&mut fade, &mut mix, 0.5);
        assert_eq!(mix, muted, "the level itself is not changed by a mute");
        let mut fade = Fade::new(String::new(), &muted, now.clone(), 1.0);
        let mut mix = fade.begin();
        assert_eq!((mix.decks[1].bypassed, mix.decks[1].level), (false, 0.0));
        run(&mut fade, &mut mix, 1.0);
        assert_eq!(mix, now);
    }

    #[test]
    fn a_hand_on_a_fader_or_a_switch_wins_over_the_fade() {
        let (now, stored) = (current(), other());
        let mut fade = Fade::new(String::new(), &now, stored.clone(), 1.0);
        let mut mix = fade.begin();
        run(&mut fade, &mut mix, 0.25);
        // The operator takes one fader on deck A and mutes deck B.
        mix.decks[0].level = 0.95;
        mix.decks[1].bypassed = true;
        let held = mix.decks[1].clone();
        run(&mut fade, &mut mix, 0.25);
        assert_eq!(mix.decks[0].level, 0.95);
        assert!(mix.decks[0].effects.contrast > 1.3, "the rest carries on");
        run(&mut fade, &mut mix, 0.5);
        assert_eq!(mix.decks[0].level, 0.95);
        assert_eq!(mix.decks[0].effects, stored.decks[0].effects);
        assert_eq!(mix.decks[1], held, "deck B is the operator's now");
        assert_eq!(mix.decks[2], stored.decks[2]);
        assert_eq!(mix.master, stored.master);
        // Loading another package mid-fade changes how many faders there are.
        let mut fade = Fade::new(String::new(), &now, stored.clone(), 1.0);
        let mut mix = fade.begin();
        mix.decks[3].package.parameters.clear();
        run(&mut fade, &mut mix, 1.0);
        assert!(mix.decks[3].package.parameters.is_empty());
        assert_eq!(mix.decks[0], stored.decks[0]);
    }
}
