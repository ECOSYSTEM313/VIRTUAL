//! Applies a timeline clip's look to the deck it plays on. Used for every
//! frame by the live output, the Program preview and movie export, so the
//! three agree. It works on the copy of the mixer settings a frame is drawn
//! with: the operator's own deck settings are never changed.
//!
//! Combination rule: opacity and scale multiply the deck's, position,
//! rotation and crop add to it, and an effect the clip sets replaces the
//! deck's amount for that effect.

use virtual_core::sequence::{SequenceClip, ShowSequence};
use virtual_core::sequence_look::{LookGroup, LookParam, Transition, TransitionKind};
use virtual_render::{
    CrossingShape, CrossingSide, DeckCrossing, DeckEffects, DeckTransform, EffectGroup, EffectSlot,
    MixerParams,
};

/// Width of a wipe's soft edge, as a fraction of the picture.
const WIPE_SOFTNESS: f32 = 0.02;

/// Set everything about a deck that its clip decides at a sequence frame.
pub(crate) fn apply(
    params: &mut MixerParams,
    deck: usize,
    sequence: &ShowSequence,
    clip: &SequenceClip,
    frame: u64,
) {
    let side = side(params, deck, 0, sequence, clip, frame);
    params.levels[deck] = side.level;
    params.transforms[deck] = side.transform;
    params.effects[deck] = side.effects;
}

/// How a clip looks on a deck, given what the operator set there.
fn side(
    params: &MixerParams,
    deck: usize,
    picture: usize,
    sequence: &ShowSequence,
    clip: &SequenceClip,
    frame: u64,
) -> CrossingSide {
    CrossingSide {
        picture,
        level: params.levels[deck] * sequence.picture_level(clip, frame),
        transform: transform(params.transforms[deck], clip, frame),
        effects: effects(params.effects[deck], clip, frame),
    }
}

/// A transition as the compositor draws it. `params` holds what the operator
/// set on the deck, and `pictures` where the outgoing and incoming clips'
/// frames are.
pub(crate) fn crossing(
    params: &MixerParams,
    deck: usize,
    sequence: &ShowSequence,
    transition: &Transition<'_>,
    frame: u64,
    pictures: [usize; 2],
) -> DeckCrossing {
    let amount = transition.amount(frame);
    let look = |picture, clip, incoming| {
        let mut side = side(params, deck, picture, sequence, clip, frame);
        let (shift, scale) = transition.kind.motion(amount, incoming);
        for (position, shift) in side.transform.position.iter_mut().zip(shift) {
            // A deck position of 2 is one whole frame.
            *position += shift * 2.0;
        }
        side.transform.scale *= scale;
        side
    };
    let (shape, softness) = match transition.kind {
        TransitionKind::Dissolve | TransitionKind::Dip | TransitionKind::Zoom => {
            (CrossingShape::Dissolve, WIPE_SOFTNESS)
        }
        TransitionKind::WipeRight => (CrossingShape::WipeRight, WIPE_SOFTNESS),
        TransitionKind::WipeLeft => (CrossingShape::WipeLeft, WIPE_SOFTNESS),
        TransitionKind::WipeDown => (CrossingShape::WipeDown, WIPE_SOFTNESS),
        TransitionKind::WipeUp => (CrossingShape::WipeUp, WIPE_SOFTNESS),
        // Two pictures edge to edge: the seam between them is hard.
        TransitionKind::PushRight => (CrossingShape::WipeRight, 0.0),
        TransitionKind::PushLeft => (CrossingShape::WipeLeft, 0.0),
        TransitionKind::PushDown => (CrossingShape::WipeDown, 0.0),
        TransitionKind::PushUp => (CrossingShape::WipeUp, 0.0),
    };
    DeckCrossing {
        deck,
        shape,
        progress: amount,
        softness,
        from: look(pictures[0], transition.from, false),
        to: look(pictures[1], transition.to, true),
    }
}

fn offset(clip: &SequenceClip, frame: u64) -> i64 {
    frame as i64 - clip.start as i64
}

fn transform(base: DeckTransform, clip: &SequenceClip, frame: u64) -> DeckTransform {
    let value = |param| clip.look.value(param, offset(clip, frame));
    let mut result = base;
    for (axis, param) in [LookParam::PositionX, LookParam::PositionY]
        .into_iter()
        .enumerate()
    {
        result.position[axis] += value(param).unwrap_or(0.0);
    }
    result.scale *= value(LookParam::Scale).unwrap_or(1.0);
    if let Some(turns) = value(LookParam::Rotation) {
        // Whole turns look the same, so the sum stays within the deck's range.
        result.rotation = (result.rotation + turns) % 1.0;
    }
    for (edge, param) in [
        LookParam::CropLeft,
        LookParam::CropRight,
        LookParam::CropTop,
        LookParam::CropBottom,
    ]
    .into_iter()
    .enumerate()
    {
        result.crop[edge] += value(param).unwrap_or(0.0);
    }
    if result == base {
        base
    } else {
        result.sanitized()
    }
}

fn effects(base: DeckEffects, clip: &SequenceClip, frame: u64) -> DeckEffects {
    let mut result = base;
    for entry in &clip.look.params {
        let Some(stage) = stage(entry.param.group()) else {
            continue;
        };
        open_stage(&mut result, stage);
        *amount(&mut result, entry.param) = entry.at(offset(clip, frame));
    }
    if result == base {
        base
    } else {
        result.sanitized()
    }
}

/// The deck effect stage a group of clip parameters runs in.
fn stage(group: LookGroup) -> Option<EffectGroup> {
    match group {
        LookGroup::Motion => None,
        LookGroup::Color => Some(EffectGroup::Color),
        LookGroup::Geometry => Some(EffectGroup::Geometry),
        LookGroup::Stylize => Some(EffectGroup::Stylize),
    }
}

/// Make sure a stage runs. One the operator bypassed on the deck is opened
/// for the clip with the deck's own amounts taken out, so the clip shows its
/// effects without bringing back what was bypassed.
fn open_stage(effects: &mut DeckEffects, group: EffectGroup) {
    let runs = |slot: &EffectSlot| slot.group == group && !slot.bypassed && slot.mix > 0.0;
    if effects.slots.iter().any(runs) {
        return;
    }
    let index = effects
        .slots
        .iter()
        .position(|slot| slot.group == group)
        .or_else(|| effects.slots.iter().position(|slot| slot.bypassed))
        .unwrap_or(effects.slots.len() - 1);
    effects.slots[index] = EffectSlot::new(group);
    for param in LookParam::ALL {
        if stage(param.group()) == Some(group) {
            *amount(effects, *param) = param.neutral();
        }
    }
    if group == EffectGroup::Geometry {
        effects.mirror = false;
    }
}

/// The deck setting an effect parameter drives. Motion parameters are not
/// effects and never reach this.
fn amount(effects: &mut DeckEffects, param: LookParam) -> &mut f32 {
    match param {
        LookParam::Hue => &mut effects.hue,
        LookParam::Contrast => &mut effects.contrast,
        LookParam::Saturation => &mut effects.saturation,
        LookParam::BlackLevel => &mut effects.black_level,
        LookParam::WhiteLevel => &mut effects.white_level,
        LookParam::Gamma => &mut effects.gamma,
        LookParam::BitReduction => &mut effects.bit_reduction,
        LookParam::Pixelate => &mut effects.pixelate,
        LookParam::Fractal => &mut effects.fractal,
        LookParam::SpiralFold => &mut effects.spiral_fold,
        LookParam::KaliFold => &mut effects.kali_fold,
        LookParam::KochFold => &mut effects.koch_fold,
        LookParam::JuliaFold => &mut effects.julia_fold,
        LookParam::PolynomialFold => &mut effects.polynomial_fold,
        LookParam::WaveDistort => &mut effects.wave_distort,
        LookParam::VortexDistort => &mut effects.vortex_distort,
        LookParam::Jitter => &mut effects.jitter,
        LookParam::BlockJitter => &mut effects.block_jitter,
        LookParam::RgbJitter => &mut effects.rgb_jitter,
        LookParam::Blacklight => &mut effects.blacklight,
        LookParam::FindEdges => &mut effects.find_edges,
        LookParam::LumaKey => &mut effects.luma_key,
        LookParam::Neon => &mut effects.neon,
        LookParam::Bloom => &mut effects.bloom,
        LookParam::Opacity
        | LookParam::PositionX
        | LookParam::PositionY
        | LookParam::Scale
        | LookParam::Rotation
        | LookParam::CropLeft
        | LookParam::CropRight
        | LookParam::CropTop
        | LookParam::CropBottom => unreachable!("motion is not a deck effect"),
    }
}

impl crate::State {
    /// The clip whose look a deck wears right now: the one the armed
    /// timeline has playing on it.
    pub(crate) fn live_clip(&self, deck: usize) -> Option<&SequenceClip> {
        let editor = &self.ui.session_editor;
        editor.active[deck]
            .filter(|_| editor.armed)
            .and_then(|id| self.ui.sequence.clip(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> SequenceClip {
        serde_json::from_value(serde_json::json!({
            "id": 1, "track": 0, "asset": 1, "name": "shot",
            "start": 100, "duration": 50, "source_in": 0
        }))
        .unwrap()
    }

    #[test]
    fn a_clip_without_a_look_leaves_the_deck_exactly_as_it_was() {
        let mut params = MixerParams::default();
        params.effects[1].contrast = 1.7;
        params.transforms[1].scale = 0.4;
        params.levels[1] = 0.6;
        let before = params;
        let sequence = ShowSequence {
            clips: vec![clip()],
            ..Default::default()
        };
        apply(&mut params, 1, &sequence, &sequence.clips[0], 120);
        assert_eq!(params.effects, before.effects);
        assert_eq!(params.transforms, before.transforms);
        assert_eq!(params.levels, before.levels);
    }

    #[test]
    fn motion_combines_with_the_deck_and_effects_replace_its_amounts() {
        let mut shot = clip();
        shot.look.set(LookParam::Opacity, 0, 0.5);
        shot.look.set(LookParam::Scale, 0, 2.0);
        shot.look.set(LookParam::PositionX, 0, 0.25);
        shot.look.set(LookParam::Rotation, 0, 0.75);
        shot.look.set(LookParam::Contrast, 0, 1.2);
        let sequence = ShowSequence {
            clips: vec![shot],
            ..Default::default()
        };
        let mut params = MixerParams::default();
        params.levels[0] = 0.5;
        params.transforms[0].scale = 0.5;
        params.transforms[0].position[0] = 0.5;
        params.transforms[0].rotation = 0.5;
        params.effects[0].contrast = 3.0;
        params.effects[0].saturation = 0.2;
        apply(&mut params, 0, &sequence, &sequence.clips[0], 110);
        assert_eq!(params.levels[0], 0.25);
        assert_eq!(params.transforms[0].scale, 1.0);
        assert_eq!(params.transforms[0].position[0], 0.75);
        assert_eq!(params.transforms[0].rotation, 0.25);
        assert_eq!(params.effects[0].contrast, 1.2);
        // An effect the clip does not set stays the deck's.
        assert_eq!(params.effects[0].saturation, 0.2);
        // Other decks are untouched.
        assert_eq!(params.effects[1], DeckEffects::default());
    }

    #[test]
    fn a_bypassed_stage_opens_for_the_clip_without_the_decks_amounts() {
        let mut shot = clip();
        shot.look.set(LookParam::Pixelate, 0, 0.05);
        let mut base = DeckEffects {
            wave_distort: 0.9,
            mirror: true,
            contrast: 2.0,
            ..Default::default()
        };
        for slot in &mut base.slots {
            slot.bypassed = true;
        }
        let result = effects(base, &shot, 100);
        assert_eq!((result.pixelate, result.wave_distort), (0.05, 0.0));
        assert!(!result.mirror);
        for slot in result.slots {
            assert_eq!(slot.bypassed, slot.group != EffectGroup::Geometry);
        }
        assert_eq!(
            result.contrast, 2.0,
            "a stage the clip does not use is kept"
        );
    }

    #[test]
    fn every_effect_parameter_reaches_its_own_setting_within_range() {
        for param in LookParam::ALL {
            if stage(param.group()).is_none() {
                continue;
            }
            for value in param.range() {
                let mut shot = clip();
                shot.look.set(*param, 0, value);
                let mut result = effects(DeckEffects::default(), &shot, 100);
                assert_eq!(*amount(&mut result, *param), value, "{param:?}");
                let neutral = DeckEffects::default();
                assert_eq!(result != neutral, value != param.neutral(), "{param:?}");
            }
        }
    }
}
