//! Headless drawing of the whole operator surface.
//!
//! The ordinary test draws every workspace at several window sizes and checks
//! the layout. The ignored one renders the same frames to PNG for a visual
//! pass without a window, a projector or real media:
//!
//! ```sh
//! cargo test -p virtual-app ui_snapshots -- --ignored
//! open target/ui-snapshots
//! ```
//!
//! `VIRTUAL_SNAPSHOT_DIR` changes the folder, and `VIRTUAL_SNAPSHOT_ONLY` draws
//! only names containing one of its comma-separated parts, such as
//! `session,setup-1280`. Set `VIRTUAL_SNAPSHOT_SAVED_THEME` to draw with the
//! appearance preset active on this machine instead of the default.

use super::*;
use virtual_core::{MediaTime, sequence::SequenceClip};
use virtual_media::{
    AlphaMode, DecodePath, FrameRate, KeyframeIndex, MovieMetadata, RgbaFrame, Thumbnail,
};

/// A context set up the way `main` does it.
fn context() -> egui::Context {
    let ctx = egui::Context::default();
    theme::fonts::install(&ctx);
    ctx
}

/// Physical pixels per point, between a standard and a Retina display.
const SCALE: f32 = 1.5;

struct Fixture {
    state: UiState,
    mixer: FourDeckMixer,
    clips: ClipBank,
    launches: LaunchQueue,
    transports: [DeckTransport; 4],
    midi: MidiMapper,
    connected: bool,
}

fn movie(name: &str, codec: &str, seconds: i64) -> MovieMetadata {
    MovieMetadata {
        path: PathBuf::from(format!("/show/{name}.mov")),
        display_name: format!("{name}.mov"),
        container: "mov".to_owned(),
        stream_index: 0,
        codec: codec.to_owned(),
        codec_tag: *b"Hap1",
        visible_extent: [1920, 1080],
        frame_rate: Some(FrameRate {
            numerator: 30,
            denominator: 1,
        }),
        duration: Some(MediaTime::new(seconds, 1).unwrap()),
        frame_count: None,
        has_audio: true,
        alpha: AlphaMode::Absent,
        decode_path: DecodePath::FfmpegVideo,
        health: MediaHealth::StageReady,
        health_reason: "GPU-native codec, decodes without a CPU copy".to_owned(),
        keyframes: KeyframeIndex::default(),
    }
}

/// A smooth two-tone picture, distinct per `seed`, standing in for footage.
fn picture(size: [usize; 2], seed: usize) -> Vec<u8> {
    const TONES: [[f32; 3]; 6] = [
        [40.0, 120.0, 220.0],
        [220.0, 70.0, 120.0],
        [240.0, 160.0, 60.0],
        [60.0, 190.0, 140.0],
        [150.0, 90.0, 230.0],
        [90.0, 200.0, 230.0],
    ];
    let (a, b) = (TONES[seed % 6], TONES[(seed * 5 + 2) % 6]);
    let mut rgba = Vec::with_capacity(size[0] * size[1] * 4);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let (u, v) = (x as f32 / size[0] as f32, y as f32 / size[1] as f32);
            let wave = ((u * 7.0 + seed as f32).sin() * (v * 5.0 + seed as f32 * 0.7).cos()) * 0.5;
            let t = (u * 0.6 + v * 0.4 + wave).clamp(0.0, 1.0);
            let shade = 0.25 + 0.75 * (1.0 - v) * (0.6 + 0.4 * wave);
            for channel in 0..3 {
                rgba.push(((a[channel] + (b[channel] - a[channel]) * t) * shade) as u8);
            }
            rgba.push(255);
        }
    }
    rgba
}

fn thumbnail(seed: usize) -> Thumbnail {
    let rgba = picture([160, 90], seed);
    Thumbnail {
        extent: [160, 90],
        preload: RgbaFrame {
            extent: [160, 90],
            data: rgba.clone().into(),
        },
        rgba,
    }
}

impl Fixture {
    /// Nothing loaded and nothing connected: what a first launch looks like.
    fn empty() -> Self {
        Self {
            state: UiState::default(),
            mixer: FourDeckMixer::default(),
            clips: ClipBank::default(),
            launches: LaunchQueue::default(),
            transports: Default::default(),
            midi: MidiMapper::default(),
            connected: false,
        }
    }

    /// A show in progress: clips on every deck, one missing file, effects in
    /// use, an arranged sequence and connected hardware.
    fn show(ctx: &egui::Context) -> Self {
        let mut fixture = Self::empty();
        fixture.connected = true;
        let registry =
            crate::effects::discover_effect_registry(&crate::effects::effect_resource_roots(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
            ));
        let (master, deck) = crate::effects::partition_effect_packages(registry.effects);
        let state = &mut fixture.state;
        state.effect_packages = master;
        state.deck_effect_packages = deck;
        state.crossfader = 0.35;
        state.effects[0].bloom = 0.4;
        state.effects[0].hue = 0.12;
        state.lfos[0].lanes[0].enabled = true;
        let program = ctx.load_texture(
            "fixture-program",
            egui::ColorImage::from_rgba_unmultiplied([480, 270], &picture([480, 270], 9)),
            egui::TextureOptions::LINEAR,
        );
        state.program_texture = Some(program.id());
        // The fixture outlives its frames; keep the texture alive with it.
        std::mem::forget(program);

        const NAMES: [&str; 6] = [
            "Neon Corridor",
            "Ink Bloom",
            "City Drone 04",
            "Glass Waves",
            "Strobe Grid",
            "Dust Particles",
        ];
        for (index, deck) in DeckId::ALL.into_iter().enumerate() {
            for slot in 0..(7 - index) {
                let address = ClipAddress { deck, slot };
                let name = NAMES[(slot + index) % NAMES.len()];
                let movie = movie(name, "hap", 24 + slot as i64 * 7);
                let path = movie.path.clone();
                fixture.clips.assign(address, movie);
                state.install_thumbnail(ctx, address, path, thumbnail(index * 3 + slot));
            }
            let address = ClipAddress { deck, slot: index };
            let playing = fixture.clips.movie(address).unwrap().clone();
            fixture.clips.activate(address);
            fixture.clips.select(address);
            fixture.transports[index].reset(playing.duration.map(MediaTime::as_seconds));
            fixture.transports[index].position = 8.4 + index as f64 * 3.0;
            fixture.mixer.activate(deck, playing);
            fixture.mixer.deck_mut(deck).level = 1.0 - index as f32 * 0.2;
            fixture.mixer.deck_mut(deck).bus = if index % 2 == 0 {
                CrossfadeBus::Left
            } else {
                CrossfadeBus::Right
            };
        }
        let missing = ClipAddress {
            deck: DeckId::ALL[1],
            slot: 7,
        };
        let path = PathBuf::from("/show/Lost Take.mov");
        fixture.clips.begin_restore(missing, path.clone());
        fixture
            .clips
            .fail_restore(missing, path, "file not found".to_owned());
        fixture.mixer.select(DeckId::ALL[0]);
        fixture.state.bypassed[3] = true;

        for (index, name) in NAMES.iter().enumerate() {
            let movie = movie(name, "prores", 20 + index as i64);
            let path = movie.path.clone();
            let id = fixture.state.media_pool.add(path.clone()).unwrap();
            let token = fixture
                .state
                .media_pool
                .take_unrequested()
                .into_iter()
                .find(|request| request.0 == id)
                .unwrap()
                .2;
            fixture
                .state
                .media_pool
                .complete(id, &path, token, Ok(movie));
            let asset = fixture.state.media_pool.get_mut(id).unwrap();
            let image = thumbnail(index);
            asset.poster = Some(ctx.load_texture(
                format!("fixture-poster-{index}"),
                egui::ColorImage::from_rgba_unmultiplied([160, 90], &image.rgba),
                egui::TextureOptions::LINEAR,
            ));
            if index == 0 {
                fixture.state.media_pool.selected = Some(id);
            }
            let clip = |id: u64, track: u8, start: u64, link: u64| SequenceClip {
                id,
                track,
                asset: index as u64 + 1,
                legacy_slot: None,
                name: (*name).to_owned(),
                start,
                duration: 80,
                source_in: 0,
                link,
                legacy_linked_audio: false,
                speed: 100,
                gain_cb: 0,
                fade_in: 0,
                fade_out: 0,
                enabled: true,
            };
            let base = index as u64 * 10 + 1;
            let start = index as u64 * 84;
            let clips = &mut fixture.state.sequence.clips;
            clips.push(clip(base, (index % 2) as u8, start, base));
            clips.push(clip(
                base + 1,
                virtual_core::sequence::AUDIO_TRACK_BASE,
                start,
                base,
            ));
        }
        fixture.state.session_editor.frame = 130;
        let mut automation = virtual_core::ClipAutomation::default();
        let level = automation
            .lane_for(ControlTarget::DeckLevel(0), 0.2)
            .unwrap();
        level.set_keyframe(virtual_core::AutomationKeyframe {
            position: 0.4,
            value: 0.9,
            interpolation: virtual_core::CurveType::Smooth,
        });
        automation
            .lane_for(ControlTarget::Crossfader, 0.5)
            .unwrap()
            .set_steps(&[1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
        let address = ClipAddress {
            deck: DeckId::ALL[0],
            slot: 0,
        };
        assert!(fixture.clips.set_automation(address, automation));
        fixture
    }

    fn draw(&mut self, ui: &mut egui::Ui) -> Vec<UiAction> {
        let ok = self.connected;
        let mut audio = AudioInputSnapshot::default();
        if ok {
            audio.analysis.rms = 0.52;
            audio.analysis.bass = 0.71;
            audio.analysis.mid = 0.38;
            audio.analysis.high = 0.22;
            audio.analysis.transient = 0.1;
        }
        let displays = [OutputDisplay {
            id: "projector".to_owned(),
            label: "Projector · 1920 × 1080".to_owned(),
        }];
        let devices = [MidiDeviceStatus {
            id: "apc40".to_owned(),
            label: "APC40 mkII".to_owned(),
            available: true,
            connected: true,
            wanted: true,
            ..Default::default()
        }];
        let visual = AudioVisual::default();
        draw(
            ui,
            &mut self.state,
            &mut self.mixer,
            &mut self.clips,
            &self.launches,
            &mut self.transports,
            PerformanceMetrics {
                tempo: TempoClock::new(128.0, 4),
                now_seconds: 12.3,
                scheduler_stats: Default::default(),
                frame_pool_stats: Default::default(),
                deck_package_stats: Default::default(),
                deck_package_timings: Default::default(),
                frame_time: &FrameTime {
                    elapsed: 12.3,
                    delta: 1.0 / 60.0,
                    frame: 738,
                },
                gpu_info: "Apple M3 Pro · Metal · BC textures",
                runtime_status: "graph active · journal recording",
                project_dirty: ok,
                project_status: "",
                folder_status: "",
                recovery_available: false,
                session_recoveries: &[],
                session_recovery_status: "Session recovery catalog not scanned",
                project_takes: &[],
                cameras: &[],
                camera_status: "No video inputs found.",
                camera_recordings: Default::default(),
                generator_stats: Default::default(),
                audio_inputs: &[],
                audio_status: "Audio input disconnected",
                audio_connected: ok,
                audio_required: false,
                audio_snapshot: audio,
                audio_visual: &visual,
                midi: MidiMetrics {
                    inputs: &[],
                    status: "",
                    devices: if ok { &devices } else { &[] },
                    mapper: &mut self.midi,
                    clock: MidiClockMetrics {
                        following: None,
                        locked: false,
                        follower_bpm: None,
                        follower_running: false,
                        pulses: 0,
                        jitter_micros: 0,
                        resyncs: 0,
                        status: "",
                        outputs: &[],
                        output_connected: false,
                        output_running: false,
                        output_status: "",
                        output_stats: Default::default(),
                    },
                },
                ndi: Default::default(),
                osc: OscMetrics {
                    status: "OSC input disconnected",
                    connected: false,
                    stats: Default::default(),
                    pending: 0,
                    schedule_dropped: 0,
                    output_status: "OSC feedback disconnected",
                    output_connected: false,
                    output_stats: Default::default(),
                },
                output_displays: if ok { &displays } else { &[] },
                output_health: OutputHealthMetrics {
                    status: "Healthy",
                    current_display: "Projector",
                    surface_extent: [1920, 1080],
                    presented: 700,
                    skipped: 0,
                    reconfigurations: 0,
                    recoveries: 0,
                    timeouts: 0,
                    occlusions: 0,
                    validation_errors: 0,
                    topology_changes: 0,
                },
            },
        )
    }

    fn frame(
        &mut self,
        ctx: &egui::Context,
        size: [f32; 2],
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Vec<UiAction>) {
        let mut viewports = egui::ViewportIdMap::default();
        viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(SCALE),
                ..Default::default()
            },
        );
        let input = egui::RawInput {
            viewports,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let output = ctx.run_ui(input, |ui| actions.extend(self.draw(ui)));
        (output, actions)
    }
}

const SIZES: [[f32; 2]; 3] = [[1024.0, 640.0], [1280.0, 720.0], [1728.0, 1080.0]];

/// Every screen worth looking at, as a name and the change that opens it.
#[allow(clippy::type_complexity)]
const SCREENS: [(&str, fn(&mut UiState)); 10] = [
    ("performance", |_| {}),
    ("clip", |state| state.inspector = InspectorTab::Clip),
    ("effects", |state| {
        state.inspector = InspectorTab::Deck(deck::Section::Effects);
    }),
    ("modulation", |state| {
        state.inspector = InspectorTab::Deck(deck::Section::Modulation);
    }),
    ("master-fx", |state| state.inspector = InspectorTab::Master),
    ("all-decks", |state| state.inspect_all_decks = true),
    ("show-mode", |state| state.show_mode = true),
    ("session", |state| state.workspace = Workspace::Session),
    ("audio", |state| state.workspace = Workspace::Audio),
    ("setup", |state| state.workspace = Workspace::Setup),
];

#[test]
fn every_workspace_draws_with_and_without_a_show_loaded() {
    for size in SIZES {
        for (name, open) in SCREENS {
            for loaded in [false, true] {
                let ctx = context();
                let mut fixture = if loaded {
                    Fixture::show(&ctx)
                } else {
                    Fixture::empty()
                };
                open(&mut fixture.state);
                for _ in 0..3 {
                    let (output, actions) = fixture.frame(&ctx, size, Vec::new());
                    assert!(!output.shapes.is_empty(), "{name} drew nothing at {size:?}");
                    assert!(
                        actions.is_empty(),
                        "{name} acted without input at {size:?}: {actions:?}"
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "writes PNG files for a visual pass"]
fn ui_snapshots() {
    let folder = std::env::var_os("VIRTUAL_SNAPSHOT_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-snapshots"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&folder).unwrap();
    let gpu = Offscreen::new();
    for size in SIZES {
        for (name, open) in SCREENS {
            render(&gpu, &folder, name, size, open);
        }
    }
    let ctx = context();
    let mut empty = Fixture::empty();
    write(&gpu, &folder, "first-launch", &ctx, &mut empty, SIZES[1]);
}

fn render(gpu: &Offscreen, folder: &Path, name: &str, size: [f32; 2], open: fn(&mut UiState)) {
    let ctx = context();
    let mut fixture = Fixture::show(&ctx);
    if std::env::var_os("VIRTUAL_SNAPSHOT_SAVED_THEME").is_some() {
        fixture.state.theme.load_library();
    }
    open(&mut fixture.state);
    write(gpu, folder, name, &ctx, &mut fixture, size);
}

fn write(
    gpu: &Offscreen,
    folder: &Path,
    name: &str,
    ctx: &egui::Context,
    fixture: &mut Fixture,
    size: [f32; 2],
) {
    let name = format!("{name}-{}x{}", size[0], size[1]);
    if std::env::var("VIRTUAL_SNAPSHOT_ONLY")
        .is_ok_and(|only| !only.split(',').any(|part| name.contains(part)))
    {
        return;
    }
    let mut renderer =
        egui_wgpu::Renderer::new(&gpu.device, FORMAT, egui_wgpu::RendererOptions::default());
    let mut last = None;
    // Layout settles and animations finish over a few frames.
    for _ in 0..12 {
        let (output, _) = fixture.frame(ctx, size, Vec::new());
        for (id, delta) in &output.textures_delta.set {
            renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
        }
        last = Some(output.shapes);
    }
    let mut shapes = last.unwrap();
    theme::outline_text(
        &mut shapes,
        fixture.state.theme.appearance.text_outline,
        fixture.state.theme.palette().text_outline,
    );
    let jobs = ctx.tessellate(shapes, SCALE);
    let extent = [(size[0] * SCALE) as u32, (size[1] * SCALE) as u32];
    let pixels = gpu.paint(&mut renderer, &jobs, extent, SCALE);
    let file = folder.join(format!("{name}.png"));
    std::fs::write(&file, png(extent, &pixels)).unwrap();
    println!("{}", file.display());
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Offscreen {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Offscreen {
    fn new() -> Self {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .expect("UI snapshots need a GPU adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        Self { device, queue }
    }

    fn paint(
        &self,
        renderer: &mut egui_wgpu::Renderer,
        jobs: &[egui::ClippedPrimitive],
        extent: [u32; 2],
        scale: f32,
    ) -> Vec<u8> {
        let size = wgpu::Extent3d {
            width: extent[0],
            height: extent[1],
            depth_or_array_layers: 1,
        };
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui snapshot"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let stride = (extent[0] * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui snapshot readback"),
            size: u64::from(stride) * u64::from(extent[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: extent,
            pixels_per_point: scale,
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let extra = renderer.update_buffers(&self.device, &self.queue, &mut encoder, jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ui snapshot"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            renderer.render(&mut pass, jobs, &screen);
        }
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(extent[1]),
                },
            },
            size,
        );
        self.queue
            .submit(extra.into_iter().chain([encoder.finish()]));
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = buffer.get_mapped_range(..);
        data.chunks(stride as usize)
            .flat_map(|row| &row[..extent[0] as usize * 4])
            .copied()
            .collect()
    }
}

/// A PNG with stored (uncompressed) deflate blocks, so the test needs no
/// image dependency.
fn png(extent: [u32; 2], rgba: &[u8]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let mut crc = u32::MAX;
        for byte in &out[start..] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
            }
        }
        out.extend((!crc).to_be_bytes());
    }
    let mut raw = Vec::with_capacity(rgba.len() + extent[1] as usize);
    for row in rgba.chunks(extent[0] as usize * 4) {
        raw.push(0);
        raw.extend(row);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks = raw.chunks(65_535);
    let last = blocks.len() - 1;
    for (index, block) in blocks.enumerate() {
        zlib.push(u8::from(index == last));
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(block);
    }
    let (mut a, mut b) = (1_u32, 0_u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut header = Vec::new();
    header.extend(extent[0].to_be_bytes());
    header.extend(extent[1].to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A controller button must work whichever page the operator is looking at.
#[test]
fn mapped_presses_reach_buttons_on_pages_that_are_not_showing() {
    let screens: [fn(&mut UiState); 4] = [
        |_| {},
        |state| state.inspector = InspectorTab::Master,
        |state| state.workspace = Workspace::Session,
        |state| state.workspace = Workspace::Setup,
    ];
    for (screen, open) in screens.into_iter().enumerate() {
        let ctx = context();
        let mut fixture = Fixture::show(&ctx);
        open(&mut fixture.state);
        fixture.frame(&ctx, SIZES[1], Vec::new());
        fixture
            .state
            .pending_buttons
            .insert(buttons::key_hash("deck.2.eject"));
        let (_, actions) = fixture.frame(&ctx, SIZES[1], Vec::new());
        let ejected = actions
            .iter()
            .filter(|action| matches!(action, UiAction::Eject(deck) if *deck == DeckId::ALL[2]))
            .count();
        assert_eq!(ejected, 1, "screen {screen}: {actions:?}");
        let (_, again) = fixture.frame(&ctx, SIZES[1], Vec::new());
        assert!(again.is_empty(), "screen {screen} repeated {again:?}");
    }
}
