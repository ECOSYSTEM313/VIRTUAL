//! Bounded decoder actor used by each active mixer deck.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use virtual_core::MediaTime;
use virtual_generate::{
    AudioBands, Generator, GeneratorInput, GeneratorSettings, GeneratorStats, SCOPE_POINTS,
    SPECTRUM_BINS,
};
use virtual_hap::Decoder as HapDecoder;

use crate::capture_interrupt::CaptureCancellation;
use crate::painter::{GeneratorPainter, PainterFactory, TextureFrame};

use crate::{
    AudvisStreamReceiver, AudvisStreamStats, CameraConfig, DecodePath, FfmpegVideoDecoder,
    FrameBufferPool, FramePoolStats, HapDemuxer, RgbaFrame, ScheduledFrame, VideoFramePayload,
};

#[derive(Debug)]
enum DecoderCommand {
    Load {
        path: PathBuf,
        decode_path: DecodePath,
        generation: u64,
        start_at: Option<MediaTime>,
        seek_to: Option<MediaTime>,
    },
    Camera {
        cancellation: CaptureCancellation,
        config: CameraConfig,
        generation: u64,
    },
    AudvisStream {
        port: u16,
        generation: u64,
        stats: Arc<Mutex<AudvisStreamStats>>,
    },
    Generator {
        settings: GeneratorSettings,
        generation: u64,
        link: Arc<GeneratorLink>,
    },
    GeneratorSettings(GeneratorSettings),
    Stop,
    Shutdown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DecoderEvent {
    Loaded {
        generation: u64,
    },
    Ended {
        generation: u64,
    },
    Error {
        generation: u64,
        message: String,
    },
    /// The generator could not be drawn on the graphics card. It goes on, on
    /// the processor.
    PainterFailed {
        generation: u64,
        message: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecoderFailureInjection {
    after_decoded_frames: u64,
    message: String,
}

impl DecoderFailureInjection {
    pub fn after_frames(after_decoded_frames: u64, message: impl Into<String>) -> Self {
        Self {
            after_decoded_frames,
            message: message.into(),
        }
    }
}

struct ArmedDecoderFailure {
    injection: DecoderFailureInjection,
    generation: Option<u64>,
    decoded_frames: u64,
}

impl ArmedDecoderFailure {
    fn new(injection: DecoderFailureInjection) -> Self {
        Self {
            injection,
            generation: None,
            decoded_frames: 0,
        }
    }

    fn arm(&mut self, generation: u64) {
        if self.generation.is_none() {
            self.generation = Some(generation);
        }
    }

    fn record_frame(&mut self, generation: u64) {
        if self.generation == Some(generation) {
            self.decoded_frames = self.decoded_frames.saturating_add(1);
        }
    }

    fn message_if_due(&self, generation: u64) -> Option<String> {
        (self.generation == Some(generation)
            && self.decoded_frames >= self.injection.after_decoded_frames)
            .then(|| self.injection.message.clone())
    }
}

/// Lock-free exchange between the render thread and a generator session:
/// live sound and tempo in, last-frame statistics out. Neither side waits,
/// so a frame may mix two neighbouring moments of sound, which nobody sees.
struct GeneratorLink {
    factory: Mutex<Option<PainterFactory>>,
    /// Counts changes of `factory`, so the worker need not lock to look.
    factory_version: AtomicU32,
    /// Whether frames are wanted in memory as well.
    in_memory: AtomicBool,
    bands: [AtomicU32; 3],
    spectrum: [AtomicU32; SPECTRUM_BINS],
    scope: [AtomicU32; SCOPE_POINTS],
    bpm: AtomicU32,
    beat: AtomicU64,
    grid: AtomicU32,
    segments: AtomicU32,
    drawn: AtomicU32,
    depths: AtomicU32,
    flags: AtomicU32,
    generate_micros: AtomicU32,
    render_micros: AtomicU32,
}

impl Default for GeneratorLink {
    fn default() -> Self {
        let link = Self {
            factory: Mutex::default(),
            factory_version: AtomicU32::default(),
            in_memory: AtomicBool::default(),
            bands: Default::default(),
            spectrum: std::array::from_fn(|_| AtomicU32::default()),
            scope: std::array::from_fn(|_| AtomicU32::default()),
            bpm: AtomicU32::default(),
            beat: AtomicU64::default(),
            grid: AtomicU32::default(),
            segments: AtomicU32::default(),
            drawn: AtomicU32::default(),
            depths: AtomicU32::default(),
            flags: AtomicU32::default(),
            generate_micros: AtomicU32::default(),
            render_micros: AtomicU32::default(),
        };
        link.set_input(&GeneratorInput::default());
        link
    }
}

impl std::fmt::Debug for GeneratorLink {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GeneratorLink")
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

impl GeneratorLink {
    fn set_input(&self, input: &GeneratorInput) {
        let store = |slots: &[AtomicU32], values: &[f32]| {
            for (slot, value) in slots.iter().zip(values) {
                slot.store(value.to_bits(), Ordering::Relaxed);
            }
        };
        let AudioBands { bass, mid, high } = input.bands;
        store(&self.bands, &[bass, mid, high]);
        store(&self.spectrum, &input.spectrum);
        store(&self.scope, &input.scope);
        self.bpm.store(input.bpm.to_bits(), Ordering::Relaxed);
        self.beat.store(input.beat.to_bits(), Ordering::Relaxed);
    }

    fn input(&self) -> GeneratorInput {
        let load = |slot: &AtomicU32| f32::from_bits(slot.load(Ordering::Relaxed));
        GeneratorInput {
            bands: AudioBands {
                bass: load(&self.bands[0]),
                mid: load(&self.bands[1]),
                high: load(&self.bands[2]),
            },
            spectrum: std::array::from_fn(|index| load(&self.spectrum[index])),
            scope: std::array::from_fn(|index| load(&self.scope[index])),
            beat: f64::from_bits(self.beat.load(Ordering::Relaxed)),
            bpm: load(&self.bpm),
        }
    }

    fn publish(&self, stats: GeneratorStats) {
        self.segments.store(stats.segments, Ordering::Relaxed);
        self.drawn.store(stats.drawn, Ordering::Relaxed);
        self.depths.store(
            (stats.requested_depth.min(0xFFFF) << 16) | stats.depth.min(0xFFFF),
            Ordering::Relaxed,
        );
        self.flags.store(
            u32::from(stats.truncated)
                | (u32::from(stats.planar) << 1)
                | (u32::from(stats.graphics_card) << 2),
            Ordering::Relaxed,
        );
        self.generate_micros
            .store(stats.generate_micros, Ordering::Relaxed);
        self.render_micros
            .store(stats.render_micros, Ordering::Relaxed);
        self.grid.store(
            u32::from(stats.grid[0]) << 16 | u32::from(stats.grid[1]),
            Ordering::Relaxed,
        );
    }

    fn stats(&self) -> GeneratorStats {
        let depths = self.depths.load(Ordering::Relaxed);
        let flags = self.flags.load(Ordering::Relaxed);
        GeneratorStats {
            segments: self.segments.load(Ordering::Relaxed),
            drawn: self.drawn.load(Ordering::Relaxed),
            requested_depth: depths >> 16,
            depth: depths & 0xFFFF,
            truncated: flags & 1 != 0,
            planar: flags & 2 != 0,
            graphics_card: flags & 4 != 0,
            generate_micros: self.generate_micros.load(Ordering::Relaxed),
            render_micros: self.render_micros.load(Ordering::Relaxed),
            grid: [
                (self.grid.load(Ordering::Relaxed) >> 16) as u16,
                self.grid.load(Ordering::Relaxed) as u16,
            ],
        }
    }
}

pub struct DeckDecoder {
    capture_cancellation: CaptureCancellation,
    generator_link: Arc<GeneratorLink>,
    commands: mpsc::Sender<DecoderCommand>,
    frames: Receiver<ScheduledFrame<VideoFramePayload>>,
    events: Receiver<DecoderEvent>,
    frame_pool: FrameBufferPool,
    audvis_stream_stats: Arc<Mutex<AudvisStreamStats>>,
    worker: Option<JoinHandle<()>>,
}

impl DeckDecoder {
    pub fn spawn(frame_capacity: usize) -> Self {
        Self::spawn_internal(frame_capacity, None)
    }

    /// Creates a worker with a deterministic, one-shot decode failure.
    ///
    /// This is intended for failure-recovery and soak tests. The fault arms
    /// against the first successfully opened generation and is consumed once
    /// its decoded-frame threshold is reached.
    pub fn spawn_with_failure(frame_capacity: usize, failure: DecoderFailureInjection) -> Self {
        Self::spawn_internal(frame_capacity, Some(failure))
    }

    fn spawn_internal(frame_capacity: usize, failure: Option<DecoderFailureInjection>) -> Self {
        let (commands_tx, commands_rx) = mpsc::channel();
        let (frames_tx, frames_rx) = mpsc::sync_channel(frame_capacity.max(1));
        let (events_tx, events_rx) = mpsc::channel();
        let frame_pool = FrameBufferPool::new(frame_capacity.saturating_add(4));
        let worker_pool = frame_pool.clone();
        let worker = thread::Builder::new()
            .name("virtual-deck-decoder".to_owned())
            .spawn(move || {
                decoder_loop(
                    commands_rx,
                    frames_tx,
                    events_tx,
                    worker_pool,
                    failure.map(ArmedDecoderFailure::new),
                )
            })
            .expect("spawn deck decoder");
        Self {
            capture_cancellation: CaptureCancellation::default(),
            generator_link: Arc::default(),
            commands: commands_tx,
            frames: frames_rx,
            events: events_rx,
            frame_pool,
            audvis_stream_stats: Arc::new(Mutex::new(AudvisStreamStats::default())),
            worker: Some(worker),
        }
    }

    pub fn load(&self, path: PathBuf, decode_path: DecodePath, generation: u64) {
        self.load_at(path, decode_path, generation, None);
    }

    /// Reopens the source and discards decoded frames before `start_at`.
    ///
    /// Reopening is intentionally performed on the worker. It provides a
    /// codec-independent seek path while container-specific random access is
    /// introduced, without ever blocking the render thread.
    pub fn load_at(
        &self,
        path: PathBuf,
        decode_path: DecodePath,
        generation: u64,
        start_at: Option<MediaTime>,
    ) {
        self.load_indexed(path, decode_path, generation, start_at, None);
    }

    pub fn load_indexed(
        &self,
        path: PathBuf,
        decode_path: DecodePath,
        generation: u64,
        start_at: Option<MediaTime>,
        seek_to: Option<MediaTime>,
    ) {
        let _ = self.capture_cancellation.next();
        let _ = self.commands.send(DecoderCommand::Load {
            path,
            decode_path,
            generation,
            start_at,
            seek_to,
        });
    }

    pub fn stop(&self) {
        let _ = self.capture_cancellation.next();
        let _ = self.commands.send(DecoderCommand::Stop);
    }

    pub fn connect_camera(&self, config: CameraConfig, generation: u64) {
        let cancellation = self.capture_cancellation.next();
        let _ = self.commands.send(DecoderCommand::Camera {
            config,
            generation,
            cancellation,
        });
    }

    pub fn connect_audvis_stream(&self, port: u16, generation: u64) {
        let _ = self.capture_cancellation.next();
        if let Ok(mut stats) = self.audvis_stream_stats.lock() {
            *stats = AudvisStreamStats::default();
        }
        let _ = self.commands.send(DecoderCommand::AudvisStream {
            port,
            generation,
            stats: self.audvis_stream_stats.clone(),
        });
    }

    pub fn audvis_stream_stats(&self) -> AudvisStreamStats {
        self.audvis_stream_stats
            .lock()
            .map_or_else(|_| AudvisStreamStats::default(), |stats| *stats)
    }

    /// Starts a procedural source. Frames are rendered on this deck's worker
    /// at the settings' frame rate and dropped, like camera frames, when the
    /// render loop falls behind.
    pub fn connect_generator(&self, settings: GeneratorSettings, generation: u64) {
        let _ = self.capture_cancellation.next();
        self.generator_link.publish(GeneratorStats::default());
        let _ = self.commands.send(DecoderCommand::Generator {
            settings,
            generation,
            link: self.generator_link.clone(),
        });
    }

    /// Applies live setting changes without restarting the generator, so
    /// rotation, growth and trails continue smoothly.
    pub fn update_generator(&self, settings: GeneratorSettings) {
        let _ = self
            .commands
            .send(DecoderCommand::GeneratorSettings(settings));
    }

    pub fn set_generator_input(&self, input: &GeneratorInput) {
        self.generator_link.set_input(input);
    }

    /// Has generators drawn by painters from `factory`, or on the processor
    /// without one. Takes effect at once and lasts for later generators. If
    /// the painter fails, the deck falls back to the processor until this is
    /// called again.
    pub fn set_generator_painter(&self, factory: Option<PainterFactory>) {
        *self
            .generator_link
            .factory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = factory;
        self.generator_link
            .factory_version
            .fetch_add(1, Ordering::Release);
    }

    /// While `wanted`, frames drawn elsewhere also carry their pixels.
    pub fn set_generator_in_memory(&self, wanted: bool) {
        self.generator_link
            .in_memory
            .store(wanted, Ordering::Relaxed);
    }

    pub fn generator_stats(&self) -> GeneratorStats {
        self.generator_link.stats()
    }

    pub fn try_frame(&self) -> Result<ScheduledFrame<VideoFramePayload>, TryRecvError> {
        self.frames.try_recv()
    }

    pub fn try_event(&self) -> Result<DecoderEvent, TryRecvError> {
        self.events.try_recv()
    }

    pub fn recv_frame_timeout(
        &self,
        timeout: Duration,
    ) -> Result<ScheduledFrame<VideoFramePayload>, mpsc::RecvTimeoutError> {
        self.frames.recv_timeout(timeout)
    }

    pub fn recv_event_timeout(
        &self,
        timeout: Duration,
    ) -> Result<DecoderEvent, mpsc::RecvTimeoutError> {
        self.events.recv_timeout(timeout)
    }

    pub fn frame_pool_stats(&self) -> FramePoolStats {
        self.frame_pool.stats()
    }
}

impl Drop for DeckDecoder {
    fn drop(&mut self) {
        let _ = self.capture_cancellation.next();
        let _ = self.commands.send(DecoderCommand::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

enum Session {
    Hap {
        demuxer: HapDemuxer,
        decoder: HapDecoder,
        generation: u64,
        skip_before: Option<MediaTime>,
    },
    Ffmpeg {
        decoder: FfmpegVideoDecoder,
        generation: u64,
        skip_before: Option<MediaTime>,
    },
    Generator {
        generator: Box<Generator>,
        easel: Easel,
        generation: u64,
        sequence: u64,
        /// Seconds of generated time; also the frame PTS.
        clock: f64,
        next_due: Instant,
        pool: FrameBufferPool,
        link: Arc<GeneratorLink>,
    },
    AudvisStream {
        receiver: AudvisStreamReceiver,
        generation: u64,
        pool: FrameBufferPool,
        stats: Arc<Mutex<AudvisStreamStats>>,
    },
}

impl Session {
    fn generation(&self) -> u64 {
        match self {
            Self::Hap { generation, .. }
            | Self::Ffmpeg { generation, .. }
            | Self::Generator { generation, .. }
            | Self::AudvisStream { generation, .. } => *generation,
        }
    }

    fn next_frame(&mut self) -> Result<Option<ScheduledFrame<VideoFramePayload>>, String> {
        match self {
            Self::Hap {
                demuxer,
                decoder,
                generation,
                skip_before,
            } => loop {
                let frame = demuxer
                    .next_scheduled(decoder, *generation)
                    .map_err(|error| error.to_string())?;
                let Some(frame) = frame else {
                    return Ok(None);
                };
                if skip_before.is_some_and(|target| frame.pts < target) {
                    continue;
                }
                *skip_before = None;
                return Ok(Some(ScheduledFrame {
                    pts: frame.pts,
                    duration: frame.duration,
                    generation: frame.generation,
                    sequence: frame.sequence,
                    payload: VideoFramePayload::BlockCompressed(frame.payload),
                }));
            },
            Self::Ffmpeg {
                decoder,
                generation,
                skip_before,
            } => loop {
                let frame = decoder.next_frame().map_err(|error| error.to_string())?;
                let Some(frame) = frame else {
                    return Ok(None);
                };
                if skip_before.is_some_and(|target| frame.pts < target) {
                    continue;
                }
                *skip_before = None;
                return Ok(Some(ScheduledFrame {
                    pts: frame.pts,
                    duration: frame.duration,
                    generation: *generation,
                    sequence: frame.sequence,
                    payload: VideoFramePayload::Rgba8(frame.pixels),
                }));
            },
            Self::Generator {
                generator,
                easel,
                generation,
                sequence,
                clock,
                next_due,
                pool,
                link,
            } => {
                let now = Instant::now();
                if now.saturating_duration_since(*next_due) > Duration::from_millis(250) {
                    // Resynchronise after a stall instead of bursting frames.
                    *next_due = now;
                }
                let interval = 1.0 / f64::from(generator.settings().fps.max(1));
                let payload = easel.draw(generator, *clock, pool, link);
                link.publish(generator.stats());
                let micros = |seconds: f64| (seconds * 1_000_000.0).round() as i64;
                let pts = MediaTime::new(micros(*clock), 1_000_000).map_err(|e| e.to_string())?;
                let frame = ScheduledFrame {
                    pts,
                    duration: MediaTime::new(micros(interval), 1_000_000).ok(),
                    generation: *generation,
                    sequence: *sequence,
                    payload,
                };
                *sequence += 1;
                *clock += interval;
                *next_due += Duration::from_secs_f64(interval);
                Ok(Some(frame))
            }
            Self::AudvisStream {
                receiver,
                generation,
                pool,
                ..
            } => {
                let frame = receiver.poll(pool).map_err(|error| error.to_string())?;
                let Some(frame) = frame else {
                    return Ok(None);
                };
                Ok(Some(ScheduledFrame {
                    pts: frame.pts,
                    duration: None,
                    generation: *generation,
                    sequence: frame.sequence,
                    payload: VideoFramePayload::Rgba8(frame.pixels),
                }))
            }
        }
    }

    fn is_live(&self) -> bool {
        match self {
            Self::Ffmpeg { decoder, .. } => decoder.is_live(),
            Self::Generator { .. } | Self::AudvisStream { .. } => true,
            Self::Hap { .. } => false,
        }
    }

    fn note_drop(&self) {
        if let Self::AudvisStream { stats, .. } = self
            && let Ok(mut stats) = stats.lock()
        {
            stats.dropped_frames = stats.dropped_frames.saturating_add(1);
        }
    }

    /// Time until a paced source's next frame is due, if it is not yet.
    fn until_due(&self) -> Option<Duration> {
        match self {
            Self::Generator { next_due, .. } => {
                let wait = next_due.saturating_duration_since(Instant::now());
                (!wait.is_zero()).then_some(wait)
            }
            Self::Hap { .. } | Self::Ffmpeg { .. } | Self::AudvisStream { .. } => None,
        }
    }
}

/// Where a generator's pictures are drawn: by a painter that was handed in,
/// or by the processor when there is none or it failed.
#[derive(Default)]
struct Easel {
    painter: Option<Box<dyn GeneratorPainter>>,
    /// The factory it came from, as counted by the link.
    version: u32,
    failure: Option<String>,
}

impl Easel {
    fn draw(
        &mut self,
        generator: &mut Generator,
        time: f64,
        pool: &FrameBufferPool,
        link: &GeneratorLink,
    ) -> VideoFramePayload {
        self.follow(generator, link);
        let input = link.input();
        let extent = generator.extent();
        let bytes = extent[0] as usize * extent[1] as usize * 4;
        if let Some(painter) = &mut self.painter {
            let mut pixels = link
                .in_memory
                .load(Ordering::Relaxed)
                .then(|| pool.acquire(bytes));
            let mut texture = Err(String::new());
            let drawn = catch_unwind(AssertUnwindSafe(|| {
                generator.render_with(time, input, |picture| {
                    match painter.paint(picture, pixels.as_deref_mut()) {
                        Ok((handle, painted)) => {
                            texture = Ok(handle);
                            painted
                        }
                        Err(message) => {
                            texture = Err(message);
                            Default::default()
                        }
                    }
                });
            }));
            if drawn.is_err() {
                texture = Err("the graphics driver interface stopped working".to_owned());
            }
            match texture {
                Ok(texture) => {
                    return VideoFramePayload::Texture(TextureFrame {
                        extent,
                        texture,
                        pixels: pixels.map(|data| RgbaFrame { extent, data }),
                    });
                }
                Err(message) => self.fail(message, generator),
            }
        }
        // After a failure this is the same moment again, so nothing moves
        // twice.
        let mut data = pool.acquire(bytes);
        generator.render(time, input, &mut data);
        VideoFramePayload::Rgba8(RgbaFrame { extent, data })
    }

    /// Changes painters when another factory was handed in.
    fn follow(&mut self, generator: &mut Generator, link: &GeneratorLink) {
        let version = link.factory_version.load(Ordering::Acquire);
        if self.version == version {
            return;
        }
        self.version = version;
        let factory = link
            .factory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let had_painter = self.painter.take().is_some();
        let Some(factory) = factory else {
            if had_painter {
                generator.restart_picture();
            }
            return;
        };
        match catch_unwind(AssertUnwindSafe(|| factory())) {
            Ok(Ok(painter)) => {
                self.painter = Some(painter);
                generator.restart_picture();
            }
            Ok(Err(message)) => self.fail(message, generator),
            Err(_) => self.fail("the painter could not be set up".to_owned(), generator),
        }
    }

    fn fail(&mut self, message: String, generator: &mut Generator) {
        self.painter = None;
        self.failure = Some(message);
        generator.restart_picture();
    }
}

fn decoder_loop(
    commands: Receiver<DecoderCommand>,
    frames: SyncSender<ScheduledFrame<VideoFramePayload>>,
    events: mpsc::Sender<DecoderEvent>,
    frame_pool: FrameBufferPool,
    mut failure: Option<ArmedDecoderFailure>,
) {
    let mut session = None;
    let mut pending = None;
    loop {
        match commands.try_recv() {
            Ok(command) => {
                if handle_command(
                    command,
                    &mut session,
                    &mut pending,
                    &events,
                    &frame_pool,
                    &mut failure,
                ) {
                    break;
                }
            }
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }

        // Paced sources wait on the command channel, so setting changes and
        // stops are handled immediately rather than after the next frame.
        if pending.is_none()
            && let Some(wait) = session.as_ref().and_then(Session::until_due)
        {
            match commands.recv_timeout(wait) {
                Ok(command) => {
                    if handle_command(
                        command,
                        &mut session,
                        &mut pending,
                        &events,
                        &frame_pool,
                        &mut failure,
                    ) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            continue;
        }

        if pending.is_none()
            && let Some(active) = session.as_mut()
        {
            let generation = active.generation();
            if let Some(message) = failure
                .as_ref()
                .and_then(|failure| failure.message_if_due(generation))
            {
                failure = None;
                let _ = events.send(DecoderEvent::Error {
                    generation,
                    message,
                });
                session = None;
                continue;
            }
            match active.next_frame() {
                Ok(Some(frame)) => {
                    if let Some(failure) = failure.as_mut() {
                        failure.record_frame(generation);
                    }
                    pending = Some(frame);
                    if let Session::Generator { easel, .. } = active
                        && let Some(message) = easel.failure.take()
                    {
                        let _ = events.send(DecoderEvent::PainterFailed {
                            generation,
                            message,
                        });
                    }
                }
                Ok(None) => {
                    if active.is_live() {
                        // Network and capture sources may not have a frame on
                        // every poll; keep the session alive while reconnecting.
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    let generation = active.generation();
                    let _ = events.send(DecoderEvent::Ended { generation });
                    session = None;
                }
                Err(message) => {
                    let generation = active.generation();
                    let _ = events.send(DecoderEvent::Error {
                        generation,
                        message,
                    });
                    session = None;
                }
            }
        }

        if let Some(frame) = pending.take() {
            match frames.try_send(frame) {
                Ok(()) => {}
                Err(TrySendError::Full(frame)) => {
                    if session.as_ref().is_some_and(Session::is_live) {
                        if let Some(active) = session.as_ref() {
                            active.note_drop();
                        }
                        // Never let a stalled render loop create seconds of
                        // camera latency. Drop capture frames until the
                        // bounded render queue has room again.
                        continue;
                    }
                    pending = Some(frame);
                    match commands.recv_timeout(Duration::from_millis(2)) {
                        Ok(command) => {
                            if handle_command(
                                command,
                                &mut session,
                                &mut pending,
                                &events,
                                &frame_pool,
                                &mut failure,
                            ) {
                                break;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
        } else if session.is_none() {
            match commands.recv() {
                Ok(command) => {
                    if handle_command(
                        command,
                        &mut session,
                        &mut pending,
                        &events,
                        &frame_pool,
                        &mut failure,
                    ) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    }
}

fn handle_command(
    command: DecoderCommand,
    session: &mut Option<Session>,
    pending: &mut Option<ScheduledFrame<VideoFramePayload>>,
    events: &mpsc::Sender<DecoderEvent>,
    frame_pool: &FrameBufferPool,
    failure: &mut Option<ArmedDecoderFailure>,
) -> bool {
    match command {
        DecoderCommand::Load {
            path,
            decode_path,
            generation,
            start_at,
            seek_to,
        } => {
            *pending = None;
            let opened = match decode_path {
                DecodePath::DirectHap => HapDemuxer::open(&path)
                    .map(|demuxer| Session::Hap {
                        demuxer,
                        decoder: HapDecoder::default(),
                        generation,
                        skip_before: start_at,
                    })
                    .map_err(|error| error.to_string()),
                DecodePath::FfmpegVideo => {
                    { FfmpegVideoDecoder::open_at_with_pool(&path, seek_to, frame_pool.clone()) }
                        .map(|decoder| Session::Ffmpeg {
                            decoder,
                            generation,
                            skip_before: start_at,
                        })
                        .map_err(|error| error.to_string())
                }
            };
            match opened {
                Ok(opened) => {
                    if let Some(failure) = failure.as_mut() {
                        failure.arm(generation);
                    }
                    *session = Some(opened);
                    let _ = events.send(DecoderEvent::Loaded { generation });
                }
                Err(message) => {
                    *session = None;
                    let _ = events.send(DecoderEvent::Error {
                        generation,
                        message,
                    });
                }
            }
            false
        }
        DecoderCommand::Camera {
            config,
            generation,
            cancellation,
        } => {
            *pending = None;
            *session = None;
            if cancellation.is_canceled() {
                return false;
            }
            match FfmpegVideoDecoder::open_camera_cancellable(
                &config,
                frame_pool.clone(),
                cancellation,
            ) {
                Ok(decoder) => {
                    if let Some(failure) = failure.as_mut() {
                        failure.arm(generation);
                    }
                    *session = Some(Session::Ffmpeg {
                        decoder,
                        generation,
                        skip_before: None,
                    });
                    let _ = events.send(DecoderEvent::Loaded { generation });
                }
                Err(error) => {
                    *session = None;
                    let _ = events.send(DecoderEvent::Error {
                        generation,
                        message: error.to_string(),
                    });
                }
            }
            false
        }
        DecoderCommand::AudvisStream {
            port,
            generation,
            stats,
        } => {
            *pending = None;
            *session = None;
            match AudvisStreamReceiver::bind(port, stats.clone()) {
                Ok(receiver) => {
                    *session = Some(Session::AudvisStream {
                        receiver,
                        generation,
                        pool: frame_pool.clone(),
                        stats,
                    });
                    let _ = events.send(DecoderEvent::Loaded { generation });
                }
                Err(error) => {
                    let _ = events.send(DecoderEvent::Error {
                        generation,
                        message: format!(
                            "Could not listen for AudVis stream on 127.0.0.1:{port}: {error}"
                        ),
                    });
                }
            }
            false
        }
        DecoderCommand::Generator {
            settings,
            generation,
            link,
        } => {
            *pending = None;
            if let Some(failure) = failure.as_mut() {
                failure.arm(generation);
            }
            *session = Some(Session::Generator {
                generator: Box::new(Generator::new(settings)),
                easel: Easel::default(),
                generation,
                sequence: 0,
                clock: 0.0,
                next_due: Instant::now(),
                pool: frame_pool.clone(),
                link,
            });
            let _ = events.send(DecoderEvent::Loaded { generation });
            false
        }
        DecoderCommand::GeneratorSettings(settings) => {
            if let Some(Session::Generator { generator, .. }) = session.as_mut() {
                generator.set_settings(settings);
            }
            false
        }
        DecoderCommand::Stop => {
            *session = None;
            *pending = None;
            false
        }
        DecoderCommand::Shutdown => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_generator() -> GeneratorSettings {
        GeneratorSettings {
            resolution: [128, 72],
            fps: 120,
            ..GeneratorSettings::default()
        }
    }

    fn next_rgba(decoder: &DeckDecoder) -> ScheduledFrame<VideoFramePayload> {
        decoder
            .recv_frame_timeout(Duration::from_secs(5))
            .expect("generator frame")
    }

    #[test]
    fn real_files_decode_at_seeked_timestamps_across_source_changes() {
        use crate::{DiscontinuityPolicy, FrameScheduler, FrameSelection, probe_movie};
        let dir = std::env::temp_dir().join(format!("virtual-decoder-cuts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for color in ["red", "blue"] {
            let path = dir.join(format!("{color}.mp4"));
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
                .arg(format!("color=c={color}:size=64x64:rate=10:duration=2"))
                .args(["-an", "-c:v", "mpeg4"])
                .arg(&path)
                .status()
                .expect("FFmpeg CLI is a build prerequisite");
            assert!(status.success());
            paths.push(path);
        }
        let decoder = DeckDecoder::spawn(4);
        for (generation, path, seconds) in [(1, &paths[0], 1), (2, &paths[1], 0), (3, &paths[1], 1)]
        {
            let movie = probe_movie(path).unwrap();
            assert!(!movie.has_audio);
            let target = MediaTime::new(seconds, 1).unwrap();
            decoder.load_indexed(
                path.clone(),
                movie.decode_path,
                generation,
                Some(target),
                movie.keyframes.nearest_preceding(target),
            );
            let frame = loop {
                let frame = decoder
                    .recv_frame_timeout(Duration::from_secs(5))
                    .expect("decoded frame");
                if frame.generation == generation {
                    break frame;
                }
            };
            assert_eq!(frame.pts, target);
            let VideoFramePayload::Rgba8(ref pixels) = frame.payload else {
                panic!("expected RGBA")
            };
            if generation == 1 {
                assert!(pixels.data[0] > pixels.data[2]);
            } else {
                assert!(pixels.data[2] > pixels.data[0]);
            }
            let mut scheduler =
                FrameScheduler::new(4, generation, DiscontinuityPolicy::Blank).unwrap();
            scheduler.enqueue(frame).unwrap();
            assert!(matches!(
                scheduler.select(target),
                FrameSelection::Advanced(_)
            ));
        }
        let with_audio = dir.join("with-audio.mp4");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:size=64x64:rate=10:duration=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(&with_audio)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(probe_movie(&with_audio).unwrap().has_audio);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sound_tempo_and_statistics_cross_to_the_worker_unchanged() {
        let link = GeneratorLink::default();
        assert_eq!(link.input(), GeneratorInput::default());
        let input = GeneratorInput::demo(12.34);
        link.set_input(&input);
        assert_eq!(link.input(), input);
        let stats = GeneratorStats {
            grid: [640, 360],
            planar: true,
            graphics_card: true,
            ..Default::default()
        };
        link.publish(stats);
        assert_eq!(link.stats(), stats);
    }

    /// Paints until it is told to fail, and remembers what it saw.
    struct TestPainter {
        failing: Arc<AtomicBool>,
        panics: bool,
        fresh: Arc<Mutex<Vec<bool>>>,
    }

    impl GeneratorPainter for TestPainter {
        fn paint(
            &mut self,
            picture: &virtual_generate::Picture,
            pixels: Option<&mut [u8]>,
        ) -> Result<
            (
                Arc<dyn std::any::Any + Send + Sync>,
                virtual_generate::Painted,
            ),
            String,
        > {
            if self.failing.load(Ordering::Relaxed) {
                assert!(!self.panics, "a driver bug");
                return Err("the card is gone".to_owned());
            }
            self.fresh.lock().unwrap().push(picture.fresh);
            if let Some(pixels) = pixels {
                pixels.fill(7);
            }
            Ok((Arc::new(picture.extent), Default::default()))
        }
    }

    #[test]
    fn a_painter_is_used_until_it_fails_and_the_processor_takes_over() {
        for panics in [false, true] {
            let decoder = DeckDecoder::spawn(1);
            let failing = Arc::new(AtomicBool::new(false));
            let fresh = Arc::new(Mutex::new(Vec::new()));
            let factory: PainterFactory = {
                let (failing, fresh) = (failing.clone(), fresh.clone());
                Arc::new(move || {
                    Ok(Box::new(TestPainter {
                        failing: failing.clone(),
                        panics,
                        fresh: fresh.clone(),
                    }))
                })
            };
            decoder.set_generator_painter(Some(factory.clone()));
            decoder.connect_generator(small_generator(), 3);
            let find = |wanted: &dyn Fn(&VideoFramePayload) -> bool| {
                (0..100)
                    .map(|_| next_rgba(&decoder).payload)
                    .find(|payload| wanted(payload))
                    .is_some()
            };
            assert!(find(&|payload| matches!(
                payload,
                VideoFramePayload::Texture(frame)
                    if frame.pixels.is_none() && frame.texture.is::<[u32; 2]>()
            )));
            decoder.set_generator_in_memory(true);
            assert!(find(&|payload| matches!(
                payload,
                VideoFramePayload::Texture(TextureFrame { pixels: Some(pixels), .. })
                    if pixels.data.iter().all(|byte| *byte == 7)
            )));
            let seen = fresh.lock().unwrap().clone();
            assert!(seen[0] && !seen[1..].contains(&true));

            failing.store(true, Ordering::Relaxed);
            let lit = |payload: &VideoFramePayload| {
                matches!(payload, VideoFramePayload::Rgba8(frame)
                    if frame.data.iter().any(|byte| *byte != 0))
            };
            assert!(find(&lit), "the deck keeps playing");
            let event =
                std::iter::from_fn(|| decoder.recv_event_timeout(Duration::from_secs(5)).ok())
                    .find(|event| !matches!(event, DecoderEvent::Loaded { .. }));
            assert!(matches!(
                event,
                Some(DecoderEvent::PainterFailed { generation: 3, .. })
            ));
            // Handing in a painter again is another try, without a restart.
            failing.store(false, Ordering::Relaxed);
            decoder.set_generator_painter(Some(factory));
            assert!(find(&|payload| matches!(
                payload,
                VideoFramePayload::Texture(_)
            )));
            decoder.set_generator_painter(None);
            assert!(find(&lit));
        }
    }

    #[test]
    fn a_painter_that_cannot_be_made_leaves_the_processor_at_work() {
        let decoder = DeckDecoder::spawn(1);
        decoder.set_generator_painter(Some(Arc::new(|| Err("no such card".to_owned()))));
        decoder.connect_generator(small_generator(), 1);
        assert!(matches!(
            next_rgba(&decoder).payload,
            VideoFramePayload::Rgba8(_)
        ));
        assert_eq!(
            [(); 2].map(|()| decoder.recv_event_timeout(Duration::from_secs(5)).unwrap())[1],
            DecoderEvent::PainterFailed {
                generation: 1,
                message: "no such card".to_owned()
            }
        );
    }

    #[test]
    fn generator_streams_paced_frames_and_applies_live_settings() {
        let decoder = DeckDecoder::spawn(2);
        decoder.connect_generator(small_generator(), 9);
        assert_eq!(
            decoder.recv_event_timeout(Duration::from_secs(5)).unwrap(),
            DecoderEvent::Loaded { generation: 9 }
        );
        let first = next_rgba(&decoder);
        let second = next_rgba(&decoder);
        assert_eq!(first.generation, 9);
        assert!(second.pts > first.pts, "generated time advances");
        let VideoFramePayload::Rgba8(frame) = &first.payload else {
            panic!("generator frames are RGBA");
        };
        assert_eq!(frame.extent, [128, 72]);
        assert_eq!(frame.data.len(), 128 * 72 * 4);
        assert!(decoder.generator_stats().segments > 0);

        decoder.update_generator(GeneratorSettings {
            resolution: [64, 64],
            ..small_generator()
        });
        let resized = (0..50)
            .map(|_| next_rgba(&decoder))
            .find_map(|frame| match frame.payload {
                VideoFramePayload::Rgba8(rgba) if rgba.extent == [64, 64] => Some(frame.generation),
                _ => None,
            });
        assert_eq!(resized, Some(9), "live update keeps the generation");

        decoder.stop();
        while decoder.try_frame().is_ok() {}
        std::thread::sleep(Duration::from_millis(50));
        while decoder.try_frame().is_ok() {}
        assert!(
            decoder
                .recv_frame_timeout(Duration::from_millis(100))
                .is_err(),
            "stop ends the generator session"
        );
    }
}
