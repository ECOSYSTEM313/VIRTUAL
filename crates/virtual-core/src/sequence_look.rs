//! How a timeline clip looks: picture settings with keyframes, and
//! transitions between clips that meet at a cut. Pure data and arithmetic;
//! renderers decide how a value reaches the picture.
//!
//! Time rule: keyframes sit at timeline frames counted from the clip's own
//! start, so moving a clip carries them. Trimming the head re-bases them, and
//! keyframes outside the clip are kept: a razor cut or a trim never changes
//! the value under any frame that remains, and trimming back restores the
//! curve that was there.

use serde::{Deserialize, Serialize};

use crate::CurveType;
use crate::sequence::{SequenceClip, ShowSequence, SourceLen};

/// Keyframes one parameter of a clip may hold.
pub const MAX_LOOK_KEYS: usize = 128;
/// Far outside any clip, near enough that arithmetic stays exact.
const MAX_KEY_FRAME: i64 = 100_000_000;
/// The shortest transition: one frame on each side of the cut.
pub const MIN_TRANSITION: u64 = 2;

/// Where a parameter belongs, for menus and for the effect stage it drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookGroup {
    Motion,
    Color,
    Geometry,
    Stylize,
}

impl LookGroup {
    pub const ALL: [Self; 4] = [Self::Motion, Self::Color, Self::Geometry, Self::Stylize];

    pub fn label(self) -> &'static str {
        match self {
            Self::Motion => "Motion",
            Self::Color => "Color",
            Self::Geometry => "Geometry",
            Self::Stylize => "Stylize",
        }
    }
}

/// Declares the parameters once: identity, label, group, range and the value
/// that changes nothing. The serialized name is the stable identity.
macro_rules! look_params {
    ($($name:ident, $label:literal, $group:ident, $low:literal, $high:literal, $neutral:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum LookParam { $($name),* }

        impl LookParam {
            pub const ALL: &'static [Self] = &[$(Self::$name),*];

            pub fn label(self) -> &'static str {
                match self { $(Self::$name => $label),* }
            }

            pub fn group(self) -> LookGroup {
                match self { $(Self::$name => LookGroup::$group),* }
            }

            /// Lowest and highest value.
            pub fn range(self) -> [f32; 2] {
                match self { $(Self::$name => [$low, $high]),* }
            }

            pub fn neutral(self) -> f32 {
                match self { $(Self::$name => $neutral),* }
            }
        }
    };
}

look_params! {
    Opacity, "Opacity", Motion, 0.0, 1.0, 1.0;
    PositionX, "Position X", Motion, -2.0, 2.0, 0.0;
    PositionY, "Position Y", Motion, -2.0, 2.0, 0.0;
    Scale, "Scale", Motion, 0.05, 4.0, 1.0;
    Rotation, "Rotation", Motion, -1.0, 1.0, 0.0;
    CropLeft, "Crop left", Motion, 0.0, 0.95, 0.0;
    CropRight, "Crop right", Motion, 0.0, 0.95, 0.0;
    CropTop, "Crop top", Motion, 0.0, 0.95, 0.0;
    CropBottom, "Crop bottom", Motion, 0.0, 0.95, 0.0;
    Hue, "Hue", Color, -1.0, 1.0, 0.0;
    Contrast, "Contrast", Color, 0.0, 4.0, 1.0;
    Saturation, "Saturation", Color, 0.0, 4.0, 1.0;
    BlackLevel, "Black level", Color, 0.0, 0.95, 0.0;
    WhiteLevel, "White level", Color, 0.01, 1.0, 1.0;
    Gamma, "Gamma", Color, 0.1, 4.0, 1.0;
    BitReduction, "Bit reduction", Color, 0.0, 1.0, 0.0;
    Pixelate, "Pixelate", Geometry, 0.0, 0.1, 0.0;
    Fractal, "Kaleidoscope", Geometry, 0.0, 1.0, 0.0;
    SpiralFold, "Spiral fold", Geometry, 0.0, 1.0, 0.0;
    KaliFold, "Kali fold", Geometry, 0.0, 1.0, 0.0;
    KochFold, "Koch fold", Geometry, 0.0, 1.0, 0.0;
    JuliaFold, "Julia fold", Geometry, 0.0, 1.0, 0.0;
    PolynomialFold, "Polynomial fold", Geometry, 0.0, 1.0, 0.0;
    WaveDistort, "Wave distortion", Geometry, 0.0, 1.0, 0.0;
    VortexDistort, "Vortex distortion", Geometry, 0.0, 1.0, 0.0;
    Jitter, "Jitter", Geometry, 0.0, 1.0, 0.0;
    BlockJitter, "Block jitter", Geometry, 0.0, 1.0, 0.0;
    RgbJitter, "RGB jitter", Geometry, 0.0, 1.0, 0.0;
    Blacklight, "Blacklight", Stylize, 0.0, 1.0, 0.0;
    FindEdges, "Find edges", Stylize, 0.0, 1.0, 0.0;
    LumaKey, "Luma key", Stylize, 0.0, 1.0, 0.0;
    Neon, "Neon", Stylize, 0.0, 1.0, 0.0;
    Bloom, "Bloom", Stylize, 0.0, 1.0, 0.0;
}

fn is_linear(curve: &CurveType) -> bool {
    *curve == CurveType::Linear
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookKey {
    /// Timeline frames from the clip's start; may lie outside the clip.
    pub frame: i64,
    pub value: f32,
    /// How the value travels from this keyframe to the next one.
    #[serde(default, skip_serializing_if = "is_linear")]
    pub curve: CurveType,
}

/// One parameter a clip sets: a constant, or a curve once it has keyframes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookValue {
    pub param: LookParam,
    /// Used while there are no keyframes.
    pub value: f32,
    /// In ascending frame order, one per frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<LookKey>,
}

impl LookValue {
    /// The value at a frame. Before the first and after the last keyframe
    /// the curve holds that keyframe's value.
    pub fn at(&self, frame: i64) -> f32 {
        let next = self.keys.partition_point(|key| key.frame <= frame);
        let Some(before) = next.checked_sub(1).map(|index| self.keys[index]) else {
            return self.keys.first().map_or(self.value, |key| key.value);
        };
        let Some(after) = self.keys.get(next) else {
            return before.value;
        };
        let span = (after.frame - before.frame) as f64;
        let weight = before.curve.shape((frame - before.frame) as f64 / span);
        before.value + (after.value - before.value) * weight as f32
    }

    pub fn key(&self, frame: i64) -> Option<&LookKey> {
        self.keys.iter().find(|key| key.frame == frame)
    }

    /// Add a keyframe, or change the value of the one already on this frame.
    pub fn set_key(&mut self, frame: i64, value: f32) -> bool {
        let index = self.keys.partition_point(|key| key.frame < frame);
        if let Some(key) = self.keys.get_mut(index).filter(|key| key.frame == frame) {
            key.value = value;
            return true;
        }
        if self.keys.len() >= MAX_LOOK_KEYS {
            return false;
        }
        // A keyframe dropped into a segment keeps the segment's curve.
        let curve = index
            .checked_sub(1)
            .map_or(CurveType::Linear, |previous| self.keys[previous].curve);
        self.keys.insert(
            index,
            LookKey {
                frame,
                value,
                curve,
            },
        );
        true
    }

    /// Drag a keyframe to another frame and value, held between its
    /// neighbours. Returns the frame it ended on.
    pub fn move_key(&mut self, from: i64, to: i64, value: f32) -> i64 {
        let Some(index) = self.keys.iter().position(|key| key.frame == from) else {
            return from;
        };
        let low = index
            .checked_sub(1)
            .map_or(i64::MIN, |previous| self.keys[previous].frame + 1);
        let high = self
            .keys
            .get(index + 1)
            .map_or(i64::MAX, |key| key.frame - 1);
        let [least, most] = self.param.range();
        let key = &mut self.keys[index];
        key.frame = to.clamp(low, high);
        if value.is_finite() {
            key.value = value.clamp(least, most);
        }
        key.frame
    }

    /// Remove a keyframe. Removing the last one leaves its value as a constant.
    pub fn remove_key(&mut self, frame: i64) {
        if let Some(index) = self.keys.iter().position(|key| key.frame == frame) {
            let key = self.keys.remove(index);
            if self.keys.is_empty() {
                self.value = key.value;
            }
        }
    }

    /// The nearest keyframe strictly before or after a frame.
    pub fn neighbour(&self, frame: i64, forward: bool) -> Option<i64> {
        let frames = self.keys.iter().map(|key| key.frame);
        if forward {
            frames.filter(|key| *key > frame).min()
        } else {
            frames.filter(|key| *key < frame).max()
        }
    }

    fn valid(&self) -> bool {
        let [low, high] = self.param.range();
        let fits = |value: f32| value.is_finite() && (low..=high).contains(&value);
        fits(self.value)
            && self.keys.len() <= MAX_LOOK_KEYS
            && self
                .keys
                .iter()
                .all(|key| fits(key.value) && key.frame.abs() <= MAX_KEY_FRAME)
            && self
                .keys
                .windows(2)
                .all(|pair| pair[0].frame < pair[1].frame)
    }
}

/// Every picture setting a clip carries. Parameters it does not list are left
/// as the track's deck has them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClipLook {
    pub params: Vec<LookValue>,
}

impl ClipLook {
    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }

    pub fn is_animated(&self) -> bool {
        self.params.iter().any(|param| !param.keys.is_empty())
    }

    pub fn get(&self, param: LookParam) -> Option<&LookValue> {
        self.params.iter().find(|entry| entry.param == param)
    }

    pub fn get_mut(&mut self, param: LookParam) -> Option<&mut LookValue> {
        self.params.iter_mut().find(|entry| entry.param == param)
    }

    /// The clip's value at a frame, if it sets this parameter.
    pub fn value(&self, param: LookParam, frame: i64) -> Option<f32> {
        self.get(param).map(|entry| entry.at(frame))
    }

    /// The parameter's entry, added at its neutral value when it is new.
    pub fn entry(&mut self, param: LookParam) -> &mut LookValue {
        let index = self
            .params
            .iter()
            .position(|entry| entry.param == param)
            .unwrap_or_else(|| {
                self.params.push(LookValue {
                    param,
                    value: param.neutral(),
                    keys: Vec::new(),
                });
                self.params.len() - 1
            });
        &mut self.params[index]
    }

    /// Set a value: the constant, or a keyframe at `frame` once animated.
    /// Returns whether it could be stored.
    pub fn set(&mut self, param: LookParam, frame: i64, value: f32) -> bool {
        let [low, high] = param.range();
        if !value.is_finite() {
            return false;
        }
        let value = value.clamp(low, high);
        let entry = self.entry(param);
        if entry.keys.is_empty() {
            entry.value = value;
            true
        } else {
            entry.set_key(frame, value)
        }
    }

    /// Start animating from the current value, or stop and hold the value
    /// at `frame`.
    pub fn set_animated(&mut self, param: LookParam, frame: i64, animated: bool) {
        let entry = self.entry(param);
        let value = entry.at(frame);
        if !animated {
            entry.value = value;
            entry.keys.clear();
        } else if entry.keys.is_empty() {
            entry.set_key(frame, value);
        }
    }

    pub fn remove(&mut self, param: LookParam) {
        self.params.retain(|entry| entry.param != param);
    }

    /// Move every keyframe, when the clip's start moves under them.
    pub(crate) fn shift(&mut self, frames: i64) {
        for key in self.params.iter_mut().flat_map(|entry| &mut entry.keys) {
            key.frame = key.frame.saturating_add(frames);
        }
    }

    /// Stretch keyframe times by `to / from`, when the clip is retimed.
    pub(crate) fn stretch(&mut self, from: u32, to: u32) {
        for entry in &mut self.params {
            for key in &mut entry.keys {
                let scaled = key.frame as f64 * f64::from(to) / f64::from(from.max(1));
                key.frame = scaled.round() as i64;
            }
            // Speeding up can bring two keyframes onto one frame.
            entry.keys.dedup_by_key(|key| key.frame);
        }
    }

    pub(crate) fn valid(&self) -> bool {
        self.params.iter().enumerate().all(|(index, entry)| {
            entry.valid()
                && self.params[..index]
                    .iter()
                    .all(|other| other.param != entry.param)
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    /// Both pictures mix; both sounds cross-fade.
    #[default]
    Dissolve,
    /// The outgoing clip fades out, then the incoming one fades in.
    Dip,
    WipeRight,
    WipeLeft,
    WipeDown,
    WipeUp,
    /// The incoming picture pushes the outgoing one out of the frame.
    PushRight,
    PushLeft,
    PushDown,
    PushUp,
    /// The camera dives into one picture and pulls out of the next.
    Zoom,
}

impl TransitionKind {
    pub const ALL: [Self; 11] = [
        Self::Dissolve,
        Self::Dip,
        Self::WipeRight,
        Self::WipeLeft,
        Self::WipeDown,
        Self::WipeUp,
        Self::PushRight,
        Self::PushLeft,
        Self::PushDown,
        Self::PushUp,
        Self::Zoom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dissolve => "Dissolve",
            Self::Dip => "Dip",
            Self::WipeRight => "Wipe right",
            Self::WipeLeft => "Wipe left",
            Self::WipeDown => "Wipe down",
            Self::WipeUp => "Wipe up",
            Self::PushRight => "Push right",
            Self::PushLeft => "Push left",
            Self::PushDown => "Push down",
            Self::PushUp => "Push up",
            Self::Zoom => "Zoom",
        }
    }

    /// Whether both clips are on screen at once, which needs source material
    /// beyond the cut from each of them.
    pub fn overlaps(self) -> bool {
        self != Self::Dip
    }

    /// How a transition moves one of its pictures when `amount` of it has
    /// passed: a shift in frame widths and heights, and a scale.
    pub fn motion(self, amount: f32, incoming: bool) -> ([f32; 2], f32) {
        // Both pictures of a push travel together, one frame apart.
        let travel = if incoming { amount - 1.0 } else { amount };
        match self {
            Self::PushRight => ([travel, 0.0], 1.0),
            Self::PushLeft => ([-travel, 0.0], 1.0),
            Self::PushDown => ([0.0, travel], 1.0),
            Self::PushUp => ([0.0, -travel], 1.0),
            Self::Zoom => ([0.0; 2], 1.0 + travel.abs()),
            _ => ([0.0; 2], 1.0),
        }
    }
}

/// A transition into a clip from the clip that ends where it starts. It is
/// centred on the cut, the odd frame falling after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipTransition {
    pub kind: TransitionKind,
    /// Length in sequence frames.
    pub duration: u64,
    /// How the picture eases from one clip to the other.
    #[serde(default, skip_serializing_if = "is_linear")]
    pub curve: CurveType,
}

/// A transition in place between its two clips.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition<'a> {
    pub from: &'a SequenceClip,
    pub to: &'a SequenceClip,
    pub kind: TransitionKind,
    pub curve: CurveType,
    /// Frames it covers: `start..end`, with the cut in between.
    pub start: u64,
    pub cut: u64,
    pub end: u64,
}

impl Transition<'_> {
    pub fn covers(&self, frame: u64) -> bool {
        (self.start..self.end).contains(&frame)
    }

    /// How far along a frame is: above 0 on the first frame and below 1 on
    /// the last, so the clips' own frames on either side complete it.
    pub fn progress(&self, frame: u64) -> f32 {
        let passed = (frame + 1).saturating_sub(self.start);
        (passed as f64 / (self.end - self.start + 1) as f64).min(1.0) as f32
    }

    /// How much of the change from one picture to the other has happened at
    /// a frame: the progress, eased.
    pub fn amount(&self, frame: u64) -> f32 {
        self.curve.shape(f64::from(self.progress(frame))) as f32
    }

    /// Opacity of the one clip a dip shows at a frame.
    fn dip(&self, frame: u64) -> f32 {
        let (passed, side) = if frame < self.cut {
            (self.cut - frame, self.cut - self.start)
        } else {
            (frame + 1 - self.cut, self.end - self.cut)
        };
        self.curve
            .shape((passed as f64 / (side + 1) as f64).min(1.0)) as f32
    }
}

impl SequenceClip {
    /// The source frame at an offset from the clip's start that may lie
    /// before it or past its end, where a transition reaches for more
    /// source. `None` is before the source begins.
    pub fn source_frame(&self, offset: i64) -> Option<u64> {
        if offset >= 0 && (offset as u64) < self.duration {
            return Some(self.source_at(offset as u64));
        }
        let passed = offset
            .checked_mul(i64::from(self.speed.unsigned_abs()))?
            .div_euclid(100);
        let frame = if self.reversed() {
            self.source_end() as i64 - 1 - passed
        } else {
            self.source_in as i64 + passed
        };
        u64::try_from(frame).ok()
    }
}

impl ShowSequence {
    /// The clip that ends exactly where this one starts, on its track.
    pub fn clip_before(&self, clip: &SequenceClip) -> Option<&SequenceClip> {
        self.clips
            .iter()
            .find(|other| other.track == clip.track && other.end() == clip.start)
    }

    fn clip_after(&self, clip: &SequenceClip) -> Option<&SequenceClip> {
        self.clips
            .iter()
            .find(|other| other.track == clip.track && other.start == clip.end())
    }

    /// The transition into a clip, when it has one and a clip to come from.
    /// A disabled clip on either side leaves a plain cut.
    pub fn transition_into<'a>(&'a self, clip: &'a SequenceClip) -> Option<Transition<'a>> {
        let transition = clip.transition?;
        let from = self
            .clip_before(clip)
            .filter(|from| from.enabled && clip.enabled)?;
        if transition.kind.overlaps() && (from.is_adjustment() || clip.is_adjustment()) {
            return None;
        }
        let before = transition.duration / 2;
        Some(Transition {
            from,
            to: clip,
            kind: transition.kind,
            curve: transition.curve,
            start: clip.start - before.min(from.duration),
            cut: clip.start,
            end: clip.start + (transition.duration - before).min(clip.duration),
        })
    }

    /// The transition out of a clip into the one that follows it.
    pub fn transition_out_of(&self, clip: &SequenceClip) -> Option<Transition<'_>> {
        self.transition_into(self.clip_after(clip)?)
    }

    /// The transition on screen on a track at a frame.
    pub fn transition_at(&self, track: u8, frame: u64) -> Option<Transition<'_>> {
        let clip = self.at(track, frame)?;
        self.transition_into(clip)
            .filter(|transition| transition.covers(frame))
            .or_else(|| {
                self.transition_out_of(clip)
                    .filter(|transition| transition.covers(frame))
            })
    }

    /// Fade lengths in effect: a transition takes the place of the fade on
    /// its side of the clip.
    pub fn fades(&self, clip: &SequenceClip) -> (u64, u64) {
        let fade = |length: u64, joined: bool| if joined { 0 } else { length };
        (
            fade(clip.fade_in, self.transition_into(clip).is_some()),
            fade(clip.fade_out, self.transition_out_of(clip).is_some()),
        )
    }

    /// How opaque a clip's picture is at a frame: its opacity, its fades and
    /// a dip through its ends. A fade starts and ends on a fully clear frame.
    pub fn picture_level(&self, clip: &SequenceClip, frame: u64) -> f32 {
        let offset = frame as i64 - clip.start as i64;
        let mut level = clip.look.value(LookParam::Opacity, offset).unwrap_or(1.0);
        let (fade_in, fade_out) = self.fades(clip);
        let left = clip.duration as i64 - 1 - offset;
        for (passed, length) in [(offset, fade_in), (left, fade_out)] {
            if length > 0 {
                level *= (passed as f64 / length as f64).clamp(0.0, 1.0) as f32;
            }
        }
        for transition in [self.transition_into(clip), self.transition_out_of(clip)]
            .into_iter()
            .flatten()
        {
            if !transition.kind.overlaps() && transition.covers(frame) {
                level *= transition.dip(frame);
            }
        }
        level
    }

    /// The longest transition of a kind that fits into a clip, or why none
    /// does. Each clip gives at most half of itself to a transition when it
    /// also has one at its other end, so two never meet.
    pub fn transition_room(
        &self,
        id: u64,
        kind: TransitionKind,
        source_len: SourceLen,
    ) -> Result<u64, &'static str> {
        let to = self.clip(id).ok_or("Select a clip")?;
        let from = self
            .clip_before(to)
            .ok_or("A transition needs a clip that ends where this one starts")?;
        if kind.overlaps() && (from.is_adjustment() || to.is_adjustment()) {
            return Err("An adjustment layer has no picture to mix: fade it, or use Dip");
        }
        let share = |clip: &SequenceClip, other: bool| clip.duration / if other { 2 } else { 1 };
        let mut before = share(from, from.transition.is_some());
        let mut after = share(
            to,
            self.clip_after(to)
                .is_some_and(|next| next.transition.is_some()),
        );
        if before.min(after) == 0 {
            return Err("The clips are too short for a transition");
        }
        if kind.overlaps() {
            before = before.min(Self::room(to, source_len).0.max(0) as u64);
            after = after.min(Self::room(from, source_len).1.max(0) as u64);
        }
        let room = (before.saturating_mul(2).saturating_add(1)).min(after.saturating_mul(2));
        if room < MIN_TRANSITION {
            return Err(
                "Not enough spare source at this cut: trim either clip, or use Dip, which needs none",
            );
        }
        Ok(room)
    }

    /// Put a transition at the cut into a clip, shortened to what fits.
    /// Returns the length it got.
    pub fn set_transition(
        &mut self,
        id: u64,
        kind: TransitionKind,
        duration: u64,
        source_len: SourceLen,
    ) -> Result<u64, &'static str> {
        let room = self.transition_room(id, kind, source_len)?;
        let duration = duration.clamp(MIN_TRANSITION, room);
        match self.clips.iter().position(|clip| clip.id == id) {
            Some(index) if !self.locked(self.clips[index].track) => {
                // Another kind or length keeps the easing.
                let curve = self.clips[index]
                    .transition
                    .map_or(CurveType::Linear, |transition| transition.curve);
                self.clips[index].transition = Some(ClipTransition {
                    kind,
                    duration,
                    curve,
                });
                Ok(duration)
            }
            _ => Err("The track is locked"),
        }
    }

    /// After an edit, shorten transitions that no longer fit and drop those
    /// whose clips no longer meet. Returns how many were dropped.
    pub fn settle_transitions(&mut self, source_len: SourceLen) -> usize {
        let mut dropped = 0;
        for index in 0..self.clips.len() {
            let clip = &self.clips[index];
            let Some(transition) = clip.transition.filter(|_| !self.locked(clip.track)) else {
                continue;
            };
            let settled = self
                .transition_room(clip.id, transition.kind, source_len)
                .ok()
                .map(|room| ClipTransition {
                    duration: transition.duration.min(room),
                    ..transition
                });
            dropped += usize::from(settled.is_none());
            self.clips[index].transition = settled;
        }
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sequence::Edge;

    fn clip(id: u64, start: u64, duration: u64, source_in: u64) -> SequenceClip {
        serde_json::from_value(serde_json::json!({
            "id": id, "track": 0, "asset": 1, "name": "shot",
            "start": start, "duration": duration, "source_in": source_in
        }))
        .unwrap()
    }

    fn sequence(clips: Vec<SequenceClip>) -> ShowSequence {
        ShowSequence {
            clips,
            ..Default::default()
        }
    }

    /// Every source is 200 frames long.
    fn length(_: &SequenceClip) -> Option<u64> {
        Some(200)
    }

    /// A clip from frame 100 to 160 whose opacity runs 0 → 1 over offsets
    /// 10 to 50.
    fn ramped() -> SequenceClip {
        let mut shot = clip(1, 100, 60, 40);
        let entry = shot.look.entry(LookParam::Opacity);
        entry.set_key(10, 0.0);
        entry.set_key(50, 1.0);
        shot
    }

    fn opacity(sequence: &ShowSequence, frame: u64) -> f32 {
        let clip = sequence.at(0, frame).unwrap();
        clip.look
            .value(LookParam::Opacity, frame as i64 - clip.start as i64)
            .unwrap()
    }

    #[test]
    fn keyframes_interpolate_hold_at_the_ends_and_edit_in_place() {
        let mut look = ramped().look;
        let value = |look: &ClipLook, frame| look.value(LookParam::Opacity, frame).unwrap();
        assert_eq!(value(&look, -5), 0.0);
        assert_eq!(value(&look, 30), 0.5);
        assert_eq!(value(&look, 400), 1.0);
        assert_eq!(look.value(LookParam::Scale, 0), None);
        // Curves belong to the keyframe a segment starts at.
        look.entry(LookParam::Opacity).keys[0].curve = CurveType::Step;
        assert_eq!((value(&look, 49), value(&look, 50)), (0.0, 1.0));
        look.entry(LookParam::Opacity).keys[0].curve = CurveType::Smooth;
        assert!(value(&look, 20) < 0.25 && value(&look, 30) == 0.5);
        // A new keyframe takes its segment's curve; the same frame is updated.
        assert!(look.set(LookParam::Opacity, 30, 0.8));
        assert!(look.set(LookParam::Opacity, 30, 9.0));
        let entry = look.get(LookParam::Opacity).unwrap();
        assert_eq!(entry.keys.len(), 3);
        assert_eq!(entry.key(30).unwrap().value, 1.0, "clamped to the range");
        assert_eq!(entry.key(30).unwrap().curve, CurveType::Smooth);
        assert_eq!(entry.neighbour(30, true), Some(50));
        assert_eq!(entry.neighbour(30, false), Some(10));
        assert_eq!(entry.neighbour(10, false), None);
        // Dragging one stops at its neighbours and at the ends of the range.
        let entry = look.entry(LookParam::Opacity);
        assert_eq!(entry.move_key(30, 90, -4.0), 49);
        assert_eq!(entry.key(49).unwrap().value, 0.0);
        assert_eq!(entry.move_key(49, 30, 1.0), 30);
        // Stopping the animation holds what is on screen.
        look.set_animated(LookParam::Opacity, 10, false);
        assert_eq!(value(&look, 300), 0.0);
        assert!(!look.is_animated());
        // The last keyframe removed leaves its value.
        look.set_animated(LookParam::Scale, 5, true);
        look.set(LookParam::Scale, 5, 2.0);
        look.entry(LookParam::Scale).remove_key(5);
        assert_eq!(look.value(LookParam::Scale, 0), Some(2.0));
        assert!(!look.set(LookParam::Scale, 0, f32::NAN));
    }

    #[test]
    fn cuts_and_trims_never_change_the_value_under_a_remaining_frame() {
        let original = sequence(vec![ramped()]);
        let same = |edited: &ShowSequence, what: &str| {
            for frame in 100..160 {
                if edited.at(0, frame).is_some() {
                    assert_eq!(
                        opacity(edited, frame),
                        opacity(&original, frame),
                        "{what} at {frame}"
                    );
                }
            }
        };
        let mut cut = original.clone();
        assert!(cut.split(1, 125) && cut.split(1, 113));
        same(&cut, "razor");
        let mut trimmed = original.clone();
        assert_eq!(trimmed.trim_edge(1, Edge::Head, 25, &length), 25);
        same(&trimmed, "head trim");
        // Trimming back out restores the clip exactly.
        assert_eq!(trimmed.trim_edge(1, Edge::Head, -25, &length), -25);
        assert_eq!(trimmed, original);
        let mut middle = original.clone();
        assert!(middle.clear_range(0, 120, 130));
        same(&middle, "lift");
        // Moving carries the curve along.
        let mut moved = original.clone();
        moved.move_clips(&[1], 30, 0);
        assert_eq!(opacity(&moved, 160), opacity(&original, 130));
        // A ripple head trim keeps the curve on the picture, not the clock.
        let mut rippled = original.clone();
        rippled.ripple_trim(1, Edge::Head, 20, &length, false);
        assert_eq!(opacity(&rippled, 110), opacity(&original, 130));
        // Half speed spreads the keyframes over the longer clip.
        let mut slow = original.clone();
        assert!(slow.set_speed(1, 50));
        assert_eq!(opacity(&slow, 160), opacity(&original, 130));
        assert!(slow.validate().is_ok());
    }

    #[test]
    fn transitions_need_a_cut_and_spare_source_and_say_what_is_missing() {
        // Sources 40..100 and 60..120 of 200: plenty on both sides.
        let mut cut = sequence(vec![clip(1, 0, 60, 40), clip(2, 60, 60, 60)]);
        let dissolve = TransitionKind::Dissolve;
        assert_eq!(cut.set_transition(2, dissolve, 21, &length), Ok(21));
        let transition = cut.transition_at(0, 60).unwrap();
        assert_eq!(
            (transition.start, transition.cut, transition.end),
            (50, 60, 71)
        );
        assert_eq!((transition.from.id, transition.to.id), (1, 2));
        assert!(cut.transition_at(0, 49).is_none() && cut.transition_at(0, 71).is_none());
        // Progress never repeats the clips' own frames, and is even.
        assert_eq!(transition.progress(50), 1.0 / 22.0);
        assert_eq!(transition.progress(60), 0.5);
        assert_eq!(transition.progress(70), 21.0 / 22.0);
        // It is limited by the clips…
        assert_eq!(cut.set_transition(2, dissolve, 500, &length), Ok(120));
        // …by what is left of the outgoing source (5 frames)…
        let short = |_: &SequenceClip| Some(105);
        cut.clips[1].source_in = 45;
        assert_eq!(cut.set_transition(2, dissolve, 30, &short), Ok(10));
        // …and by what precedes the incoming one (3 frames).
        cut.clips[1].source_in = 3;
        assert_eq!(cut.set_transition(2, dissolve, 30, &length), Ok(7));
        cut.clips[1].source_in = 0;
        let refused = cut
            .clone()
            .set_transition(2, dissolve, 30, &length)
            .unwrap_err();
        assert!(refused.contains("spare source"), "{refused}");
        // A dip shows one clip at a time and needs no spare source.
        assert_eq!(
            cut.set_transition(2, TransitionKind::Dip, 20, &length),
            Ok(20)
        );
        assert!(cut.set_transition(1, dissolve, 10, &length).is_err());
        cut.tracks[0].locked = true;
        assert!(
            cut.set_transition(2, TransitionKind::Dip, 10, &length)
                .is_err()
        );
        cut.tracks[0].locked = false;
        // A disabled neighbour leaves a plain cut without losing the setting.
        cut.clips[0].enabled = false;
        assert!(cut.transition_at(0, 60).is_none());
        assert_eq!(cut.settle_transitions(&length), 0);
        assert!(cut.clips[1].transition.is_some());
    }

    #[test]
    fn edits_shorten_or_drop_transitions_that_no_longer_fit() {
        let mut cut = sequence(vec![
            clip(1, 0, 60, 40),
            clip(2, 60, 60, 60),
            clip(3, 120, 60, 40),
        ]);
        cut.set_transition(2, TransitionKind::Dissolve, 40, &length)
            .unwrap();
        cut.set_transition(3, TransitionKind::Dissolve, 40, &length)
            .unwrap();
        // Two transitions on one clip never meet, however short it gets.
        let mut tight = cut.clone();
        tight.ripple_trim(2, Edge::Tail, -30, &length, false);
        assert_eq!(tight.settle_transitions(&length), 0);
        let spans: Vec<_> = tight
            .clips
            .iter()
            .filter_map(|clip| tight.transition_into(clip))
            .map(|transition| (transition.start, transition.end))
            .collect();
        assert!(spans[0].1 <= spans[1].0, "{spans:?}");
        // Pulled apart, there is no cut to cross.
        let mut apart = cut.clone();
        apart.move_clips(&[3], 10, 0);
        assert!(apart.transition_into(apart.clip(3).unwrap()).is_none());
        assert_eq!(apart.settle_transitions(&length), 1);
        assert!(apart.clip(3).unwrap().transition.is_none());
        // A razor cut puts no transition between its own pieces, and the
        // transitions at the outer ends stay.
        let mut razor = cut.clone();
        razor.split(2, 90);
        assert_eq!(razor.settle_transitions(&length), 0);
        assert!(razor.transition_at(0, 90).is_none());
        assert!(razor.transition_at(0, 60).is_some() && razor.transition_at(0, 120).is_some());
        assert!(razor.validate().is_ok());
    }

    #[test]
    fn source_frames_reach_past_both_ends_in_either_direction() {
        let forward = clip(1, 0, 10, 20);
        let frames: Vec<_> = [-2, -1, 0, 9, 10, 12]
            .map(|offset| forward.source_frame(offset))
            .into();
        assert_eq!(
            frames,
            [18, 19, 20, 29, 30, 32].map(Some).to_vec(),
            "continuous through the clip"
        );
        assert_eq!(forward.source_frame(-21), None);
        let mut reversed = clip(1, 0, 10, 20);
        reversed.speed = -100;
        let frames: Vec<_> = [-1, 0, 9, 10]
            .map(|offset| reversed.source_frame(offset))
            .into();
        assert_eq!(frames, [30, 29, 20, 19].map(Some).to_vec());
        // Whatever the speed, the longest transition stays inside the source.
        for speed in [10, 33, 50, 100, 150, 250, -10, -70, -100, -300] {
            let mut from = clip(1, 0, 37, 51);
            from.speed = speed;
            let mut to = clip(2, 37, 41, 47);
            to.speed = speed;
            let mut cut = sequence(vec![from, to]);
            if cut
                .set_transition(2, TransitionKind::Dissolve, 999, &length)
                .is_err()
            {
                continue;
            }
            let transition = cut.transition_at(0, 37).unwrap();
            for frame in transition.start..transition.end {
                for clip in [transition.from, transition.to] {
                    let source = clip.source_frame(frame as i64 - clip.start as i64);
                    assert!(
                        source.is_some_and(|source| source < 200),
                        "{speed}% at {frame}: {source:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn fades_dips_and_opacity_combine_and_a_transition_replaces_the_fade() {
        let mut cut = sequence(vec![clip(1, 0, 60, 40), clip(2, 60, 60, 60)]);
        cut.clips[0].fade_in = 10;
        cut.clips[0].fade_out = 10;
        cut.clips[1].fade_in = 10;
        cut.clips[0].look.set(LookParam::Opacity, 0, 0.5);
        let level = |cut: &ShowSequence, frame| cut.picture_level(cut.at(0, frame).unwrap(), frame);
        assert_eq!((level(&cut, 0), level(&cut, 5)), (0.0, 0.25));
        assert_eq!((level(&cut, 30), level(&cut, 59)), (0.5, 0.0));
        assert_eq!((level(&cut, 60), level(&cut, 65)), (0.0, 0.5));
        // In a dissolve both clips are whole; the renderer mixes them.
        cut.set_transition(2, TransitionKind::Dissolve, 10, &length)
            .unwrap();
        assert_eq!((level(&cut, 59), level(&cut, 60)), (0.5, 1.0));
        assert_eq!(level(&cut, 5), 0.25, "the fade at the far end stays");
        // A dip closes and opens around the cut without a jump.
        cut.set_transition(2, TransitionKind::Dip, 8, &length)
            .unwrap();
        assert_eq!(level(&cut, 55), 0.5);
        assert_eq!((level(&cut, 56), level(&cut, 59)), (0.5 * 0.8, 0.5 * 0.2));
        assert_eq!((level(&cut, 60), level(&cut, 63)), (0.2, 0.8));
        assert_eq!(level(&cut, 64), 1.0);
    }

    #[test]
    fn looks_survive_json_and_plain_clips_write_nothing_new() {
        let plain = serde_json::to_value(clip(1, 0, 60, 0)).unwrap();
        assert!(plain.get("look").is_none() && plain.get("transition").is_none());
        let mut cut = sequence(vec![ramped(), clip(2, 160, 60, 60)]);
        cut.clips[0].look.entry(LookParam::Opacity).keys[0].curve = CurveType::Smooth;
        cut.clips[0].look.set(LookParam::RgbJitter, 0, 0.3);
        cut.set_transition(2, TransitionKind::WipeLeft, 12, &length)
            .unwrap();
        let json = serde_json::to_value(&cut).unwrap();
        // These names are the file format.
        assert_eq!(json["clips"][0]["look"][0]["param"], "opacity");
        assert_eq!(json["clips"][0]["look"][0]["keys"][0]["curve"], "smooth");
        assert_eq!(json["clips"][0]["look"][1]["param"], "rgb_jitter");
        assert_eq!(json["clips"][1]["transition"]["kind"], "wipe_left");
        let text = serde_json::to_string(&cut).unwrap();
        assert_eq!(serde_json::from_str::<ShowSequence>(&text).unwrap(), cut);
        assert!(cut.validate().is_ok());
        // Damaged settings are refused rather than rendered.
        let refused = |change: &dyn Fn(&mut SequenceClip)| {
            let mut broken = cut.clone();
            change(&mut broken.clips[0]);
            broken.validate().is_err()
        };
        assert!(refused(&|clip| clip.look.params[1].value = 7.0));
        assert!(refused(&|clip| clip.look.params[1].value = f32::NAN));
        assert!(refused(&|clip| clip.look.params[0].keys.reverse()));
        assert!(refused(&|clip| {
            let copy = clip.look.params[1].clone();
            clip.look.params.push(copy);
        }));
        assert!(refused(&|clip| {
            clip.transition = Some(ClipTransition {
                kind: TransitionKind::Dissolve,
                duration: 1,
                curve: CurveType::Linear,
            });
        }));
        // Every parameter's neutral value is within its own range.
        for param in LookParam::ALL {
            let [low, high] = param.range();
            assert!((low..=high).contains(&param.neutral()), "{param:?}");
        }
    }

    #[test]
    fn easing_shapes_the_picture_and_survives_edits_and_files() {
        let mut sequence = sequence(vec![clip(1, 0, 50, 0), clip(2, 50, 50, 50)]);
        sequence
            .set_transition(2, TransitionKind::PushLeft, 9, &length)
            .unwrap();
        let plain = serde_json::to_value(&sequence.clips[1]).unwrap();
        assert_eq!(
            plain["transition"],
            serde_json::json!({"kind": "push_left", "duration": 9}),
            "an even transition is stored as before"
        );
        sequence.clips[1].transition.as_mut().unwrap().curve = CurveType::Smooth;
        // Another kind or length keeps it.
        sequence
            .set_transition(2, TransitionKind::Zoom, 19, &length)
            .unwrap();
        let restored: SequenceClip =
            serde_json::from_value(serde_json::to_value(&sequence.clips[1]).unwrap()).unwrap();
        assert_eq!(restored, sequence.clips[1]);
        let transition = sequence.transition_into(&sequence.clips[1]).unwrap();
        assert_eq!(transition.curve, CurveType::Smooth);
        let (early, middle) = (transition.start + 1, transition.start + 9);
        assert!(transition.amount(early) < transition.progress(early));
        assert_eq!(transition.amount(middle), 0.5);
    }

    #[test]
    fn pushed_pictures_travel_one_frame_apart_and_a_zoom_never_uncovers_an_edge() {
        for kind in TransitionKind::ALL {
            let (still, moved) = (kind.motion(0.0, false), kind.motion(1.0, true));
            assert_eq!(
                (still, moved),
                (([0.0; 2], 1.0), ([0.0; 2], 1.0)),
                "{kind:?}"
            );
            let (from, from_scale) = kind.motion(0.25, false);
            let (to, to_scale) = kind.motion(0.25, true);
            assert!(from_scale >= 1.0 && to_scale >= 1.0);
            let apart = (from[0] - to[0]).abs() + (from[1] - to[1]).abs();
            let pushes = kind.label().starts_with("Push");
            assert_eq!(apart, if pushes { 1.0 } else { 0.0 }, "{kind:?}");
        }
        assert_eq!(TransitionKind::PushRight.motion(0.25, false).0, [0.25, 0.0]);
        assert_eq!(TransitionKind::PushUp.motion(0.25, true).0, [0.0, 0.75]);
    }
}
