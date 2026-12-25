//! The second picture a deck needs while the armed timeline crosses a cut.
//!
//! A live deck has one decoder, and it starts a new clip exactly at the cut.
//! Two spare readers per deck cover what it cannot: the other clip of a
//! transition, and the incoming clip until the deck's decoder delivers. They
//! open ahead of the playhead, off the render thread, and only answer the
//! newest request. When a spare picture is not there in time the deck shows
//! the one clip it has, so a slow disk costs a transition, never the show.

use std::collections::VecDeque;
use std::path::PathBuf;

use virtual_core::MediaTime;
use virtual_core::sequence::{SequenceClip, ShowSequence};
use virtual_media::RgbaFrame;

use crate::audition::{AuditionRequest, AuditionWorker};
use crate::pool::MediaPool;

/// Spare pictures per deck; the compositor holds as many.
const SPARES: usize = virtual_render::PICTURES - 1;
/// Decks that may cross at once. Each one doubles the composites per frame,
/// so a program larger than 1440p affords only one.
fn crossing_limit(extent: [u32; 2]) -> usize {
    if u64::from(extent[0]) * u64::from(extent[1]) > 2560 * 1440 {
        1
    } else {
        2
    }
}

/// Decoded frames a spare may hold before they are due.
const QUEUE: usize = 3;
/// How far ahead of the playhead a spare opens its file, in seconds.
const LOOK_AHEAD: f64 = 1.5;
/// A picture this far from the playhead is not shown any more, in seconds.
const STALE: f64 = 0.5;

/// How the playhead is moving.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Motion {
    pub frame: u64,
    /// Signed frames per frame; zero while paused.
    pub rate: f64,
    pub fps: f64,
}

impl Motion {
    /// The frame to have ready by the next redraw.
    fn next(self) -> u64 {
        self.frame + self.rate.max(0.0).ceil() as u64
    }

    fn look_ahead(self) -> u64 {
        if self.rate < 0.0 {
            return 0;
        }
        (LOOK_AHEAD * self.fps * self.rate.max(1.0)) as u64
    }

    fn stale(self) -> u64 {
        (STALE * self.fps * self.rate.abs().max(1.0)) as u64
    }
}

/// The spare pictures a deck needs now, most urgent first: clip and frame.
/// `covered` says the deck's own decoder has not reached the shown clip and a
/// spare has been standing in for it.
fn wants(sequence: &ShowSequence, deck: u8, motion: Motion, covered: bool) -> Vec<(u64, u64)> {
    let Motion { frame, .. } = motion;
    let mut wants: Vec<(u64, u64)> = Vec::with_capacity(SPARES);
    let mut want = |clip: &SequenceClip, at: u64| {
        if wants.len() < SPARES && wants.iter().all(|(id, _)| *id != clip.id) {
            wants.push((clip.id, at));
        }
    };
    let shown = sequence.playable_on_deck(deck, frame);
    if let Some(clip) = shown {
        let transition = sequence
            .transition_at(clip.track, frame)
            .filter(|transition| transition.kind.overlaps());
        if let Some(transition) = transition {
            let next = motion.next().min(transition.end - 1);
            let before = frame < transition.cut;
            want(
                if before {
                    transition.to
                } else {
                    transition.from
                },
                next,
            );
            if covered {
                want(clip, next);
            } else if before && motion.look_ahead() > 0 {
                // The deck leaves this clip at the cut: take over from there.
                want(clip, next.max(transition.cut));
            }
        } else if covered {
            want(clip, motion.next().min(clip.end() - 1));
        }
    }
    let horizon = frame + motion.look_ahead();
    let routed = |clip: &&SequenceClip| {
        sequence.track(clip.track).and_then(|track| track.deck) == Some(deck)
            && !virtual_core::sequence::is_audio(clip.track)
    };
    // The next clip to come on screen, and the frame it first shows at.
    let upcoming = sequence
        .clips
        .iter()
        .filter(routed)
        .flat_map(|clip| [clip.start, clip.end()])
        .filter(|cut| *cut > frame)
        .filter_map(|cut| {
            let clip = sequence.playable_on_deck(deck, cut)?;
            let entry = sequence
                .transition_into(clip)
                .filter(|transition| transition.kind.overlaps() && transition.cut == cut)
                .map_or(cut, |transition| transition.start);
            if entry <= frame || entry > horizon || shown.is_some_and(|now| now.id == clip.id) {
                return None;
            }
            // A deck plays straight through a cut between adjacent frames.
            let through = entry == cut
                && shown.is_some_and(|now| {
                    now.asset == clip.asset
                        && now.speed == clip.speed
                        && clip.speed > 0
                        && now.end() == cut
                        && now.source_end() == clip.source_in
                });
            (!through).then_some((entry, clip))
        })
        .min_by_key(|(entry, _)| *entry);
    if let Some((entry, clip)) = upcoming {
        want(clip, entry);
    }
    wants
}

/// What a spare is reading.
struct Reading {
    clip: u64,
    path: PathBuf,
    still: bool,
}

/// One reader and the picture it last put on the compositor.
#[derive(Default)]
struct Spare {
    worker: Option<AuditionWorker>,
    reading: Option<Reading>,
    /// Answers to earlier readings carry an older epoch.
    epoch: u64,
    requested: Option<u64>,
    queue: VecDeque<(u64, RgbaFrame)>,
    shown: Option<u64>,
    failed: bool,
}

/// Sequence frames fit below the epoch in a request token.
const EPOCH_SHIFT: u32 = 40;

impl Spare {
    fn restart(&mut self) {
        self.epoch += 1;
        self.queue.clear();
        self.requested = None;
    }

    /// Stop reading and close the file; the thread stays for the next cut.
    fn release(&mut self) {
        if self.reading.take().is_some() {
            self.restart();
            self.shown = None;
            self.failed = false;
            if let Some(worker) = &self.worker {
                worker.rest();
            }
        }
    }

    fn read(&mut self, reading: Reading, at: u64, time: MediaTime, seek_to: MediaTime, back: bool) {
        if self
            .reading
            .as_ref()
            .is_none_or(|now| now.clip != reading.clip || now.path != reading.path)
        {
            self.release();
            self.reading = Some(reading);
            self.epoch += 1;
        } else if !back && self.requested.is_some_and(|last| at < last) {
            // The playhead jumped back: what is queued is for later.
            self.restart();
        }
        let reading = self.reading.as_ref().expect("set above");
        if self.failed || self.requested == Some(at) || (reading.still && self.requested.is_some())
        {
            return;
        }
        self.requested = Some(at);
        self.worker
            .get_or_insert_with(AuditionWorker::full_size)
            .submit(AuditionRequest {
                path: reading.path.clone(),
                time,
                seek_to,
                token: self.epoch << EPOCH_SHIFT | at,
            });
    }

    /// Take finished frames and return the one now due, if it is new.
    fn due(&mut self, motion: Motion) -> Result<Option<RgbaFrame>, String> {
        while self.queue.len() < QUEUE {
            let Some(Ok(answer)) = self.worker.as_ref().map(AuditionWorker::try_recv) else {
                break;
            };
            if answer.token >> EPOCH_SHIFT != self.epoch {
                continue;
            }
            match answer.result {
                Ok(frame) => self
                    .queue
                    .push_back((answer.token & ((1 << EPOCH_SHIFT) - 1), frame)),
                Err(error) => {
                    self.failed = true;
                    return Err(error);
                }
            }
        }
        let mut due = None;
        while self
            .queue
            .front()
            .is_some_and(|(at, _)| motion.rate < 0.0 || *at <= motion.frame)
        {
            due = self.queue.pop_front();
        }
        Ok(due.map(|(at, frame)| {
            self.shown = Some(at);
            frame
        }))
    }

    /// Whether the compositor holds this clip near the playhead.
    fn shows(&self, clip: u64, motion: Motion) -> bool {
        self.reading.as_ref().is_some_and(|reading| {
            reading.clip == clip
                && self
                    .shown
                    .is_some_and(|at| reading.still || at.abs_diff(motion.frame) <= motion.stale())
        })
    }
}

/// Which of a deck's pictures to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DeckPictures {
    /// For the clip the deck is playing.
    pub shown: usize,
    /// The outgoing and incoming clip, while both are there to be mixed.
    pub crossing: Option<[usize; 2]>,
}

#[derive(Default)]
pub(crate) struct LiveShots {
    decks: [[Spare; SPARES]; 4],
}

impl LiveShots {
    /// Stop every spare. Returns whether any was in use.
    pub fn release(&mut self) -> bool {
        let mut used = false;
        for spare in self.decks.iter_mut().flatten() {
            used |= spare.reading.is_some();
            spare.release();
        }
        used
    }

    /// Bring the spares up to the playhead. `ready` says which decks' own
    /// decoders have delivered the clip they are on. `upload` receives every
    /// new picture with its deck and compositor slot. Returns why a file
    /// could not be read, once.
    pub fn update(
        &mut self,
        sequence: &ShowSequence,
        pool: &MediaPool,
        motion: Motion,
        ready: [bool; 4],
        mut upload: impl FnMut(usize, usize, RgbaFrame),
    ) -> Option<String> {
        let mut problem = None;
        for (deck, spares) in self.decks.iter_mut().enumerate() {
            let shown = sequence.playable_on_deck(deck as u8, motion.frame);
            let covered = !ready[deck]
                && shown
                    .is_some_and(|clip| spares.iter().any(|spare| spare.shows(clip.id, motion)));
            let wants = wants(sequence, deck as u8, motion, covered);
            let holds =
                |spare: &Spare, id: u64| spare.reading.as_ref().is_some_and(|now| now.clip == id);
            for spare in spares.iter_mut() {
                if !wants.iter().any(|(id, _)| holds(spare, *id)) {
                    spare.release();
                }
            }
            for (id, at) in wants {
                let Some((reading, time, seek_to)) = source(sequence, pool, id, at) else {
                    continue;
                };
                let Some(spare) = spares
                    .iter()
                    .position(|spare| holds(spare, id))
                    .or_else(|| spares.iter().position(|spare| spare.reading.is_none()))
                else {
                    continue;
                };
                spares[spare].read(reading, at, time, seek_to, motion.rate < 0.0);
            }
            for (index, spare) in spares.iter_mut().enumerate() {
                match spare.due(motion) {
                    Ok(Some(frame)) => upload(deck, index + 1, frame),
                    Ok(None) => {}
                    Err(error) => {
                        let name = spare
                            .reading
                            .as_ref()
                            .and_then(|reading| sequence.clip(reading.clip))
                            .map_or("clip", |clip| clip.name.as_str());
                        problem = Some(format!(
                            "\"{name}\" could not be read ahead, so its transition plays as a cut: {error}"
                        ));
                    }
                }
            }
        }
        problem
    }

    /// The pictures to draw at the playhead. `active` is the clip on each
    /// deck. At most `limit` decks cross at once; the higher tracks have
    /// precedence and the others cut.
    pub fn pictures(
        &self,
        sequence: &ShowSequence,
        motion: Motion,
        active: [Option<u64>; 4],
        ready: [bool; 4],
        limit: usize,
    ) -> [DeckPictures; 4] {
        let spare = |deck: usize, clip: u64| {
            self.decks[deck]
                .iter()
                .position(|spare| spare.shows(clip, motion))
                .map(|index| index + 1)
        };
        let mut result = [DeckPictures::default(); 4];
        let mut crossing = Vec::new();
        for deck in 0..4 {
            let Some(clip) = active[deck].and_then(|id| sequence.clip(id)) else {
                continue;
            };
            let shown = if ready[deck] {
                0
            } else {
                spare(deck, clip.id).unwrap_or(0)
            };
            result[deck].shown = shown;
            let Some(transition) = sequence
                .transition_at(clip.track, motion.frame)
                .filter(|transition| transition.kind.overlaps())
            else {
                continue;
            };
            let pictures = if transition.from.id == clip.id {
                spare(deck, transition.to.id).map(|to| [shown, to])
            } else {
                spare(deck, transition.from.id).map(|from| [from, shown])
            };
            if let Some(pictures) = pictures {
                crossing.push((clip.track, deck, pictures));
            }
        }
        crossing.sort_by_key(|(track, ..)| std::cmp::Reverse(*track));
        for (_, deck, pictures) in crossing.into_iter().take(limit) {
            result[deck].crossing = Some(pictures);
        }
        result
    }
}

/// Where a clip's picture at a sequence frame is, if its media can be read.
fn source(
    sequence: &ShowSequence,
    pool: &MediaPool,
    id: u64,
    frame: u64,
) -> Option<(Reading, MediaTime, MediaTime)> {
    let clip = sequence.clip(id)?;
    let asset = pool.get(clip.asset)?;
    let movie = asset.movie.as_ref()?;
    if virtual_media::is_audio_only(movie) {
        return None;
    }
    let still = asset.still();
    let at = if still {
        0
    } else {
        clip.source_frame(frame as i64 - clip.start as i64)?
    };
    let time = sequence.rate().time(at).ok()?;
    let reading = Reading {
        clip: id,
        path: movie.path.clone(),
        still,
    };
    let seek_to = movie.keyframes.nearest_preceding(time).unwrap_or(time);
    Some((reading, time, seek_to))
}

impl crate::State {
    pub(crate) fn sequence_motion(&self) -> Motion {
        let editor = &self.ui.session_editor;
        Motion {
            frame: editor.frame,
            rate: if editor.playing { editor.shuttle } else { 0.0 },
            fps: self.ui.sequence.rate().fps(),
        }
    }

    /// Whether each deck's decoder has delivered since it last launched or
    /// moved.
    fn decks_ready(&self) -> [bool; 4] {
        std::array::from_fn(|deck| {
            self.presented_generations[deck] == Some(self.playback_generations[deck])
        })
    }

    /// Keep the armed timeline's spare pictures ahead of the playhead.
    pub(crate) fn update_live_shots(&mut self) {
        if !self.ui.session_editor.armed {
            if self.live_shots.release() {
                for deck in 0..4 {
                    for picture in 1..=SPARES {
                        self.compositor.clear_picture(deck, picture);
                    }
                }
            }
            return;
        }
        if self.ui.sequence.clips.iter().any(|clip| {
            clip.transition
                .is_some_and(|transition| transition.kind.overlaps())
        }) {
            self.compositor.prepare_crossings(&self.gpu.device);
        }
        let (motion, ready) = (self.sequence_motion(), self.decks_ready());
        let (compositor, gpu) = (&mut self.compositor, &self.gpu);
        let problem = self.live_shots.update(
            &self.ui.sequence,
            &self.ui.media_pool,
            motion,
            ready,
            |deck, picture, frame| {
                if let Err(error) = compositor.upload_picture(
                    &gpu.device,
                    &gpu.queue,
                    deck,
                    picture,
                    &virtual_media::VideoFramePayload::Rgba8(frame),
                ) {
                    log::error!("deck {deck} transition picture upload failed: {error}");
                }
            },
        );
        if let Some(problem) = problem {
            self.ui.session_editor.status = problem;
        }
    }

    pub(crate) fn live_pictures(&self) -> [DeckPictures; 4] {
        let editor = &self.ui.session_editor;
        if !editor.armed {
            return Default::default();
        }
        self.live_shots.pictures(
            &self.ui.sequence,
            self.sequence_motion(),
            editor.active,
            self.decks_ready(),
            crossing_limit(self.ui.composition_extent),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use virtual_core::sequence_look::TransitionKind;
    use virtual_media::{MoviePreset, MovieWriter};

    fn clip(id: u64, track: u8, asset: u64, start: u64, duration: u64, from: u64) -> SequenceClip {
        serde_json::from_value(serde_json::json!({
            "id": id, "track": track, "asset": asset, "name": format!("clip {id}"),
            "start": start, "duration": duration, "source_in": from
        }))
        .unwrap()
    }

    /// Clip 1 dissolves into clip 2 over frames 95..105, then a plain cut to
    /// clip 3 at 200, all on deck A.
    fn sequence() -> ShowSequence {
        let mut sequence = ShowSequence {
            clips: vec![
                clip(1, 0, 1, 0, 100, 0),
                clip(2, 0, 2, 100, 100, 20),
                clip(3, 0, 1, 200, 50, 0),
            ],
            ..Default::default()
        };
        sequence
            .set_transition(2, TransitionKind::Dissolve, 10, &|_| None)
            .unwrap();
        sequence
    }

    fn at(frame: u64, rate: f64) -> Motion {
        Motion {
            frame,
            rate,
            fps: 30.0,
        }
    }

    #[test]
    fn spares_open_ahead_and_hold_only_what_the_deck_cannot_show() {
        let sequence = sequence();
        let wants = |frame, rate, covered| wants(&sequence, 0, at(frame, rate), covered);
        // Far from any cut nothing is open.
        assert_eq!(wants(10, 1.0, false), []);
        // The incoming clip waits on the transition's first frame, cued or rolling.
        assert_eq!(wants(60, 1.0, false), [(2, 95)]);
        assert_eq!(wants(94, 0.0, false), [(2, 95)]);
        // Before the cut it runs, one frame ahead, and the outgoing clip is
        // made ready to run on past the point where the deck leaves it.
        assert_eq!(wants(96, 1.0, false), [(2, 97), (1, 100)]);
        // After the cut the outgoing clip runs, and the incoming one only
        // while the deck's own decoder is still starting.
        assert_eq!(wants(101, 1.0, true), [(1, 102), (2, 102)]);
        assert_eq!(wants(101, 1.0, false), [(1, 102)]);
        // Never past the end of the transition.
        assert_eq!(wants(104, 1.0, false), [(1, 104)]);
        assert_eq!(wants(105, 1.0, false), []);
        // Paused inside it, both clips are at the playhead.
        assert_eq!(wants(97, 0.0, false), [(2, 97), (1, 100)]);
        // A plain cut to another file is covered the same way.
        assert_eq!(wants(180, 1.0, false), [(3, 200)]);
        assert_eq!(wants(201, 1.0, true), [(3, 202)]);
        assert_eq!(wants(201, 1.0, false), []);
        // Reverse looks at what is on screen, not at what is ahead.
        assert_eq!(wants(180, -1.0, false), []);
        assert_eq!(wants(102, -2.0, false), [(1, 102)]);
        // Fast shuttle looks further.
        assert_eq!(wants(120, 4.0, false), [(3, 200)]);
        // Other decks are left alone.
        assert_eq!(super::wants(&sequence, 1, at(96, 1.0), false), []);
    }

    #[test]
    fn a_razor_cut_and_a_hidden_clip_open_nothing() {
        let mut sequence = ShowSequence {
            clips: vec![clip(1, 0, 1, 0, 50, 0), clip(2, 0, 1, 50, 50, 50)],
            ..Default::default()
        };
        assert_eq!(wants(&sequence, 0, at(40, 1.0), false), []);
        // Slipped, the same file jumps at the cut and needs the spare.
        sequence.clips[1].source_in = 70;
        assert_eq!(wants(&sequence, 0, at(40, 1.0), false), [(2, 50)]);
        // Under a clip on a higher track of the same deck, the cut is unseen;
        // the clip that comes back when the upper one ends is what is next.
        sequence.tracks[1].deck = Some(0);
        sequence.clips.push(clip(3, 1, 2, 30, 40, 0));
        assert_eq!(wants(&sequence, 0, at(40, 1.0), false), [(2, 70)]);
    }

    /// A 30 fps movie whose frames say which they are.
    fn movie(dir: &std::path::Path, name: &str, tag: u8, frames: u64) -> PathBuf {
        let path = dir.join(name);
        let rate = ShowSequence::default().rate();
        let mut writer =
            MovieWriter::create(&path, MoviePreset::Lossless, [32, 24], rate, None).unwrap();
        for index in 0..frames {
            writer
                .write_video(&[(index * 2) as u8, 0, tag, 255].repeat(32 * 24))
                .unwrap();
        }
        writer.finish().unwrap();
        path
    }

    #[test]
    fn playing_across_a_transition_has_both_pictures_on_every_frame() {
        let dir = std::env::temp_dir().join(format!("virtual-live-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut pool = MediaPool::default();
        for (name, tag) in [("a.mkv", 64), ("b.mkv", 192)] {
            pool.add(movie(&dir, name, tag, 125)).unwrap();
        }
        for (id, path, token) in pool.take_unrequested() {
            let probed = virtual_media::probe_movie(&path).unwrap();
            assert!(pool.complete(id, &path, token, Ok(probed)));
        }
        let sequence = sequence();
        let mut shots = LiveShots::default();
        let mut held = [[None::<[u8; 2]>; 3]; 4];
        // The playhead moves on a 30 fps clock, redrawn twice per frame; the
        // deck needs five frames to start clip 2.
        let mut mixed = 0;
        for tick in 140..216 {
            let frame = tick / 2;
            let motion = at(frame, 1.0);
            let active = [Some(if frame < 100 { 1 } else { 2 }), None, None, None];
            let ready = [!(100..105).contains(&frame), false, false, false];
            let problem = shots.update(&sequence, &pool, motion, ready, |deck, picture, image| {
                held[deck][picture] = Some([image.data[0] / 2, image.data[2]]);
            });
            assert_eq!(problem, None);
            let pictures = shots.pictures(&sequence, motion, active, ready, 2);
            assert_eq!(pictures[1..], [DeckPictures::default(); 3]);
            let shows = |picture: usize, tag: u8, source: u64| {
                let [index, blue] = held[0][picture].expect("a picture was uploaded");
                assert!(
                    blue.abs_diff(tag) < 24,
                    "frame {frame}: {blue} is not {tag}"
                );
                assert!(
                    u64::from(index).abs_diff(source) <= 2,
                    "frame {frame} shows source {index}, not {source}"
                );
            };
            if (95..105).contains(&frame) {
                let [from, to] = pictures[0].crossing.expect("both clips are there");
                if from != 0 {
                    shows(from, 64, frame);
                }
                if to != 0 {
                    shows(to, 192, frame - 80);
                }
                // The deck's own picture is the clip it is on, once it is in.
                assert_eq!(from == 0, frame < 100);
                assert_eq!(to == 0, frame >= 105);
                mixed += 1;
            } else {
                assert_eq!(pictures[0], DeckPictures::default(), "frame {frame}");
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        assert_eq!(mixed, 20);
        assert!(
            !shots.release(),
            "every file is closed after the transition"
        );

        // A jump into the middle fills in as soon as the files are read, and
        // a file that cannot be read leaves the cut and says so.
        let seek = |shots: &mut LiveShots, pool: &MediaPool| {
            let started = Instant::now();
            let ready = [true; 4];
            let active = [Some(1), None, None, None];
            loop {
                let motion = at(98, 0.0);
                let problem = shots.update(&sequence, pool, motion, ready, |_, _, _| {});
                let pictures = shots.pictures(&sequence, motion, active, ready, 2);
                if problem.is_some() || pictures[0].crossing.is_some() {
                    return (problem, pictures[0].crossing);
                }
                assert!(started.elapsed() < Duration::from_secs(10), "never ready");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let (problem, crossing) = seek(&mut shots, &pool);
        assert_eq!((problem, crossing), (None, Some([0, 1])));
        assert!(shots.release());
        std::fs::remove_file(dir.join("b.mkv")).unwrap();
        let (problem, crossing) = seek(&mut shots, &pool);
        assert!(problem.unwrap().contains("clip 2"));
        assert_eq!(crossing, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_two_decks_cross_at_once_and_the_highest_tracks_win() {
        let mut sequence = ShowSequence::default();
        let mut shots = LiveShots::default();
        let mut active = [None; 4];
        for deck in 0..4_u8 {
            let id = u64::from(deck) * 2 + 1;
            sequence.clips.push(clip(id, deck, 1, 0, 50, 0));
            sequence.clips.push(clip(id + 1, deck, 1, 50, 50, 50));
            sequence
                .set_transition(id + 1, TransitionKind::Zoom, 10, &|_| None)
                .unwrap();
            active[usize::from(deck)] = Some(id);
            shots.decks[usize::from(deck)][0] = Spare {
                reading: Some(Reading {
                    clip: id + 1,
                    path: PathBuf::new(),
                    still: false,
                }),
                shown: Some(48),
                ..Default::default()
            };
        }
        let crossing = |frame| {
            shots
                .pictures(
                    &sequence,
                    at(frame, 1.0),
                    active,
                    [true; 4],
                    crossing_limit([1920, 1080]),
                )
                .map(|deck| deck.crossing)
        };
        assert_eq!(crossing(49), [None, None, Some([0, 1]), Some([0, 1])]);
        // A picture left far behind is not mixed in.
        shots.decks[3][0].shown = Some(20);
        let pictures = shots.pictures(&sequence, at(49, 1.0), active, [true; 4], 2);
        assert_eq!(pictures[3].crossing, None);
        assert_eq!(pictures[1].crossing, Some([0, 1]));
        // A 4K program affords one.
        let limit = crossing_limit([3840, 2160]);
        let pictures = shots.pictures(&sequence, at(49, 1.0), active, [true; 4], limit);
        assert_eq!(
            pictures
                .iter()
                .filter(|deck| deck.crossing.is_some())
                .count(),
            1
        );
    }
}
