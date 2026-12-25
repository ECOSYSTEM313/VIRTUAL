//! Sample-accurate audio for a sequence: which clips sound when, where in
//! their source, and how loud. Pure arithmetic over sample counts; decoding
//! and devices live elsewhere and plug in through [`AudioSources`].
//!
//! Time rule: sequence frame `f` starts at sample
//! `round(f × denominator × sample_rate / numerator)`. Clip starts, ends and
//! source positions all use that one conversion, so abutting clips meet on
//! the same sample and a cut never drops or repeats one.

use crate::sequence::{MAX_NESTING, SequenceRate, ShowSequence, find_sequence, is_audio};

/// The mix is interleaved stereo.
pub const MIX_CHANNELS: usize = 2;

/// The sample at which a sequence frame starts.
pub fn frame_to_sample(rate: SequenceRate, frame: u64, sample_rate: u32) -> i64 {
    let numerator = u128::from(rate.numerator.max(1));
    let scaled = u128::from(frame) * u128::from(rate.denominator) * u128::from(sample_rate);
    ((scaled + numerator / 2) / numerator) as i64
}

/// The sequence frame on screen while a sample plays.
pub fn sample_to_frame(rate: SequenceRate, sample: i64, sample_rate: u32) -> u64 {
    let scaled = u128::from(sample.max(0) as u64) * u128::from(rate.numerator);
    // Half a sample of slack so a frame's own first sample maps back to it.
    let denominator = u128::from(rate.denominator.max(1)) * u128::from(sample_rate.max(1));
    ((scaled * 2 + u128::from(rate.numerator)) / (denominator * 2)) as u64
}

/// Linear gain for centibels (tenths of a decibel).
pub fn gain(centibels: i16) -> f32 {
    10.0_f32.powf(f32::from(centibels) / 200.0)
}

/// How loud something is over its length, with a linear fade at each end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Envelope {
    pub start: i64,
    pub end: i64,
    pub gain: f32,
    pub fade_in: i64,
    pub fade_out: i64,
}

impl Envelope {
    /// Gain at a timeline sample inside the range. Fades are shortened to fit
    /// when together they exceed it.
    fn level(&self, sample: i64) -> f32 {
        let length = self.end - self.start;
        let fade_in = self.fade_in.min(length);
        let fade_out = self.fade_out.min(length - fade_in);
        let mut level = self.gain;
        if sample - self.start < fade_in {
            level *= (sample - self.start) as f32 / fade_in as f32;
        }
        if self.end - sample <= fade_out {
            level *= (self.end - sample) as f32 / fade_out as f32;
        }
        level
    }
}

/// One audio clip, in samples at the mix rate.
#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    /// The clip, or for one inside a nested sequence a number of its own: the
    /// same clip can sound twice at once when its sequence is nested twice.
    pub clip: u64,
    pub asset: u64,
    /// Timeline samples the clip covers: `start..end`.
    pub start: i64,
    pub end: i64,
    /// Source sample heard at `start`.
    pub source: i64,
    /// Clip gain times track gain.
    pub gain: f32,
    pub fade_in: i64,
    pub fade_out: i64,
    /// The gain and fades of the clips this one is nested in. Their ranges
    /// may reach past the voice's own.
    pub within: Vec<Envelope>,
}

impl Voice {
    fn envelope(&self) -> Envelope {
        Envelope {
            start: self.start,
            end: self.end,
            gain: self.gain,
            fade_in: self.fade_in,
            fade_out: self.fade_out,
        }
    }

    /// Gain at a timeline sample inside the clip, fades included. Fades are
    /// linear and shortened to fit when together they exceed the clip.
    pub fn level(&self, sample: i64) -> f32 {
        self.within
            .iter()
            .fold(self.envelope().level(sample), |level, outer| {
                level * outer.level(sample)
            })
    }

    /// Keep only what lies in `from..to`. The fades stay where they were.
    fn within_range(mut self, from: i64, to: i64) -> Option<Self> {
        let (start, end) = (self.start.max(from), self.end.min(to));
        if start >= end {
            return None;
        }
        if (start, end) != (self.start, self.end) {
            let whole = self.envelope();
            self.source += start - self.start;
            (self.start, self.end) = (start, end);
            (self.gain, self.fade_in, self.fade_out) = (1.0, 0, 0);
            self.within.push(whole);
        }
        Some(self)
    }
}

/// Voices of nested clips are numbered from here, clear of clip identities.
const NESTED_VOICES: u64 = 1 << 63;
/// Most voices a sequence and everything nested in it may have.
const MAX_VOICES: usize = 8192;

/// Why an audio clip makes no sound, for the UI to say so.
pub fn silent_reason(
    sequence: &ShowSequence,
    clip: &crate::sequence::SequenceClip,
) -> Option<&'static str> {
    let track = sequence.track(clip.track)?;
    let solo = sequence.audio_tracks.iter().any(|track| track.solo);
    if !is_audio(clip.track) {
        None
    } else if !clip.enabled {
        Some("disabled")
    } else if track.muted {
        Some("track muted")
    } else if solo && !track.solo {
        Some("another track is soloed")
    } else if clip.speed != 100 {
        Some("retimed audio is silent")
    } else {
        None
    }
}

/// Every audio clip that sounds, as sample ranges. Muted tracks, tracks
/// outside a solo, disabled clips and retimed clips are left out. A clip that
/// plays another sequence becomes the voices of that sequence, found among
/// `others`.
pub fn voices(sequence: &ShowSequence, others: &[ShowSequence], sample_rate: u32) -> Vec<Voice> {
    let mut voices = nested_voices(sequence, others, sample_rate, 0);
    for (index, voice) in voices
        .iter_mut()
        .filter(|voice| voice.clip >= NESTED_VOICES)
        .enumerate()
    {
        voice.clip = NESTED_VOICES + index as u64;
    }
    voices
}

fn nested_voices(
    sequence: &ShowSequence,
    others: &[ShowSequence],
    sample_rate: u32,
    depth: usize,
) -> Vec<Voice> {
    let mut result = Vec::new();
    for (voice, nested) in own_voices(sequence, sample_rate) {
        let Some(id) = nested else {
            result.push(voice);
            continue;
        };
        let Some(child) = find_sequence(others, id).filter(|_| depth < MAX_NESTING) else {
            continue;
        };
        // The child's own time starts where its first sample would play.
        let shift = voice.start - voice.source;
        for mut inner in nested_voices(child, others, sample_rate, depth + 1) {
            inner.start += shift;
            inner.end += shift;
            for outer in &mut inner.within {
                outer.start += shift;
                outer.end += shift;
            }
            if let Some(mut inner) = inner.within_range(voice.start, voice.end) {
                inner.clip = NESTED_VOICES;
                inner.within.push(voice.envelope());
                result.push(inner);
            }
        }
        if result.len() > MAX_VOICES {
            result.truncate(MAX_VOICES);
            break;
        }
    }
    result
}

/// The sequence's own audio clips, each with the sequence it plays, if any.
fn own_voices(sequence: &ShowSequence, sample_rate: u32) -> Vec<(Voice, Option<u64>)> {
    let rate = sequence.rate();
    let at = |frame: u64| frame_to_sample(rate, frame, sample_rate);
    sequence
        .clips
        .iter()
        .filter(|clip| is_audio(clip.track) && silent_reason(sequence, clip).is_none())
        .filter_map(|clip| {
            let track = sequence.track(clip.track)?;
            let (fade_in, fade_out) = sequence.fades(clip);
            let mut voice = Voice {
                clip: clip.id,
                asset: clip.asset,
                start: at(clip.start),
                end: at(clip.end()),
                source: at(clip.source_in),
                gain: gain(clip.gain_cb) * gain(track.gain_cb),
                fade_in: at(fade_in),
                fade_out: at(fade_out),
                within: Vec::new(),
            };
            // A transition is a cross-fade: each clip plays on past the cut,
            // into source beyond its own range. A dip stays within the clip.
            if let Some(into) = sequence.transition_into(clip) {
                if into.kind.overlaps() {
                    let early = voice.start - at(into.start);
                    voice.start -= early;
                    voice.source -= early;
                }
                voice.fade_in = at(into.end) - voice.start;
            }
            if let Some(out) = sequence.transition_out_of(clip) {
                if out.kind.overlaps() {
                    voice.end = at(out.end);
                }
                voice.fade_out = voice.end - at(out.start);
            }
            Some((voice, clip.nested()))
        })
        .collect()
}

/// Where the mixer gets a voice's source audio.
pub trait AudioSources {
    /// Fill `out` (interleaved stereo at the mix rate) with the voice's
    /// source audio starting at source sample `position`. Audio that does
    /// not exist (before the start, past the end, unreadable) is silence.
    fn read(&mut self, voice: &Voice, position: i64, out: &mut [f32]);
}

/// Mixes a sequence's voices from a timeline sample position onward.
pub struct SequenceMixer {
    voices: Vec<Voice>,
    /// Next timeline sample to render.
    pub position: i64,
    scratch: Vec<f32>,
}

impl SequenceMixer {
    pub fn new(
        sequence: &ShowSequence,
        others: &[ShowSequence],
        sample_rate: u32,
        position: i64,
    ) -> Self {
        Self {
            voices: voices(sequence, others, sample_rate),
            position,
            scratch: Vec::new(),
        }
    }

    /// Last sample any voice covers.
    pub fn end(&self) -> i64 {
        self.voices.iter().map(|voice| voice.end).max().unwrap_or(0)
    }

    /// Voices that sound somewhere in the next `frames` samples.
    pub fn upcoming(&self, frames: i64) -> impl Iterator<Item = &Voice> {
        let (from, to) = (self.position, self.position + frames);
        self.voices
            .iter()
            .filter(move |voice| voice.start < to && from < voice.end)
    }

    /// Render the next block: the plain sum of every voice, not yet limited.
    /// `out` is interleaved stereo; its length sets the block size.
    pub fn render(&mut self, out: &mut [f32], sources: &mut dyn AudioSources) {
        out.fill(0.0);
        let frames = (out.len() / MIX_CHANNELS) as i64;
        let (from, to) = (self.position, self.position + frames);
        for voice in &self.voices {
            let (start, end) = (voice.start.max(from), voice.end.min(to));
            if start >= end {
                continue;
            }
            let count = (end - start) as usize;
            self.scratch.clear();
            self.scratch.resize(count * MIX_CHANNELS, 0.0);
            sources.read(
                voice,
                voice.source + (start - voice.start),
                &mut self.scratch,
            );
            let offset = (start - from) as usize * MIX_CHANNELS;
            for index in 0..count {
                let level = voice.level(start + index as i64);
                for channel in 0..MIX_CHANNELS {
                    out[offset + index * MIX_CHANNELS + channel] +=
                        self.scratch[index * MIX_CHANNELS + channel] * level;
                }
            }
        }
        self.position = to;
    }
}

/// Peak level per channel before limiting, and whether anything clipped.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Peaks {
    pub left: f32,
    pub right: f32,
    pub clipped: bool,
}

/// Hard-limit a rendered block to full scale and report its peaks. Sums
/// above full scale are clipped, not compressed.
pub fn limit(out: &mut [f32]) -> Peaks {
    let mut peaks = Peaks::default();
    for frame in out.chunks_exact_mut(MIX_CHANNELS) {
        peaks.left = peaks.left.max(frame[0].abs());
        peaks.right = peaks.right.max(frame[1].abs());
        for sample in frame {
            if !sample.is_finite() {
                *sample = 0.0;
            }
            *sample = sample.clamp(-1.0, 1.0);
        }
    }
    peaks.clipped = peaks.left > 1.0 || peaks.right > 1.0;
    peaks
}

/// A 44-byte header for 16-bit PCM WAV data of a known length.
pub fn wav_header(sample_rate: u32, channels: u16, frames: u32) -> [u8; 44] {
    let block = u32::from(channels) * 2;
    let data = frames.saturating_mul(block);
    let mut header = [0; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&data.saturating_add(36).to_le_bytes());
    header[8..16].copy_from_slice(b"WAVEfmt ");
    header[16..20].copy_from_slice(&16_u32.to_le_bytes());
    header[20..22].copy_from_slice(&1_u16.to_le_bytes());
    header[22..24].copy_from_slice(&channels.to_le_bytes());
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&sample_rate.saturating_mul(block).to_le_bytes());
    header[32..34].copy_from_slice(&(block as u16).to_le_bytes());
    header[34..36].copy_from_slice(&16_u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data.to_le_bytes());
    header
}

/// A limited float sample as 16-bit PCM.
pub fn pcm16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sequence::{AUDIO_TRACK_BASE, SequenceClip};

    /// Source audio whose left channel is the source sample index and whose
    /// right channel is the asset, so every output sample says where it came from.
    struct Ramp {
        reads: Vec<(u64, i64, usize)>,
    }

    impl AudioSources for Ramp {
        fn read(&mut self, voice: &Voice, position: i64, out: &mut [f32]) {
            self.reads.push((voice.clip, position, out.len() / 2));
            for (index, frame) in out.chunks_exact_mut(2).enumerate() {
                frame[0] = (position + index as i64) as f32;
                frame[1] = voice.asset as f32;
            }
        }
    }

    fn clip(
        id: u64,
        track: u8,
        asset: u64,
        start: u64,
        duration: u64,
        source_in: u64,
    ) -> SequenceClip {
        SequenceClip {
            id,
            track,
            asset,
            legacy_slot: None,
            kind: Default::default(),
            name: "take".into(),
            start,
            duration,
            source_in,
            link: 0,
            legacy_linked_audio: false,
            enabled: true,
            speed: 100,
            gain_cb: 0,
            fade_in: 0,
            fade_out: 0,
            look: Default::default(),
            transition: None,
        }
    }

    const A1: u8 = AUDIO_TRACK_BASE;

    fn render(sequence: &ShowSequence, from: i64, frames: usize) -> (Vec<f32>, Ramp) {
        let mut mixer = SequenceMixer::new(sequence, &[], 48_000, from);
        let mut ramp = Ramp { reads: Vec::new() };
        let mut out = vec![0.0; frames * 2];
        mixer.render(&mut out, &mut ramp);
        assert_eq!(mixer.position, from + frames as i64);
        (out, ramp)
    }

    #[test]
    fn frames_and_samples_convert_exactly_at_whole_and_fractional_rates() {
        let whole = ShowSequence::default().rate();
        assert_eq!(frame_to_sample(whole, 30, 48_000), 48_000);
        assert_eq!(frame_to_sample(whole, 1, 48_000), 1600);
        let ntsc = ShowSequence {
            fps_denominator: 1001,
            ..Default::default()
        }
        .rate();
        // 29.97: 1601.6 samples a frame, so frames alternate 1601 and 1602…
        assert_eq!(frame_to_sample(ntsc, 1, 48_000), 1602);
        assert_eq!(frame_to_sample(ntsc, 2, 48_000), 3203);
        // …and five frames are exactly 8008 samples, with no drift ever:
        // six hours later the error is still under one sample.
        assert_eq!(frame_to_sample(ntsc, 5, 48_000), 8008);
        assert_eq!(frame_to_sample(ntsc, 647_350, 48_000), 647_350 / 5 * 8008);
        // A frame's first sample maps back to that frame, at every rate.
        for rate in [whole, ntsc] {
            for frame in [0, 1, 2, 3, 29, 30, 1799, 647_350, 647_351] {
                let sample = frame_to_sample(rate, frame, 48_000);
                assert_eq!(sample_to_frame(rate, sample, 48_000), frame);
                assert_eq!(sample_to_frame(rate, sample + 800, 48_000), frame);
            }
        }
        // 44.1 kHz at 30 fps is 1470 samples a frame.
        assert_eq!(frame_to_sample(whole, 30, 44_100), 44_100);
    }

    #[test]
    fn cuts_land_on_the_exact_source_sample_with_no_gap_or_overlap() {
        // Two takes cut together at frame 30, then a gap, then a third.
        let sequence = ShowSequence {
            clips: vec![
                clip(1, A1, 7, 0, 30, 15),
                clip(2, A1, 9, 30, 30, 90),
                clip(3, A1, 7, 90, 15, 0),
            ],
            ..Default::default()
        };
        // Render across the first cut: one second in is sample 48,000.
        let (out, ramp) = render(&sequence, 47_990, 20);
        // The last ten samples of clip 1: source 15 frames in, plus 47,990.
        for index in 0..10 {
            assert_eq!(out[index * 2], (24_000 + 47_990 + index as i64) as f32);
            assert_eq!(out[index * 2 + 1], 7.0);
        }
        // The very next sample is clip 2's first: source frame 90 exactly.
        for index in 10..20 {
            assert_eq!(out[index * 2], (144_000 + index as i64 - 10) as f32);
            assert_eq!(out[index * 2 + 1], 9.0);
        }
        assert_eq!(ramp.reads, vec![(1, 71_990, 10), (2, 144_000, 10)]);
        // The gap is silence, and the third clip starts on its sample.
        let (out, ramp) = render(&sequence, 143_998, 4);
        assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0, 0.0, 7.0, 1.0, 7.0]);
        assert_eq!(ramp.reads, vec![(3, 0, 2)]);
        // A seek into the middle of a clip reads from the matching source sample.
        let (out, _) = render(&sequence, 60_000, 1);
        assert_eq!(out[0], (144_000 + 12_000) as f32);
    }

    #[test]
    fn sustained_playback_in_small_blocks_matches_one_long_render() {
        let sequence = ShowSequence {
            fps_denominator: 1001,
            clips: (0..40)
                .map(|index| clip(index + 1, A1, index % 3 + 1, index * 7, 7, index * 11))
                .collect(),
            ..Default::default()
        };
        let total = frame_to_sample(sequence.rate(), 280, 48_000) as usize;
        let (whole, _) = render(&sequence, 0, total);
        // Odd block sizes, as a device would ask for them.
        let mut mixer = SequenceMixer::new(&sequence, &[], 48_000, 0);
        let mut ramp = Ramp { reads: Vec::new() };
        let mut pieces = Vec::new();
        for size in [1, 479, 512, 1024, 333].into_iter().cycle() {
            let size = size.min(total - pieces.len() / 2);
            if size == 0 {
                break;
            }
            let mut block = vec![0.0; size * 2];
            mixer.render(&mut block, &mut ramp);
            pieces.extend(block);
        }
        // Identical to the sample: block boundaries never shift a cut.
        assert_eq!(pieces, whole);
        assert_eq!(mixer.end(), total as i64);
        // Every cut is on its exact sample: each clip's first output sample
        // is its own source In.
        let rate = sequence.rate();
        for index in 0..40_u64 {
            let at = frame_to_sample(rate, index * 7, 48_000) as usize;
            assert_eq!(
                whole[at * 2],
                frame_to_sample(rate, index * 11, 48_000) as f32
            );
            assert_eq!(whole[at * 2 + 1], (index % 3 + 1) as f32);
        }
    }

    #[test]
    fn gain_fades_mute_solo_and_overlapping_tracks_shape_the_mix() {
        let mut sequence = ShowSequence {
            clips: vec![clip(1, A1, 2, 0, 30, 0), clip(2, A1 + 1, 3, 0, 30, 0)],
            ..Default::default()
        };
        // Two tracks sum.
        assert_eq!(render(&sequence, 100, 1).0[1], 5.0);
        // −6.02 dB halves; track and clip gain multiply.
        sequence.clips[0].gain_cb = -60;
        sequence.audio_tracks[0].gain_cb = -60;
        let level = render(&sequence, 100, 1).0[1] - 3.0;
        assert!((level - 2.0 * 0.25).abs() < 0.01, "{level}");
        assert!((gain(-200) - 0.1).abs() < 1e-6 && gain(0) == 1.0);
        // Mute drops a track; solo drops every other one.
        sequence.audio_tracks[1].muted = true;
        assert!(render(&sequence, 100, 1).0[1] < 1.0);
        sequence.audio_tracks[1].muted = false;
        sequence.audio_tracks[1].solo = true;
        assert_eq!(render(&sequence, 100, 1).0[1], 3.0);
        assert_eq!(
            silent_reason(&sequence, &sequence.clips[0]),
            Some("another track is soloed")
        );
        // Disabled and retimed clips are silent, and say why.
        sequence.clips[1].speed = 50;
        assert_eq!(render(&sequence, 100, 1).0[1], 0.0);
        assert_eq!(
            silent_reason(&sequence, &sequence.clips[1]),
            Some("retimed audio is silent")
        );
        // Fades: silent at the first sample, half way at the middle of the
        // fade, full after it, and falling to zero just past the last sample.
        let mut sequence = ShowSequence {
            clips: vec![clip(1, A1, 4, 0, 30, 0)],
            ..Default::default()
        };
        sequence.clips[0].fade_in = 15;
        sequence.clips[0].fade_out = 15;
        let voice = &voices(&sequence, &[], 48_000)[0];
        assert_eq!((voice.fade_in, voice.fade_out), (24_000, 24_000));
        assert_eq!(voice.level(0), 0.0);
        assert_eq!(voice.level(12_000), 0.5);
        assert_eq!(voice.level(24_000), 1.0);
        assert_eq!(voice.level(36_000), 0.5);
        assert!(voice.level(47_999) > 0.0 && voice.level(47_999) < 0.001);
        // Fades longer than the clip are shortened, not inverted.
        sequence.clips[0].fade_in = 100;
        let voice = &voices(&sequence, &[], 48_000)[0];
        assert_eq!(voice.level(24_000), 0.5);
        assert!(voice.level(47_999) > 0.99);
    }

    #[test]
    fn transitions_cross_fade_through_spare_source_without_a_level_change() {
        use crate::sequence_look::TransitionKind;
        let mut sequence = ShowSequence {
            clips: vec![clip(1, A1, 4, 0, 30, 15), clip(2, A1, 4, 30, 30, 90)],
            ..Default::default()
        };
        let known = |_: &SequenceClip| Some(1000);
        // Ten frames, 25..35: 8,000 samples on each side of the cut.
        sequence
            .set_transition(2, TransitionKind::Dissolve, 10, &known)
            .unwrap();
        let heard = voices(&sequence, &[], 48_000);
        assert_eq!((heard[0].start, heard[0].end), (0, 56_000));
        assert_eq!((heard[1].start, heard[1].end), (40_000, 96_000));
        // Both keep reading their source where they would have been.
        assert_eq!((heard[0].source, heard[1].source), (24_000, 136_000));
        // The two gains always add up to one, so the sound does not dip.
        for sample in [40_000, 44_321, 48_000, 55_999] {
            let sum = heard[0].level(sample) + heard[1].level(sample);
            assert!((sum - 1.0).abs() < 1e-5, "{sum} at {sample}");
        }
        let (out, _) = render(&sequence, 39_990, 16_020);
        assert!(out.chunks(2).all(|frame| (frame[1] - 4.0).abs() < 1e-4));
        // A dip falls to silence at the cut and stays inside both clips.
        sequence
            .set_transition(2, TransitionKind::Dip, 10, &known)
            .unwrap();
        let heard = voices(&sequence, &[], 48_000);
        assert_eq!((heard[0].end, heard[1].start), (48_000, 48_000));
        assert_eq!((heard[0].level(44_000), heard[1].level(52_000)), (0.5, 0.5));
        assert_eq!(heard[1].level(48_000), 0.0);
        assert_eq!(heard[0].level(40_000), 1.0);
    }

    #[test]
    fn limiter_clips_at_full_scale_and_wav_header_describes_the_data() {
        let mut block = vec![0.5, -1.5, f32::NAN, 0.25];
        let peaks = limit(&mut block);
        assert_eq!(block, vec![0.5, -1.0, 0.0, 0.25]);
        assert!(peaks.clipped && peaks.right == 1.5 && peaks.left == 0.5);
        assert!(!limit(&mut [0.9, 1.0]).clipped);
        assert_eq!((pcm16(1.0), pcm16(-2.0), pcm16(0.0)), (32_767, -32_767, 0));
        let header = wav_header(48_000, 2, 48_000);
        assert_eq!(&header[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(header[40..44].try_into().unwrap()),
            192_000
        );
        assert_eq!(
            u32::from_le_bytes(header[4..8].try_into().unwrap()),
            192_036
        );
        assert_eq!(
            u32::from_le_bytes(header[28..32].try_into().unwrap()),
            192_000
        );
    }

    #[test]
    fn a_nested_sequence_sounds_like_the_same_clips_laid_out_in_place() {
        // The child runs at 24 fps, the parent at 30: time, not frames, agrees.
        let mut quiet = clip(1, A1, 7, 24, 48, 12);
        quiet.gain_cb = -60;
        quiet.fade_in = 24;
        let child = ShowSequence {
            id: 5,
            fps: 24,
            clips: vec![quiet],
            ..Default::default()
        };
        // From half a second into the child, two seconds long.
        let mut nest = clip(9, A1, 0, 30, 60, 15);
        nest.kind = crate::sequence::ClipKind::Sequence(5);
        nest.gain_cb = -60;
        nest.fade_out = 30;
        let parent = ShowSequence {
            clips: vec![nest],
            ..Default::default()
        };
        let others = [child];
        let heard = voices(&parent, &others, 48_000);
        assert_eq!(heard.len(), 1);
        let voice = &heard[0];
        // Child second 1 is parent second 1 + (1 - 0.5).
        assert_eq!((voice.start, voice.end), (72_000, 144_000));
        assert_eq!((voice.asset, voice.source), (7, 24_000));
        let half = gain(-60);
        // Half way through the child's one-second fade in.
        assert!((voice.level(96_000) - half * half * 0.5).abs() < 1e-4);
        // Half way through the parent clip's one-second fade out.
        assert!((voice.level(120_000) - half * half * 0.5).abs() < 1e-4);
        // The parent clip cuts what lies outside it, without moving a fade.
        let mut late = parent.clone();
        late.clips[0].source_in = 45;
        let heard = voices(&late, &others, 48_000);
        assert_eq!((heard[0].start, heard[0].source), (48_000, 48_000));
        assert!((heard[0].level(48_000) - half * half * 0.5).abs() < 1e-4);
        // Nested twice at once, each has a reader of its own.
        let mut twice = parent.clone();
        let mut second = twice.clips[0].clone();
        (second.id, second.track) = (10, A1 + 1);
        twice.clips.push(second);
        let heard = voices(&twice, &others, 48_000);
        assert_eq!(heard.len(), 2);
        assert_ne!(heard[0].clip, heard[1].clip);
        // A sequence that is gone is silent.
        assert!(voices(&parent, &[], 48_000).is_empty());
    }
}
