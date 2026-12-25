//! Offline sequence rendering: the picture a sequence makes at a frame,
//! composited by the same four-deck compositor the live mix uses but on its
//! own GPU device, with its own decoders. It never launches, seeks or reads a
//! live deck, so it can run while a show is on screen.
//!
//! Determinism. A frame depends only on the scene (sequence, media, look) and
//! the frame number: sources are read by exact timestamp, effect time is the
//! frame's own time, and nothing is carried from one render to the next
//! except decoder position. The look is a snapshot taken when the job starts.
//! Live modulation (LFOs, audio-reactive values), master effects, output
//! mapping, blackout and freeze are not part of it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use virtual_core::sequence::{
    ClipKind, SequenceClip, ShowSequence, find_sequence, nesting_problem, track_label,
};
use virtual_core::sequence_audio::{MIX_CHANNELS, SequenceMixer, frame_to_sample, limit};
use virtual_core::sequence_look::Transition;
use virtual_media::{
    FileAudioSources, MovieMetadata, MoviePreset, MovieWriter, SourceFrameReader, VideoFramePayload,
};
use virtual_render::{DeckCrossing, DeckPackageSlot, FourDeckCompositor, MixerParams};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Sample rate of exported movie audio.
pub(crate) const EXPORT_AUDIO_RATE: u32 = 48_000;
/// Longest edge of the isolated preview.
const PREVIEW_EDGE: u32 = 640;

/// How the mix looks: the mixer and deck-effect settings a render applies.
#[derive(Clone)]
pub(crate) struct RenderLook {
    /// Levels, buses, crossfade, order, transforms, blend modes and deck
    /// effects. `bypassed`, `time_seconds`, `output_aspect` and `blackout`
    /// are set per frame by the renderer.
    pub params: MixerParams,
    pub packages: [DeckPackageSlot; 4],
    /// Deck effect package manifests the compositor may need.
    pub manifests: Vec<PathBuf>,
}

impl Default for RenderLook {
    fn default() -> Self {
        Self {
            params: MixerParams::default(),
            packages: std::array::from_fn(|_| DeckPackageSlot::default()),
            manifests: Vec::new(),
        }
    }
}

/// Pool asset id to its file and probe.
pub(crate) type SceneMedia = HashMap<u64, (PathBuf, Option<MovieMetadata>)>;

/// Everything a render needs, detached from the app's live state.
#[derive(Clone, Default)]
pub(crate) struct RenderScene {
    pub sequence: ShowSequence,
    /// The sequences its clips may play.
    pub others: Arc<Vec<ShowSequence>>,
    pub media: Arc<SceneMedia>,
    pub look: RenderLook,
}

impl RenderScene {
    fn view(&self) -> SceneView<'_> {
        SceneView {
            sequence: &self.sequence,
            others: &self.others,
            media: &self.media,
            look: &self.look,
        }
    }

    /// The first clip in a frame range that cannot be rendered, if any.
    pub fn check(&self, from: u64, to: u64) -> Result<(), String> {
        nesting_problem(&self.sequence, &self.others).map_err(str::to_owned)?;
        self.view().check(from, to)
    }
}

/// How a sequence looks inside another: as it was cut, with nothing the
/// operator set on the decks. That is applied once, around the whole of it.
pub(crate) fn nested_look(manifests: Vec<PathBuf>) -> RenderLook {
    let mut look = RenderLook {
        manifests,
        ..Default::default()
    };
    look.params.levels = [1.0; 4];
    look.params.crossfade_gains = [1.0; 2];
    look
}

/// A scene, or a sequence nested in one.
#[derive(Clone, Copy)]
struct SceneView<'a> {
    sequence: &'a ShowSequence,
    others: &'a [ShowSequence],
    media: &'a SceneMedia,
    look: &'a RenderLook,
}

impl<'a> SceneView<'a> {
    /// What a deck shows at a frame: nothing, one clip, or the two clips of
    /// a transition.
    fn shots(self, deck: u8, frame: u64) -> Result<Shots<'a>, String> {
        let Some(clip) = self.sequence.playable_on_deck(deck, frame) else {
            return Ok(Shots::None);
        };
        match self
            .sequence
            .transition_at(clip.track, frame)
            .filter(|transition| transition.kind.overlaps())
        {
            None => Ok(Shots::One(self.shot(clip, frame)?)),
            Some(transition) => Ok(Shots::Two {
                from: self.shot(transition.from, frame)?,
                to: self.shot(transition.to, frame)?,
                transition,
            }),
        }
    }

    /// The source frame a clip shows, or why it cannot be rendered. The frame
    /// may lie past either end of the clip, inside a transition.
    fn shot(self, clip: &'a SequenceClip, frame: u64) -> Result<Shot<'a>, String> {
        let fail = |reason: &str| format!("{} · {}: {reason}", track_label(clip.track), clip.name);
        match clip.kind {
            ClipKind::Media => {}
            ClipKind::Adjustment => {
                return Ok(Shot {
                    clip,
                    picture: Picture::Below,
                });
            }
            ClipKind::Sequence(id) => {
                let sequence = find_sequence(self.others, id)
                    .ok_or_else(|| fail("its sequence is no longer in the project"))?;
                let source = clip
                    .source_frame(frame as i64 - clip.start as i64)
                    .ok_or_else(|| fail("the transition needs frames from before its start"))?;
                return Ok(Shot {
                    clip,
                    picture: Picture::Sequence {
                        sequence,
                        frame: self.sequence.rate().convert(source, sequence.rate()),
                    },
                });
            }
        }
        let (path, movie) = self
            .media
            .get(&clip.asset)
            .ok_or_else(|| fail("media is missing from the pool"))?;
        if path.as_os_str().is_empty() {
            return Err(fail("media is offline; relink it"));
        }
        let movie = movie
            .as_ref()
            .ok_or_else(|| fail("media is not readable yet"))?;
        if virtual_media::is_audio_only(movie) {
            return Err(fail("media has no picture"));
        }
        let rate = self.sequence.rate();
        // A still is one picture however the clip was cut.
        let source = if virtual_media::is_single_image(movie) {
            0
        } else {
            let source = clip
                .source_frame(frame as i64 - clip.start as i64)
                .ok_or_else(|| fail("the transition needs source from before the file starts"))?;
            if movie
                .duration
                .is_some_and(|length| rate.seconds(source) > length.as_seconds() + 1e-6)
            {
                return Err(fail("the source is shorter than the clip"));
            }
            source
        };
        let time = rate
            .time(source)
            .map_err(|error| fail(&error.to_string()))?;
        Ok(Shot {
            clip,
            picture: Picture::File { path, movie, time },
        })
    }

    fn check(self, from: u64, to: u64) -> Result<(), String> {
        for clip in &self.sequence.clips {
            let Some(deck) = self.sequence.track(clip.track).and_then(|track| track.deck) else {
                continue;
            };
            if virtual_core::sequence::is_audio(clip.track)
                || clip.end() <= from
                || clip.start >= to
            {
                continue;
            }
            // The clip's first and last frames in range, where it is on top,
            // and the ends of its transition, which reach furthest into the
            // source of both clips.
            let ends = self
                .sequence
                .transition_into(clip)
                .map(|transition| [transition.start, transition.end - 1])
                .into_iter()
                .flatten()
                .filter(|frame| (from..to).contains(frame));
            for frame in [clip.start.max(from), clip.end().min(to) - 1]
                .into_iter()
                .chain(ends)
            {
                if self
                    .sequence
                    .playable_on_deck(deck, frame)
                    .is_some_and(|shown| shown.track == clip.track)
                {
                    self.shots(deck, frame)?;
                }
            }
            if let Some(nested) = clip.nested().and_then(|id| find_sequence(self.others, id)) {
                let rate = |frame| self.sequence.rate().convert(frame, nested.rate());
                Self {
                    sequence: nested,
                    ..self
                }
                .check(rate(clip.source_in), rate(clip.source_end()).max(1))
                .map_err(|error| format!("{} · {error}", nested.name))?;
            }
        }
        Ok(())
    }
}

/// One clip's picture at one frame.
struct Shot<'a> {
    clip: &'a SequenceClip,
    picture: Picture<'a>,
}

#[derive(Clone, Copy)]
enum Picture<'a> {
    File {
        path: &'a PathBuf,
        movie: &'a MovieMetadata,
        time: virtual_core::MediaTime,
    },
    Sequence {
        sequence: &'a ShowSequence,
        frame: u64,
    },
    /// An adjustment layer: what is beneath it.
    Below,
}

/// What one of a deck's pictures holds.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Asset(u64, virtual_core::MediaTime),
    /// A nested sequence's picture is only good for the frame it was made for:
    /// the sequence may have been edited since.
    Sequence,
}

enum Shots<'a> {
    None,
    One(Shot<'a>),
    Two {
        from: Shot<'a>,
        to: Shot<'a>,
        transition: Transition<'a>,
    },
}

/// A compositor on a private GPU device with a readback target.
pub(crate) struct SequenceRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    compositor: FourDeckCompositor,
    target: wgpu::Texture,
    readback: wgpu::Buffer,
    extent: [u32; 2],
    padded_row: u32,
    /// Two per deck: a transition reads both of its clips.
    readers: [[SourceFrameReader; 2]; 4],
    /// What each reader's texture holds: asset and frame timestamp.
    shown: [[Option<Held>; 2]; 4],
    pixels: Vec<u8>,
    /// A renderer for each sequence nested in this one, with its own
    /// decoders, so that they read forward undisturbed. Last used last.
    nested: Vec<(u64, SequenceRenderer)>,
    nested_look: Arc<RenderLook>,
}

/// Nested sequences kept open at once.
const NESTED_RENDERERS: usize = 4;

impl SequenceRenderer {
    pub fn new(extent: [u32; 2], manifests: &[PathBuf]) -> Result<Self, String> {
        let [width, height] = extent;
        if width == 0 || height == 0 {
            return Err("The render size is empty".into());
        }
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .map_err(|error| format!("No GPU for rendering: {error}"))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|error| format!("Could not open the GPU for rendering: {error}"))?;
        Self::on(device, queue, extent, manifests)
    }

    /// On a GPU that is already open.
    fn on(
        device: wgpu::Device,
        queue: wgpu::Queue,
        extent: [u32; 2],
        manifests: &[PathBuf],
    ) -> Result<Self, String> {
        let [width, height] = extent;
        let mut compositor = FourDeckCompositor::new(&device, &queue, FORMAT);
        compositor.set_output_extent(&device, extent);
        compositor.watch_deck_effect_manifests(manifests.to_vec());
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sequence-render-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Rows in a GPU readback are padded to 256 bytes.
        let padded_row = (width * 4).div_ceil(256) * 256;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sequence-render-readback"),
            size: u64::from(padded_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(Self {
            device,
            queue,
            compositor,
            target,
            readback,
            extent,
            padded_row,
            readers: Default::default(),
            shown: Default::default(),
            pixels: vec![0; (width * height * 4) as usize],
            nested: Vec::new(),
            nested_look: Arc::new(nested_look(manifests.to_vec())),
        })
    }

    pub fn extent(&self) -> [u32; 2] {
        self.extent
    }

    /// Close every open file. The GPU stays ready for the next frame.
    pub fn rest(&mut self) {
        self.readers = Default::default();
        self.nested.clear();
    }

    /// Wait for the deck effect packages a look uses to finish compiling.
    fn packages_ready(&mut self, look: &RenderLook) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        for id in look
            .packages
            .iter()
            .filter(|slot| slot.active())
            .flat_map(used_packages)
        {
            while !self.compositor.deck_effect_loaded(id) {
                if Instant::now() > deadline {
                    return Err(format!(
                        "Deck effect \"{id}\" did not load: {}",
                        self.compositor.deck_effect_reload_status()
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
                self.compositor.poll_deck_effect_reload();
            }
        }
        // Clean plates and look-up tables: a render waits, it does not guess.
        self.compositor.load_effect_files(&look.packages);
        Ok(())
    }

    /// Render one sequence frame. Returns tightly packed, top-to-bottom,
    /// sRGB-encoded RGBA. A clip that cannot be shown is an error naming it,
    /// never a silent black frame.
    pub fn render(&mut self, scene: &RenderScene, frame: u64) -> Result<&[u8], String> {
        self.packages_ready(&scene.look)?;
        self.render_view(scene.view(), frame)?;
        Ok(&self.pixels)
    }

    fn render_view(&mut self, scene: SceneView<'_>, frame: u64) -> Result<(), String> {
        let [width, height] = self.extent;
        let mut params = scene.look.params;
        params.time_seconds = scene.sequence.rate().seconds(frame) as f32;
        params.output_aspect = width as f32 / height as f32;
        params.blackout = false;
        let mut crossings = Vec::new();
        for deck in 0..4 {
            params.bypassed[deck] = false;
            params.adjustments[deck] = false;
            match scene.shots(deck as u8, frame)? {
                Shots::None => params.bypassed[deck] = true,
                Shots::One(shot) => {
                    params.adjustments[deck] = shot.clip.is_adjustment();
                    // Where a nested sequence is empty it shows what is
                    // beneath it, as a gap would.
                    params.bypassed[deck] = !self.place(scene, deck, 0, &shot)?;
                    crate::sequence_look::apply(
                        &mut params,
                        deck,
                        scene.sequence,
                        shot.clip,
                        frame,
                    );
                }
                Shots::Two {
                    from,
                    to,
                    transition,
                } => {
                    self.place(scene, deck, 0, &from)?;
                    self.place(scene, deck, 1, &to)?;
                    crossings.push(crate::sequence_look::crossing(
                        &params,
                        deck,
                        scene.sequence,
                        &transition,
                        frame,
                        [0, 1],
                    ));
                }
            }
        }
        self.compose(params, &scene.look.packages, &crossings)
    }

    /// Render a frame of a sequence nested in this one.
    fn nested_frame(
        &mut self,
        scene: SceneView<'_>,
        sequence: &ShowSequence,
        frame: u64,
    ) -> Result<virtual_media::RgbaFrame, String> {
        let mut child = match self.nested.iter().position(|(id, _)| *id == sequence.id) {
            Some(index) => self.nested.remove(index).1,
            None => {
                if self.nested.len() >= NESTED_RENDERERS {
                    self.nested.remove(0);
                }
                Self::on(
                    self.device.clone(),
                    self.queue.clone(),
                    self.extent,
                    &self.nested_look.manifests,
                )?
            }
        };
        let look = Arc::clone(&self.nested_look);
        let view = SceneView {
            sequence,
            look: &look,
            ..scene
        };
        let result = child
            .render_view(view, frame)
            .map_err(|error| format!("{} · {error}", sequence.name))
            .map(|()| virtual_media::RgbaFrame {
                extent: child.extent,
                data: child.pixels.clone().into(),
            });
        self.nested.push((sequence.id, child));
        result
    }

    /// Put a clip's picture at a frame in one of a deck's pictures. Returns
    /// whether there is anything to show.
    fn place(
        &mut self,
        scene: SceneView<'_>,
        deck: usize,
        picture: usize,
        shot: &Shot<'_>,
    ) -> Result<bool, String> {
        let clip = shot.clip;
        let (path, movie, time) = match shot.picture {
            Picture::Below => return Ok(true),
            Picture::Sequence { sequence, frame } => {
                let pixels = self.nested_frame(scene, sequence, frame)?;
                self.compositor
                    .upload_picture(
                        &self.device,
                        &self.queue,
                        deck,
                        picture,
                        &VideoFramePayload::Rgba8(pixels),
                    )
                    .map_err(|error| format!("{}: {error}", clip.name))?;
                self.shown[deck][picture] = Some(Held::Sequence);
                return Ok(shows_anything(sequence, frame));
            }
            Picture::File { path, movie, time } => (path, movie, time),
        };
        let seek = movie.keyframes.nearest_preceding(time).unwrap_or(time);
        let decoded = self.readers[deck][picture]
            .frame_at(path, time, seek)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let held = Held::Asset(clip.asset, decoded.pts);
        if self.shown[deck][picture] != Some(held) {
            self.compositor
                .upload_picture(
                    &self.device,
                    &self.queue,
                    deck,
                    picture,
                    &VideoFramePayload::Rgba8(decoded.pixels.clone()),
                )
                .map_err(|error| format!("{}: {error}", path.display()))?;
            self.shown[deck][picture] = Some(held);
        }
        Ok(true)
    }

    /// Draw the decks as they stand and read the picture back into `pixels`.
    fn compose(
        &mut self,
        params: MixerParams,
        packages: &[DeckPackageSlot; 4],
        crossings: &[DeckCrossing],
    ) -> Result<(), String> {
        let [width, height] = self.extent;
        let view = self.target.create_view(&Default::default());
        self.compositor.draw_crossings(
            &self.device,
            &self.queue,
            &view,
            params,
            packages,
            crossings,
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let mapped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&mapped);
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                flag.store(result.is_ok(), Ordering::SeqCst);
            });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|error| format!("GPU readback failed: {error}"))?;
        if !mapped.load(Ordering::SeqCst) {
            return Err("GPU readback failed".into());
        }
        {
            let data = self.readback.slice(..).get_mapped_range();
            let row = (width * 4) as usize;
            for (line, out) in self.pixels.chunks_exact_mut(row).enumerate() {
                let start = line * self.padded_row as usize;
                out.copy_from_slice(&data[start..start + row]);
            }
        }
        self.readback.unmap();
        Ok(())
    }
}

/// Whether any clip of a sequence shows at a frame.
pub(crate) fn shows_anything(sequence: &ShowSequence, frame: u64) -> bool {
    (0..4).any(|deck| sequence.playable_on_deck(deck, frame).is_some())
}

/// The effect packages a deck's slot runs: its own, or its patch's.
fn used_packages(slot: &DeckPackageSlot) -> Vec<&str> {
    match &slot.patch {
        None => vec![slot.package_id.as_str()],
        Some(patch) => patch
            .graph
            .nodes
            .iter()
            .filter_map(|node| node.kind.strip_prefix(virtual_graph::PATCH_EFFECT_PREFIX))
            .collect(),
    }
}

/// What to export.
pub(crate) struct MovieRequest {
    pub scene: RenderScene,
    pub path: PathBuf,
    pub preset: MoviePreset,
    pub extent: [u32; 2],
    /// Sequence frames to render: `from..to`.
    pub range: (u64, u64),
}

/// A movie export running on its own thread.
pub(crate) struct MovieJob {
    pub total: u64,
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<String, String>>,
}

impl MovieJob {
    pub fn start(request: MovieRequest) -> Self {
        let progress = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, result) = mpsc::sync_channel(1);
        let total = request.range.1.saturating_sub(request.range.0);
        let (done, stop) = (Arc::clone(&progress), Arc::clone(&cancel));
        std::thread::Builder::new()
            .name("virtual-movie-export".to_owned())
            .spawn(move || {
                let _ = sender.send(export_movie(&request, &done, &stop));
            })
            .expect("spawn movie export");
        Self {
            total,
            progress,
            cancel,
            result,
        }
    }

    /// Frames written so far.
    pub fn done(&self) -> u64 {
        self.progress.load(Ordering::Relaxed)
    }

    /// Stop after the frame in progress; the partial file is removed.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// The outcome, once the job has ended.
    pub fn poll(&self) -> Option<Result<String, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("The export stopped unexpectedly".into())),
        }
    }
}

/// Render and encode a frame range with its audio. One frame at a time: at
/// most two decoded frames per deck (in a transition) and one rendered frame
/// are in memory.
pub(crate) fn export_movie(
    request: &MovieRequest,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let (from, to) = request.range;
    let scene = &request.scene;
    scene.sequence.validate().map_err(str::to_owned)?;
    if from >= to {
        return Err("There is nothing to export in this range".into());
    }
    // Every clip must be renderable before a single frame is written.
    scene.check(from, to)?;
    let rate = scene.sequence.rate();
    let mut mixer = SequenceMixer::new(
        &scene.sequence,
        &scene.others,
        EXPORT_AUDIO_RATE,
        frame_to_sample(rate, from, EXPORT_AUDIO_RATE),
    );
    let audible = mixer.upcoming(i64::MAX / 4).next().is_some();
    let mut files = FileAudioSources::new(
        EXPORT_AUDIO_RATE,
        scene
            .media
            .iter()
            .map(|(id, (path, _))| (*id, path.clone())),
    );
    let mut renderer = SequenceRenderer::new(request.extent, &scene.look.manifests)?;
    let mut writer = MovieWriter::create(
        &request.path,
        request.preset,
        request.extent,
        rate,
        audible.then_some(EXPORT_AUDIO_RATE),
    )?;
    let mut block = Vec::new();
    let mut clipped = false;
    for frame in from..to {
        if cancel.load(Ordering::SeqCst) {
            // Dropping the writer removes the partial file.
            return Err("Export cancelled".into());
        }
        writer.write_video(renderer.render(scene, frame)?)?;
        if audible {
            // Exactly this frame's samples, so sound and picture end together.
            let samples = frame_to_sample(rate, frame + 1, EXPORT_AUDIO_RATE) - mixer.position;
            block.clear();
            block.resize(samples.max(0) as usize * MIX_CHANNELS, 0.0);
            let keep: Vec<u64> = mixer
                .upcoming(i64::from(EXPORT_AUDIO_RATE) * 2)
                .map(|voice| voice.clip)
                .collect();
            files.retain(&keep);
            mixer.render(&mut block, &mut files);
            clipped |= limit(&mut block).clipped;
            if let Some(error) = files.last_error.take() {
                return Err(format!("An audio source could not be read: {error}"));
            }
            writer.write_audio(&block)?;
        }
        progress.store(frame - from + 1, Ordering::Relaxed);
    }
    writer.finish()?;
    Ok(format!(
        "Movie exported: {} · {} frame(s) · {}{}",
        request.path.display(),
        to - from,
        if audible { "with audio" } else { "no audio" },
        if clipped {
            " · the audio clipped; lower a gain and export again"
        } else {
            ""
        }
    ))
}

/// The newest frame the Program monitor wants previewed.
pub(crate) struct PreviewRequest {
    pub scene: Arc<RenderScene>,
    pub frame: u64,
    /// Aspect of the composition, as width and height.
    pub aspect: [u32; 2],
    pub token: u64,
}

pub(crate) struct PreviewFrame {
    pub token: u64,
    pub extent: [u32; 2],
    pub result: Result<Vec<u8>, String>,
}

#[derive(Default)]
struct PreviewSlot {
    request: Option<PreviewRequest>,
    closed: bool,
}

/// One thread that renders the newest requested frame at preview size.
pub(crate) struct PreviewWorker {
    slot: Arc<(Mutex<PreviewSlot>, Condvar)>,
    results: Receiver<PreviewFrame>,
}

/// Preview size for a composition aspect: at most `PREVIEW_EDGE` on a side.
pub(crate) fn preview_extent([width, height]: [u32; 2]) -> [u32; 2] {
    let scale = f64::from(PREVIEW_EDGE) / f64::from(width.max(height).max(1));
    let fit = |edge: u32| ((f64::from(edge) * scale.min(1.0)).round() as u32).max(2);
    [fit(width), fit(height)]
}

impl PreviewWorker {
    pub fn new() -> Self {
        let slot = Arc::new((Mutex::new(PreviewSlot::default()), Condvar::new()));
        let (outgoing, results) = mpsc::sync_channel(2);
        let shared = Arc::clone(&slot);
        std::thread::Builder::new()
            .name("virtual-sequence-preview".to_owned())
            .spawn(move || {
                let mut renderer: Option<(SequenceRenderer, Vec<PathBuf>)> = None;
                loop {
                    let request = {
                        let (lock, wake) = &*shared;
                        let mut slot = lock.lock().unwrap_or_else(PoisonError::into_inner);
                        loop {
                            if slot.closed {
                                return;
                            }
                            if let Some(request) = slot.request.take() {
                                break request;
                            }
                            slot = wake.wait(slot).unwrap_or_else(PoisonError::into_inner);
                        }
                    };
                    let extent = preview_extent(request.aspect);
                    let manifests = &request.scene.look.manifests;
                    // A new size or set of effect packages needs a new compositor.
                    if renderer.as_ref().is_none_or(|(renderer, known)| {
                        renderer.extent() != extent || known != manifests
                    }) {
                        renderer = None;
                    }
                    let result = match &mut renderer {
                        Some((renderer, _)) => Ok(renderer),
                        None => SequenceRenderer::new(extent, manifests)
                            .map(|created| &mut renderer.insert((created, manifests.clone())).0),
                    }
                    .and_then(|renderer| {
                        renderer
                            .render(&request.scene, request.frame)
                            .map(<[u8]>::to_vec)
                    });
                    let frame = PreviewFrame {
                        token: request.token,
                        extent,
                        result,
                    };
                    if outgoing.send(frame).is_err() {
                        return;
                    }
                }
            })
            .expect("spawn sequence preview worker");
        Self { slot, results }
    }

    /// Replace any request the worker has not started yet.
    pub fn submit(&self, request: PreviewRequest) {
        let (lock, wake) = &*self.slot;
        lock.lock().unwrap_or_else(PoisonError::into_inner).request = Some(request);
        wake.notify_one();
    }

    pub fn try_recv(&self) -> Result<PreviewFrame, TryRecvError> {
        self.results.try_recv()
    }
}

impl Drop for PreviewWorker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.slot;
        lock.lock().unwrap_or_else(PoisonError::into_inner).closed = true;
        wake.notify_one();
    }
}

/// The isolated preview as the Program monitor shows it.
#[derive(Default)]
pub(crate) struct SequencePreview {
    pub texture: Option<egui::TextureHandle>,
    pub error: Option<String>,
    /// The frame, edit and media state last asked for.
    requested: Option<(u64, u64)>,
    /// The sequence as last sent, to notice edits.
    sent: ShowSequence,
    edits: u64,
    next_token: u64,
}

impl crate::State {
    /// The mix as it is set right now, for an offline render. Modulation is
    /// left out: an LFO or audio-reactive value has no meaning off the clock.
    fn render_look(&self) -> RenderLook {
        use virtual_media::{CrossfadeBus, DeckId};
        RenderLook {
            params: MixerParams {
                levels: std::array::from_fn(|index| self.mixer.deck(DeckId::ALL[index]).level),
                solo: self.ui.solo,
                bypassed: [false; 4],
                // On the timeline a clip says so, not the deck.
                adjustments: [false; 4],
                buses: std::array::from_fn(|index| match self.mixer.deck(DeckId::ALL[index]).bus {
                    CrossfadeBus::Left => virtual_render::MixerBus::A,
                    CrossfadeBus::Right => virtual_render::MixerBus::B,
                }),
                crossfade_gains: crate::crossfade_gains(self.ui.crossfader, self.ui.equal_power),
                layer_order: self.ui.layer_order,
                pinned_deck: self.ui.pinned_deck.map(|deck| deck.index() as u8),
                transforms: self.ui.transforms,
                blend_modes: self.ui.blend_modes,
                output_aspect: 1.0,
                effects: self.ui.effects,
                master_opacity: self.ui.master_opacity,
                time_seconds: 0.0,
                blackout: false,
            },
            packages: self.ui.deck_packages.clone(),
            manifests: self
                .ui
                .deck_effect_packages
                .iter()
                .map(|effect| effect.manifest_path.clone())
                .collect(),
        }
    }

    fn scene_media(&self) -> SceneMedia {
        self.ui
            .media_pool
            .assets()
            .iter()
            .map(|asset| (asset.id, (asset.path.clone(), asset.movie.clone())))
            .collect()
    }

    pub(crate) fn render_scene(&self) -> RenderScene {
        RenderScene {
            sequence: self.ui.sequence.clone(),
            others: Arc::new(self.ui.other_sequences()),
            media: Arc::new(self.scene_media()),
            look: self.render_look(),
        }
    }

    /// Keep the Program monitor's isolated preview on the playhead frame
    /// while the timeline is not driving the live decks.
    pub(crate) fn poll_sequence_preview(&mut self) {
        use std::hash::{Hash, Hasher};
        let wanted = self.ui.session_active() && !self.ui.session_editor.armed;
        if !wanted {
            self.ui.sequence_preview.requested = None;
        } else {
            if self.ui.sequence_preview.sent != self.ui.sequence {
                self.ui.sequence_preview.sent = self.ui.sequence.clone();
                self.ui.sequence_preview.edits += 1;
            }
            // Media arriving, relinking or failing changes the picture too.
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.ui.sequence_preview.edits.hash(&mut hasher);
            for asset in self.ui.media_pool.assets() {
                (asset.id, &asset.path, asset.movie.is_some()).hash(&mut hasher);
            }
            let key = (self.ui.session_editor.frame, hasher.finish());
            if self.ui.sequence_preview.requested != Some(key) {
                self.ui.sequence_preview.requested = Some(key);
                self.ui.sequence_preview.next_token += 1;
                self.preview_worker.submit(PreviewRequest {
                    scene: Arc::new(self.render_scene()),
                    frame: key.0,
                    aspect: self.ui.composition_extent,
                    token: self.ui.sequence_preview.next_token,
                });
            }
        }
        loop {
            let frame = match self.preview_worker.try_recv() {
                Ok(frame) => frame,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.preview_worker = PreviewWorker::new();
                    self.ui.sequence_preview.error = Some("Sequence preview stopped".into());
                    self.ui.sequence_preview.requested = None;
                    break;
                }
            };
            // Only the newest request's answer is worth showing.
            if frame.token != self.ui.sequence_preview.next_token {
                continue;
            }
            match frame.result {
                Ok(pixels) => {
                    self.ui.sequence_preview.error = None;
                    self.ui.scopes.show_preview(crate::ui::scopes::Sample::new(
                        &pixels,
                        frame.extent,
                        frame.extent[0] as usize * 4,
                    ));
                    self.ui.sequence_preview.texture =
                        Some(self.egui_state.egui_ctx().load_texture(
                            "sequence-preview",
                            egui::ColorImage::from_rgba_unmultiplied(
                                [frame.extent[0] as usize, frame.extent[1] as usize],
                                &pixels,
                            ),
                            egui::TextureOptions::LINEAR,
                        ));
                }
                Err(error) => self.ui.sequence_preview.error = Some(error),
            }
            self.window.request_redraw();
        }
    }

    /// Ask where to save, then render the open sequence to a movie.
    pub(crate) fn export_movie_dialog(&mut self) {
        let status = &mut self.ui.session_editor.status;
        if self.movie_job.is_some() {
            *status = "A movie export is already running".into();
            return;
        }
        let preset = self.ui.movie_preset;
        if let Err(reason) = preset.available() {
            *status = reason;
            return;
        }
        let sequence = &self.ui.sequence;
        let range = sequence.marked_range().unwrap_or((0, sequence.duration()));
        if range.0 >= range.1 {
            *status = "The sequence is empty".into();
            return;
        }
        // Delivery codecs need even dimensions.
        let extent = self.ui.composition_extent.map(|edge| (edge & !1).max(2));
        let scene = self.render_scene();
        if let Err(error) = scene.check(range.0, range.1) {
            self.ui.session_editor.status = error;
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("show.{}", preset.extension()))
            .add_filter(preset.label(), &[preset.extension()])
            .save_file()
        else {
            return;
        };
        self.ui.movie_progress = Some((0, range.1 - range.0));
        self.ui.session_editor.status = format!(
            "Exporting {} × {} {}…",
            extent[0],
            extent[1],
            preset.label()
        );
        self.movie_job = Some(MovieJob::start(MovieRequest {
            scene,
            path,
            preset,
            extent,
            range,
        }));
    }

    pub(crate) fn cancel_movie_export(&mut self) {
        if let Some(job) = &self.movie_job {
            job.cancel();
        }
    }

    pub(crate) fn poll_movie_export(&mut self) {
        let Some(job) = &self.movie_job else {
            return;
        };
        self.ui.movie_progress = Some((job.done(), job.total));
        if let Some(result) = job.poll() {
            self.ui.session_editor.status =
                result.unwrap_or_else(|error| format!("Movie export failed: {error}"));
            self.ui.movie_progress = None;
            self.movie_job = None;
        }
        self.window.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use virtual_core::CurveType;
    use virtual_core::MediaTime;
    use virtual_core::sequence::AUDIO_TRACK_BASE;
    use virtual_core::sequence_look::{ClipTransition, LookParam, TransitionKind};

    const EXTENT: [u32; 2] = [64, 48];

    /// The colour of a source frame: red and green say which frame, blue
    /// says which file.
    fn colour(index: u64, tag: u8) -> [u8; 4] {
        [(index * 8) as u8, 255 - (index * 8) as u8, tag, 255]
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("virtual-render-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A lossless 30 fps movie of `frames` flat frames, each its own colour.
    fn movie(dir: &std::path::Path, name: &str, tag: u8, frames: u64) -> (PathBuf, MovieMetadata) {
        let path = dir.join(name);
        let rate = ShowSequence::default().rate();
        let mut writer =
            MovieWriter::create(&path, MoviePreset::Lossless, EXTENT, rate, None).unwrap();
        for index in 0..frames {
            writer
                .write_video(&colour(index, tag).repeat((EXTENT[0] * EXTENT[1]) as usize))
                .unwrap();
        }
        writer.finish().unwrap();
        let probed = virtual_media::probe_movie(&path).unwrap();
        (path, probed)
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
            name: format!("clip {id}"),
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

    /// Two files, one track of cuts (plain, another file, reversed, double
    /// speed), a gap, and a second track over the start.
    fn scene(dir: &std::path::Path) -> RenderScene {
        let (a, a_probe) = movie(dir, "a.mkv", 64, 30);
        let (b, b_probe) = movie(dir, "b.mkv", 160, 30);
        let mut reversed = clip(3, 0, 1, 20, 10, 0);
        reversed.speed = -100;
        let mut fast = clip(4, 0, 1, 30, 5, 10);
        fast.speed = 200;
        let mut look = RenderLook::default();
        look.params.levels = [1.0; 4];
        RenderScene {
            sequence: ShowSequence {
                clips: vec![
                    clip(1, 0, 1, 0, 10, 5),
                    clip(2, 0, 2, 10, 10, 0),
                    reversed,
                    fast,
                    clip(5, 0, 2, 40, 5, 20),
                    clip(6, 1, 2, 0, 3, 25),
                ],
                ..Default::default()
            },
            others: Default::default(),
            media: Arc::new([(1, (a, Some(a_probe))), (2, (b, Some(b_probe)))].into()),
            look,
        }
    }

    /// What the centre of each frame of `scene` should be: source frame and file tag.
    fn expected(frame: u64) -> Option<(u64, u8)> {
        match frame {
            // V2 (deck B) sits over V1 for the first three frames.
            0..=2 => Some((25 + frame, 160)),
            3..=9 => Some((5 + frame, 64)),
            10..=19 => Some((frame - 10, 160)),
            // Reversed: source frames 9 down to 0.
            20..=29 => Some((29 - frame, 64)),
            // Double speed from source frame 10.
            30..=34 => Some((10 + (frame - 30) * 2, 64)),
            35..=39 => None,
            40..=44 => Some((frame - 20, 160)),
            _ => None,
        }
    }

    fn near(pixel: &[u8], want: [u8; 4], what: &str) {
        for channel in 0..3 {
            assert!(
                (i32::from(pixel[channel]) - i32::from(want[channel])).abs() <= 2,
                "{what}: {:?} is not {want:?}",
                &pixel[..4]
            );
        }
    }

    fn renderer() -> Option<SequenceRenderer> {
        match SequenceRenderer::new(EXTENT, &[]) {
            Ok(renderer) => Some(renderer),
            Err(error) => {
                eprintln!("no GPU adapter; skipping ({error})");
                None
            }
        }
    }

    #[test]
    fn every_frame_shows_the_exact_source_frame_the_edit_calls_for() {
        let Some(mut renderer) = renderer() else {
            return;
        };
        let dir = scratch("frames");
        let scene = scene(&dir);
        scene.check(0, 45).unwrap();
        let centre = ((24 * 64 + 32) * 4) as usize;
        // In order, as an export reads them.
        for frame in 0..46 {
            let pixels = renderer.render(&scene, frame).unwrap();
            assert_eq!(pixels.len(), 64 * 48 * 4);
            match expected(frame) {
                Some((source, tag)) => {
                    near(
                        &pixels[centre..],
                        colour(source, tag),
                        &format!("frame {frame}"),
                    );
                    near(
                        pixels,
                        colour(source, tag),
                        &format!("frame {frame} corner"),
                    );
                }
                None => near(
                    &pixels[centre..],
                    [0, 0, 0, 255],
                    &format!("gap frame {frame}"),
                ),
            }
        }
        // Out of order, as a preview scrubs: the answer does not depend on
        // what was rendered before.
        for frame in [33, 4, 27, 12, 0, 44, 21, 31, 9, 10] {
            let (source, tag) = expected(frame).unwrap();
            let pixels = renderer.render(&scene, frame).unwrap();
            near(
                &pixels[centre..],
                colour(source, tag),
                &format!("scrub to {frame}"),
            );
        }
        // A muted upper track and a lower level change the picture as live.
        let mut changed = scene.clone();
        changed.sequence.tracks[1].muted = true;
        near(
            &renderer.render(&changed, 1).unwrap()[centre..],
            colour(6, 64),
            "muted V2 shows V1",
        );
        changed.look.params.levels[0] = 0.5;
        let dim = renderer.render(&changed, 5).unwrap()[centre + 1];
        assert!(dim < 180 && dim > 60, "half level gave green {dim}");
        // Media that cannot be shown is an error naming the clip, in the
        // preflight and in the render, not a black frame.
        let mut broken = scene.clone();
        Arc::make_mut(&mut broken.media).get_mut(&2).unwrap().0 = PathBuf::new();
        assert!(broken.check(0, 45).unwrap_err().contains("clip 2"));
        assert!(
            broken.check(3, 9).is_ok(),
            "only clips in range are checked"
        );
        assert!(
            renderer
                .render(&broken, 12)
                .unwrap_err()
                .contains("offline")
        );
        Arc::make_mut(&mut broken.media).remove(&2);
        assert!(
            renderer
                .render(&broken, 12)
                .unwrap_err()
                .contains("missing")
        );
        // A clip that runs past its source is refused, not held on the last frame.
        let mut long = scene.clone();
        long.sequence.clips[1].source_in = 25;
        assert!(long.check(0, 45).unwrap_err().contains("shorter"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn looks_and_transitions_shape_the_picture_and_the_export_alike() {
        let Some(mut renderer) = renderer() else {
            return;
        };
        let dir = scratch("looks");
        let mut scene = scene(&dir);
        let pixel = |x: usize, y: usize| (y * 64 + x) * 4;
        let centre = pixel(32, 24);
        let length = |_: &SequenceClip| Some(30);
        // Clip 1 (file a, frames 5..15) dissolves into clip 2 (file b, 0..10).
        // Clip 2 starts at its file's first frame, so there is no spare
        // source until it is slipped.
        assert!(
            scene
                .sequence
                .set_transition(2, TransitionKind::Dissolve, 6, &length)
                .is_err()
        );
        scene.sequence.clips[1].source_in = 5;
        assert_eq!(
            scene
                .sequence
                .set_transition(2, TransitionKind::Dissolve, 6, &length),
            Ok(6)
        );
        scene.check(0, 45).unwrap();
        let linear = |level: u8| (f32::from(level) / 255.0).powf(2.2);
        let mixed = |frame: u64| {
            let share = (frame - 6) as f32 / 7.0;
            let (a, b) = (colour(5 + frame, 64), colour(frame - 5, 160));
            std::array::from_fn::<u8, 4, _>(|channel| {
                let light = linear(a[channel]) * (1.0 - share) + linear(b[channel]) * share;
                (light.powf(1.0 / 2.2) * 255.0).round() as u8
            })
        };
        for frame in 7..13 {
            let pixels = renderer.render(&scene, frame).unwrap();
            for channel in 0..3 {
                let (got, want) = (pixels[centre + channel], mixed(frame)[channel]);
                assert!(
                    got.abs_diff(want) <= 4,
                    "dissolve {frame}: {:?} is not {:?}",
                    &pixels[centre..centre + 3],
                    mixed(frame)
                );
            }
        }
        // The frames on either side are the clips alone.
        let alone = |renderer: &mut SequenceRenderer, frame, source, tag| {
            let pixels = renderer.render(&scene, frame).unwrap();
            near(&pixels[centre..], colour(source, tag), "beside a dissolve");
        };
        alone(&mut renderer, 6, 11, 64);
        alone(&mut renderer, 13, 8, 160);

        // A wipe shows each clip on its own side of the edge.
        let mut wipe = scene.clone();
        wipe.sequence.clips[1].transition = Some(ClipTransition {
            kind: TransitionKind::WipeRight,
            duration: 6,
            curve: CurveType::Linear,
        });
        let pixels = renderer.render(&wipe, 9).unwrap();
        near(&pixels[pixel(4, 24)..], colour(4, 160), "wiped in");
        near(&pixels[pixel(60, 24)..], colour(14, 64), "not yet wiped");
        // A dip never needs the other clip, and is dark at the cut.
        let mut dip = scene.clone();
        dip.sequence.clips[1].source_in = 0;
        dip.sequence.clips[1].transition = Some(ClipTransition {
            kind: TransitionKind::Dip,
            duration: 6,
            curve: CurveType::Linear,
        });
        let full = renderer.render(&dip, 5).unwrap()[centre + 1];
        let low = renderer.render(&dip, 9).unwrap()[centre + 1];
        assert!(low > 0 && low < full / 4 * 3, "{low} of {full}");
        // Two decks can cross at once: V2 over V1, both at frame 10.
        let mut both = scene.clone();
        both.sequence.clips.retain(|clip| clip.id != 6);
        both.sequence.clips.push(clip(6, 1, 2, 4, 6, 5));
        both.sequence.clips.push(clip(7, 1, 1, 10, 6, 5));
        both.sequence
            .set_transition(7, TransitionKind::WipeDown, 6, &length)
            .unwrap();
        let pixels = renderer.render(&both, 9).unwrap();
        near(&pixels[pixel(32, 4)..], colour(4, 64), "upper track, wiped");
        near(&pixels[pixel(32, 44)..], colour(10, 160), "upper track");

        // Keyframed motion and colour: clip 5 shrinks to half and loses its
        // colour halfway.
        let looked = &mut scene.sequence.clips[4].look;
        looked.set_animated(LookParam::Scale, 0, true);
        looked.set(LookParam::Scale, 4, 0.5);
        looked.set_animated(LookParam::Saturation, 0, true);
        looked.set(LookParam::Saturation, 4, 0.0);
        let pixels = renderer.render(&scene, 40).unwrap();
        near(
            &pixels[pixel(2, 2)..],
            colour(20, 160),
            "full size at first",
        );
        let pixels = renderer.render(&scene, 44).unwrap();
        near(
            &pixels[pixel(2, 2)..],
            [0, 0, 0, 255],
            "outside the picture",
        );
        let grey = &pixels[centre..centre + 3];
        assert!(grey[0].abs_diff(grey[1]) <= 2 && grey[1].abs_diff(grey[2]) <= 2);
        assert!(grey[0] > 40, "{grey:?}");
        // The scene's own look is never written to.
        assert_eq!(scene.look.params.transforms[0].scale, 1.0);

        // The movie has the same pixels, in order, across all of it.
        let out = dir.join("looks.mkv");
        export_movie(
            &MovieRequest {
                scene: scene.clone(),
                path: out.clone(),
                preset: MoviePreset::Lossless,
                extent: EXTENT,
                range: (0, 45),
            },
            &AtomicU64::new(0),
            &AtomicBool::new(false),
        )
        .unwrap();
        let mut reader = SourceFrameReader::default();
        for frame in [44_u64, 7, 9, 10, 12, 13, 42] {
            let preview = renderer.render(&scene, frame).unwrap().to_vec();
            let time = MediaTime::new(frame as i64, 30).unwrap();
            let decoded = reader.frame_at(&out, time, time).unwrap();
            for (exported, previewed) in decoded
                .pixels
                .data
                .chunks_exact(4)
                .zip(preview.chunks_exact(4))
            {
                assert_eq!(exported[..3], previewed[..3], "frame {frame}");
            }
        }
        // Media that turns out shorter stops the export with the reason.
        scene.sequence.clips[1].source_in = 1;
        let error = scene.check(0, 45).unwrap_err();
        assert!(error.contains("before the file starts"), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The mix the compositor's shader is meant to compute, on the CPU.
    fn reference(from: f32, to: f32, share: f32) -> u8 {
        let light = |level: f32| {
            if level <= 0.04045 {
                level / 12.92
            } else {
                ((level + 0.055) / 1.055).powf(2.4)
            }
        };
        let mixed = light(from / 255.0) * (1.0 - share) + light(to / 255.0) * share;
        let encoded = if mixed <= 0.003_130_8 {
            mixed * 12.92
        } else {
            1.055 * mixed.powf(1.0 / 2.4) - 0.055
        };
        (encoded * 255.0).round() as u8
    }

    #[test]
    fn mixing_is_exact_in_linear_light_and_every_shape_runs_edge_to_edge() {
        let Some(mut renderer) = renderer() else {
            return;
        };
        let flat = |level: u8| {
            VideoFramePayload::Rgba8(virtual_media::RgbaFrame {
                extent: EXTENT,
                data: [level, level, level, 255].repeat(64 * 48).into(),
            })
        };
        let packages = std::array::from_fn(|_| DeckPackageSlot::default());
        let params = MixerParams {
            levels: [1.0, 0.0, 0.0, 0.0],
            output_aspect: 64.0 / 48.0,
            ..Default::default()
        };
        let clips = [clip(1, 0, 1, 0, 40, 0), clip(2, 0, 2, 40, 40, 0)];
        let sequence = ShowSequence::default();
        let show = |renderer: &mut SequenceRenderer, kind, duration, frame, levels: [u8; 2]| {
            for (picture, level) in levels.into_iter().enumerate() {
                renderer
                    .compositor
                    .upload_picture(&renderer.device, &renderer.queue, 0, picture, &flat(level))
                    .unwrap();
            }
            let transition = Transition {
                from: &clips[0],
                to: &clips[1],
                kind,
                curve: CurveType::Linear,
                start: 0,
                cut: duration / 2,
                end: duration,
            };
            let crossing =
                crate::sequence_look::crossing(&params, 0, &sequence, &transition, frame, [0, 1]);
            renderer.compose(params, &packages, &[crossing]).unwrap();
            (renderer.pixels.clone(), transition.amount(frame))
        };
        // A mix of a level with itself is that level, and unequal levels mix
        // as light does.
        for (from, to) in [(0, 0), (1, 1), (77, 77), (255, 255), (0, 255), (200, 30)] {
            let (pixels, share) = show(&mut renderer, TransitionKind::Dissolve, 9, 2, [from, to]);
            let want = reference(f32::from(from), f32::from(to), share);
            for pixel in pixels.chunks_exact(4) {
                assert!(
                    pixel[0].abs_diff(want) <= 1,
                    "{from} to {to}: {pixel:?} {want}"
                );
                assert_eq!(pixel[3], 255);
            }
        }
        // White over black: the lit share of the frame grows from the right
        // side, and no gap or ghost shows between two pushed pictures.
        for (kind, lit, dark) in [
            (TransitionKind::WipeRight, (2, 24), (61, 24)),
            (TransitionKind::WipeLeft, (61, 24), (2, 24)),
            (TransitionKind::WipeDown, (32, 2), (32, 45)),
            (TransitionKind::WipeUp, (32, 45), (32, 2)),
            (TransitionKind::PushRight, (2, 24), (61, 24)),
            (TransitionKind::PushLeft, (61, 24), (2, 24)),
            (TransitionKind::PushDown, (32, 2), (32, 45)),
            (TransitionKind::PushUp, (32, 45), (32, 2)),
        ] {
            let (pixels, _) = show(&mut renderer, kind, 9, 4, [40, 255]);
            let at = |(x, y): (usize, usize)| pixels[(y * 64 + x) * 4];
            assert_eq!((at(lit), at(dark)), (255, 40), "{kind:?}");
            assert!(
                pixels.chunks_exact(4).all(|pixel| pixel[0] >= 39),
                "{kind:?}"
            );
        }
        // A push moves the picture itself, a wipe only uncovers it.
        let halves: Vec<u8> = (0..48 * 64)
            .flat_map(|index| {
                let level = if index % 64 < 32 { 90 } else { 180 };
                [level, level, level, 255]
            })
            .collect();
        renderer
            .compositor
            .upload_picture(
                &renderer.device,
                &renderer.queue,
                0,
                0,
                &VideoFramePayload::Rgba8(virtual_media::RgbaFrame {
                    extent: EXTENT,
                    data: halves.into(),
                }),
            )
            .unwrap();
        for (kind, want) in [
            (TransitionKind::WipeRight, 180),
            (TransitionKind::PushRight, 90),
        ] {
            let transition = Transition {
                from: &clips[0],
                to: &clips[1],
                kind,
                curve: CurveType::Linear,
                start: 0,
                cut: 2,
                end: 3,
            };
            // A quarter of the way: the left half now ends at 48 of 64.
            let crossing =
                crate::sequence_look::crossing(&params, 0, &sequence, &transition, 0, [0, 1]);
            renderer.compose(params, &packages, &[crossing]).unwrap();
            assert_eq!(renderer.pixels[(24 * 64 + 40) * 4], want, "{kind:?}");
        }
    }

    /// `cargo test --release -p virtual-app crossing_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement, not a check"]
    fn crossing_cost() {
        for extent in [[1920, 1080], [3840, 2160]] {
            let mut renderer = SequenceRenderer::new(extent, &[]).unwrap();
            let picture = VideoFramePayload::Rgba8(virtual_media::RgbaFrame {
                extent,
                data: [90, 120, 40, 255]
                    .repeat((extent[0] * extent[1]) as usize)
                    .into(),
            });
            let params = MixerParams {
                levels: [1.0; 4],
                ..Default::default()
            };
            for deck in 0..4 {
                for slot in 0..2 {
                    renderer
                        .compositor
                        .upload_picture(&renderer.device, &renderer.queue, deck, slot, &picture)
                        .unwrap();
                }
            }
            let view = renderer.target.create_view(&Default::default());
            let packages = std::array::from_fn(|_| DeckPackageSlot::default());
            let clips = [clip(1, 0, 1, 0, 40, 0), clip(2, 0, 2, 40, 40, 0)];
            let transition = Transition {
                from: &clips[0],
                to: &clips[1],
                kind: TransitionKind::Dissolve,
                curve: CurveType::Linear,
                start: 30,
                cut: 40,
                end: 50,
            };
            for count in 0..=3 {
                let crossings: Vec<_> = (0..count)
                    .map(|deck| {
                        let sequence = ShowSequence::default();
                        crate::sequence_look::crossing(
                            &params,
                            deck,
                            &sequence,
                            &transition,
                            40,
                            [0, 1],
                        )
                    })
                    .collect();
                let mut run = |frames: u32| {
                    let started = Instant::now();
                    for _ in 0..frames {
                        renderer.compositor.draw_crossings(
                            &renderer.device,
                            &renderer.queue,
                            &view,
                            params,
                            &packages,
                            &crossings,
                        );
                        renderer
                            .device
                            .poll(wgpu::PollType::Wait {
                                submission_index: None,
                                timeout: None,
                            })
                            .unwrap();
                    }
                    started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames)
                };
                run(20);
                println!("{extent:?} {count} crossing: {:.2} ms", run(120));
            }
        }
    }

    #[test]
    fn exported_movie_matches_the_preview_frame_for_frame_and_sample_for_sample() {
        let Some(mut renderer) = renderer() else {
            return;
        };
        let dir = scratch("export");
        let mut scene = scene(&dir);
        // Sound: a ramp that says its own time, cut at frame 10 like the picture.
        let wav = dir.join("ramp.wav");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg("aevalsrc=exprs=mod(t\\,1)|0.25:sample_rate=48000:duration=3")
            .args(["-c:a", "pcm_f32le"])
            .arg(&wav)
            .status()
            .expect("FFmpeg CLI is a build prerequisite");
        assert!(status.success());
        Arc::make_mut(&mut scene.media).insert(3, (wav, None));
        scene
            .sequence
            .clips
            .push(clip(7, AUDIO_TRACK_BASE, 3, 0, 10, 15));
        scene
            .sequence
            .clips
            .push(clip(8, AUDIO_TRACK_BASE, 3, 10, 35, 3));
        let export = |path: &std::path::Path, range, cancel: bool| {
            let progress = AtomicU64::new(0);
            let result = export_movie(
                &MovieRequest {
                    scene: scene.clone(),
                    path: path.to_path_buf(),
                    preset: MoviePreset::Lossless,
                    extent: EXTENT,
                    range,
                },
                &progress,
                &AtomicBool::new(cancel),
            );
            (result, progress.load(Ordering::Relaxed))
        };
        let out = dir.join("show.mkv");
        let (result, done) = export(&out, (0, 45), false);
        assert!(result.unwrap().contains("45 frame(s) · with audio"));
        assert_eq!(done, 45);
        // Duration: 45 frames of picture and exactly as much sound.
        let probed = virtual_media::probe_movie(&out).unwrap();
        assert!((probed.duration.unwrap().as_seconds() - 1.5).abs() < 0.002);
        assert_eq!(probed.visible_extent, EXTENT);
        // Every exported frame is the frame the isolated preview renders.
        let mut reader = SourceFrameReader::default();
        for frame in 0..45_u64 {
            let preview = renderer.render(&scene, frame).unwrap().to_vec();
            let time = MediaTime::new(frame as i64, 30).unwrap();
            let decoded = reader.frame_at(&out, time, time).unwrap();
            for (index, (exported, previewed)) in decoded
                .pixels
                .data
                .chunks_exact(4)
                .zip(preview.chunks_exact(4))
                .enumerate()
            {
                assert_eq!(
                    exported[..3],
                    previewed[..3],
                    "frame {frame} pixel {index} differs from the preview"
                );
            }
        }
        // Sound: the cut at frame 10 lands on its exact sample.
        let mut audio = virtual_media::AudioFileDecoder::open(&out, 48_000).unwrap();
        let mut block = vec![0.0; 72_000 * 2];
        audio.read(0, &mut block).unwrap();
        let ramp = |source: i64| source.rem_euclid(48_000) as f32 / 48_000.0;
        for (sample, source) in [
            (0_i64, 24_000_i64),
            (15_999, 39_999),
            (16_000, 4_800),
            (16_001, 4_801),
            (71_999, 60_799),
        ] {
            let got = block[sample as usize * 2];
            assert!(
                (got - ramp(source)).abs() < 2.0 / 32_767.0,
                "audio sample {sample} is {got}, not source sample {source}"
            );
        }
        // The same export again is the same file, byte for byte.
        let again = dir.join("again.mkv");
        export(&again, (0, 45), false).0.unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&again).unwrap());
        // A sub-range starts on its own first frame and first sample.
        let part = dir.join("part.mkv");
        let (result, done) = export(&part, (10, 22), false);
        result.unwrap();
        assert_eq!(done, 12);
        let first = reader
            .frame_at(&part, MediaTime::ZERO, MediaTime::ZERO)
            .unwrap()
            .pixels
            .data[..3]
            .to_vec();
        assert_eq!(first, renderer.render(&scene, 10).unwrap()[..3]);
        let mut audio = virtual_media::AudioFileDecoder::open(&part, 48_000).unwrap();
        audio.read(0, &mut block[..64]).unwrap();
        assert!((block[0] - ramp(4_800)).abs() < 2.0 / 32_767.0);
        // Cancelled before the first frame: an error, and no file at all.
        let cancelled = dir.join("cancelled.mkv");
        let (result, done) = export(&cancelled, (0, 45), true);
        assert!(result.unwrap_err().contains("cancelled"));
        assert_eq!(done, 0);
        // An empty range and a folder that does not exist fail cleanly too.
        assert!(export(&cancelled, (9, 9), false).0.is_err());
        assert!(
            export(&dir.join("nowhere").join("x.mkv"), (0, 5), false)
                .0
                .is_err()
        );
        // Missing media stops the export before anything is written.
        Arc::make_mut(&mut scene.media).get_mut(&1).unwrap().0 = dir.join("gone.mkv");
        let (result, _) = {
            let progress = AtomicU64::new(0);
            (
                export_movie(
                    &MovieRequest {
                        scene: scene.clone(),
                        path: cancelled.clone(),
                        preset: MoviePreset::Lossless,
                        extent: EXTENT,
                        range: (0, 45),
                    },
                    &progress,
                    &AtomicBool::new(false),
                ),
                0,
            )
        };
        assert!(result.is_err());
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("cancelled") || name.contains("partial"))
            .collect();
        assert!(left.is_empty(), "left behind: {left:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn job_reports_progress_and_can_be_cancelled_and_preview_serves_the_newest_frame() {
        if renderer().is_none() {
            return;
        }
        let dir = scratch("job");
        let scene = scene(&dir);
        let out = dir.join("job.mkv");
        let job = MovieJob::start(MovieRequest {
            scene: scene.clone(),
            path: out.clone(),
            preset: MoviePreset::Lossless,
            extent: EXTENT,
            range: (0, 45),
        });
        assert_eq!(job.total, 45);
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = loop {
            assert!(Instant::now() < deadline, "export job timed out");
            if let Some(result) = job.poll() {
                break result;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        result.unwrap();
        assert_eq!(job.done(), 45);
        assert!(out.is_file());
        // A cancelled job ends with an error and leaves the old file alone.
        let before = std::fs::read(&out).unwrap();
        let job = MovieJob::start(MovieRequest {
            scene: scene.clone(),
            path: out.clone(),
            preset: MoviePreset::Lossless,
            extent: EXTENT,
            range: (0, 45),
        });
        job.cancel();
        let result = loop {
            assert!(Instant::now() < deadline, "cancelled job timed out");
            if let Some(result) = job.poll() {
                break result;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        // It may have finished first; either way the file is whole.
        if result.is_err() {
            assert!(job.done() < 45);
        }
        assert_eq!(std::fs::read(&out).unwrap().len(), before.len());
        // The preview worker renders at preview size and answers with the token.
        assert_eq!(preview_extent([1920, 1080]), [640, 360]);
        assert_eq!(preview_extent([1080, 1920]), [360, 640]);
        assert_eq!(preview_extent([64, 48]), [64, 48]);
        let worker = PreviewWorker::new();
        let scene = Arc::new(scene);
        let request = |frame, token| {
            worker.submit(PreviewRequest {
                scene: Arc::clone(&scene),
                frame,
                aspect: EXTENT,
                token,
            });
            loop {
                assert!(Instant::now() < deadline, "preview timed out");
                match worker.try_recv() {
                    Ok(frame) if frame.token == token => break frame,
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(2)),
                    Err(TryRecvError::Disconnected) => panic!("preview worker stopped"),
                }
            }
        };
        let centre = ((24 * 64 + 32) * 4) as usize;
        for (token, frame) in [(1, 12_u64), (2, 31), (3, 5)] {
            let preview = request(frame, token);
            assert_eq!(preview.extent, EXTENT);
            let (source, tag) = expected(frame).unwrap();
            near(
                &preview.result.unwrap()[centre..],
                colour(source, tag),
                "preview",
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nested_sequences_show_the_frames_inside_them_at_their_own_rate() {
        let Some(mut renderer) = renderer() else {
            return;
        };
        let dir = scratch("nested");
        let inner = scene(&dir);
        let centre = ((24 * 64 + 32) * 4) as usize;
        // The inner sequence, from its frame 5, over a clip of the outer one
        // that shows where the inner one is empty.
        let mut nest = clip(1, 1, 0, 10, 45, 5);
        nest.kind = ClipKind::Sequence(7);
        let mut scene = inner.clone();
        scene.sequence = ShowSequence {
            clips: vec![nest, clip(2, 0, 1, 40, 10, 0)],
            ..Default::default()
        };
        let mut child = inner.sequence.clone();
        child.id = 7;
        scene.others = Arc::new(vec![child.clone()]);
        scene.check(0, 55).unwrap();
        for frame in [10, 14, 16, 30, 41, 46, 47, 12, 53] {
            let pixels = renderer.render(&scene, frame).unwrap();
            let inside = frame - 10 + 5;
            let want = expected(inside)
                .or((40..50).contains(&frame).then(|| (frame - 40, 64)))
                .map_or([0, 0, 0, 255], |(source, tag)| colour(source, tag));
            near(&pixels[centre..], want, &format!("frame {frame}"));
        }
        // An edit inside shows at once, and the look of the outer clip
        // applies around the whole of it.
        child.clips[0].source_in = 12;
        child.clips.pop();
        scene.others = Arc::new(vec![child.clone()]);
        near(
            &renderer.render(&scene, 11).unwrap()[centre..],
            colour(18, 64),
            "edited inside",
        );
        scene.sequence.clips[0].look.set(LookParam::Opacity, 0, 0.0);
        near(
            &renderer.render(&scene, 11).unwrap()[centre..],
            [0, 0, 0, 255],
            "faded out as one",
        );
        scene.sequence.clips[0].look = Default::default();
        // At another rate it runs by time, not by frame number.
        let mut slow = child.clone();
        slow.fps = 60;
        slow.clips = vec![clip(1, 0, 1, 0, 40, 0)];
        scene.others = Arc::new(vec![slow]);
        scene.sequence.clips[0].source_in = 0;
        // Outer frame 12 is a fifteenth of a second in: inner frame 4, which
        // is source frame 2 of a 30 fps file.
        near(
            &renderer.render(&scene, 12).unwrap()[centre..],
            colour(2, 64),
            "60 inside 30",
        );
        // What is wrong inside is reported from outside, with both names.
        let mut broken = child.clone();
        broken.name = "Opener".into();
        broken.clips[1].source_in = 29;
        scene.others = Arc::new(vec![broken]);
        let error = scene.check(0, 55).unwrap_err();
        assert!(
            error.contains("Opener") && error.contains("shorter"),
            "{error}"
        );
        scene.others = Default::default();
        assert!(scene.check(0, 55).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_adjustment_layer_treats_the_tracks_beneath_it_and_only_them() {
        let Some(mut renderer) = renderer() else {
            return;
        };
        let dir = scratch("adjust");
        let mut scene = scene(&dir);
        let pixel = |x: usize, y: usize| (y * 64 + x) * 4;
        let mut layer = clip(9, 1, 0, 5, 10, 0);
        layer.kind = ClipKind::Adjustment;
        layer.look.set(LookParam::Saturation, 0, 0.0);
        scene.sequence.clips.push(layer);
        scene.check(0, 45).unwrap();
        let plain = renderer.render(&scene, 4).unwrap()[pixel(32, 24)..][..3].to_vec();
        near(&plain, colour(9, 64), "before it starts");
        let grey = renderer.render(&scene, 7).unwrap()[pixel(32, 24)..][..3].to_vec();
        assert!(
            grey.iter().all(|c| c.abs_diff(grey[0]) <= 2) && grey[0] > 60,
            "{grey:?} is not grey"
        );
        // Its fade is how strongly it acts, and its place is where.
        let layer = scene.sequence.clips.last_mut().unwrap();
        layer.look.set(LookParam::CropLeft, 0, 0.5);
        let pixels = renderer.render(&scene, 7).unwrap();
        near(&pixels[pixel(8, 24)..], colour(12, 64), "outside the area");
        let inside = &pixels[pixel(56, 24)..][..3];
        assert!(inside.iter().all(|c| c.abs_diff(inside[0]) <= 2));
        let layer = scene.sequence.clips.last_mut().unwrap();
        layer.look.set(LookParam::Opacity, 0, 0.0);
        near(
            &renderer.render(&scene, 7).unwrap()[pixel(56, 24)..],
            colour(12, 64),
            "at no strength",
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_nested_sequence_and_an_adjustment_layer_are_in_the_movie_with_their_sound() {
        let Some(mut renderer) = renderer() else {
            return;
        };
        let dir = scratch("nested-export");
        let inner = scene(&dir);
        let wav = dir.join("ramp.wav");
        let ffmpeg = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi"])
            .args(["-i", "aevalsrc=exprs=t/4|0.25:sample_rate=48000:duration=3"])
            .args(["-c:a", "pcm_f32le"])
            .arg(&wav)
            .status()
            .expect("FFmpeg CLI is a build prerequisite");
        assert!(ffmpeg.success());
        let mut scene = inner.clone();
        Arc::make_mut(&mut scene.media).insert(3, (wav, None));
        let mut child = inner.sequence.clone();
        child.id = 7;
        // Sound inside starts at its own frame 5, six frames into the file.
        child.clips.push(clip(8, AUDIO_TRACK_BASE, 3, 5, 30, 6));
        let mut nest = clip(1, 0, 0, 4, 20, 0);
        nest.kind = ClipKind::Sequence(7);
        // The nested sequence is heard through its clip on an audio track.
        let mut sound = clip(3, AUDIO_TRACK_BASE, 0, 4, 20, 0);
        sound.kind = ClipKind::Sequence(7);
        let mut layer = clip(2, 1, 0, 12, 12, 0);
        layer.kind = ClipKind::Adjustment;
        layer.look.set(LookParam::Saturation, 0, 0.0);
        scene.sequence = ShowSequence {
            clips: vec![nest, layer, sound],
            ..Default::default()
        };
        scene.others = Arc::new(vec![child]);
        let out = dir.join("show.mkv");
        let report = export_movie(
            &MovieRequest {
                scene: scene.clone(),
                path: out.clone(),
                preset: MoviePreset::Lossless,
                extent: EXTENT,
                range: (0, 24),
            },
            &AtomicU64::new(0),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(report.contains("24 frame(s) · with audio"), "{report}");
        let mut reader = SourceFrameReader::default();
        for frame in 0..24_u64 {
            let preview = renderer.render(&scene, frame).unwrap().to_vec();
            let time = MediaTime::new(frame as i64, 30).unwrap();
            let decoded = reader.frame_at(&out, time, time).unwrap();
            let same = decoded
                .pixels
                .data
                .chunks_exact(4)
                .zip(preview.chunks_exact(4))
                .all(|(exported, previewed)| exported[..3] == previewed[..3]);
            assert!(same, "frame {frame} differs from the preview");
        }
        // Outer frame 9 is inner frame 5, so sound starts at sample 14 400.
        let mut audio = virtual_media::AudioFileDecoder::open(&out, 48_000).unwrap();
        let mut block = vec![0.0; 38_400 * 2];
        audio.read(0, &mut block).unwrap();
        assert_eq!(block[14_399 * 2], 0.0);
        for sample in [14_400_usize, 14_401, 38_399] {
            let source = (sample - 14_400 + 9_600) as f32;
            let want = source / 48_000.0 / 4.0;
            let got = block[sample * 2];
            assert!(
                (got - want).abs() < 1.0e-4,
                "sample {sample}: {got}, not {want}"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
