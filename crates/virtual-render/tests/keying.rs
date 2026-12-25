//! Keying Studio against the same formulas in Rust, and its edges and masks.
//!
//! `cargo test -p virtual-render --test keying -- --ignored` draws a made-up
//! studio shot through every look to `target/keying.ppm`.

use std::time::{Duration, Instant};

use virtual_media::{RgbaFrame, VideoFramePayload};
use virtual_render::{
    CleanPlateTaker, DeckEffects, DeckPackageSlot, DeckTransform, EffectParameterValue,
    FourDeckCompositor, MixerParams, PROGRAM_FORMAT, ProgramReadback, ScreenColorFinder, Still,
    load_effect_package,
};

const EXTENT: [u32; 2] = [480, 270];
/// Pixels of a 1080-line picture per pixel here; the shader's unit.
const PER_PIXEL: f32 = 4.0;

type Settings<'a> = &'a [(&'a str, f32)];

fn package_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../effects/keying-studio/effect.json")
}

/// The formulas the shader has to agree with, for one pixel on its own.
mod reference {
    pub struct Key {
        pub method: u32,
        pub color: [f32; 3],
        pub tolerance: f32,
        pub softness: f32,
        pub clip: [f32; 2],
        pub spill: f32,
        pub keep_light: f32,
        pub edge_repair: f32,
        pub plate: [f32; 3],
        pub ignore_shadows: f32,
    }

    impl Default for Key {
        fn default() -> Self {
            Self {
                method: 0,
                color: [0.0, 1.0, 0.0],
                tolerance: 0.12,
                softness: 0.08,
                clip: [0.0; 2],
                spill: 0.8,
                keep_light: 0.0,
                edge_repair: 0.0,
                plate: [0.0; 3],
                ignore_shadows: 0.5,
            }
        }
    }

    pub fn encode(linear: f32) -> f32 {
        let value = linear.clamp(0.0, 1.0);
        if value <= 0.003_130_8 {
            value * 12.92
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        }
    }

    pub fn decode(encoded: f32) -> f32 {
        let value = encoded.clamp(0.0, 1.0);
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    pub fn luma(color: [f32; 3]) -> f32 {
        0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2]
    }

    fn chroma(color: [f32; 3]) -> [f32; 2] {
        let luma = luma(color);
        [(color[2] - luma) / 1.8556, (color[0] - luma) / 1.5748]
    }

    fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
        let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    pub fn matte(color: [f32; 3], key: &Key) -> f32 {
        let away = match key.method {
            0 => {
                let (a, b) = (chroma(color), chroma(key.color));
                (a[0] - b[0]).hypot(a[1] - b[1])
            }
            1 => {
                let squares = (0..3).map(|i| (color[i] - key.color[i]).powi(2));
                (squares.sum::<f32>() / 3.0).sqrt()
            }
            2 => luma(color),
            4 => {
                let off: [f32; 3] = std::array::from_fn(|i| color[i] - key.plate[i]);
                let [blue, red] = chroma(off);
                blue.hypot(red)
                    .hypot(luma(off) * (1.0 - key.ignore_shadows))
            }
            _ => 1.0 - luma(color),
        };
        let matte = smoothstep(key.tolerance, key.tolerance + key.softness, away);
        let [low, high] = [key.clip[0], 1.0 - key.clip[1]];
        ((matte - low) / (high - low)).clamp(0.0, 1.0)
    }

    /// Encoded color with straight alpha in, the same out.
    pub fn key(pixel: [f32; 4], key: &Key) -> [f32; 4] {
        let color = [pixel[0], pixel[1], pixel[2]];
        let matte = matte(color, key);
        let mut out = color;
        if key.method < 2 {
            if matte > 0.02 && matte < 1.0 {
                out = std::array::from_fn(|i| {
                    let (seen, screen) = (decode(color[i]), decode(key.color[i]));
                    let subject = ((seen - (1.0 - matte) * screen) / matte).clamp(0.0, 1.0);
                    encode(seen + (subject - seen) * key.edge_repair)
                });
            }
            let before = luma(out);
            let [r, g, b] = key.color;
            let main = if g >= r && g >= b {
                1
            } else if b >= r {
                2
            } else {
                0
            };
            let others = out[(main + 1) % 3].max(out[(main + 2) % 3]);
            out[main] -= (out[main] - others).max(0.0) * key.spill;
            let lost = (before - luma(out)) * key.keep_light;
            out = out.map(|value| (value + lost).clamp(0.0, 1.0));
        }
        if key.method == 4 && matte > 0.02 && matte < 1.0 {
            out = std::array::from_fn(|i| {
                let (seen, behind) = (decode(color[i]), decode(key.plate[i]));
                let subject = ((seen - (1.0 - matte) * behind) / matte).clamp(0.0, 1.0);
                encode(seen + (subject - seen) * key.edge_repair)
            });
        }
        [out[0], out[1], out[2], pixel[3] * matte]
    }
}

#[test]
fn the_formulas_remove_the_screen_and_keep_the_subject() {
    let key = reference::Key::default();
    let green = reference::key([0.0, 1.0, 0.0, 1.0], &key);
    assert_eq!(green[3], 0.0, "green has to go");
    let red = reference::key([1.0, 0.0, 0.0, 1.0], &key);
    assert_eq!(red, [1.0, 0.0, 0.0, 1.0], "red has to stay");
    let glass = reference::key([1.0, 0.0, 0.0, 0.5], &key);
    assert_eq!(glass[3], 0.5, "the picture's own transparency stays");
    let spill = reference::key([0.5, 0.7, 0.4, 1.0], &key);
    assert!(spill[1] < 0.55 && spill[1] >= 0.5, "{spill:?}");
    let blue = reference::Key {
        color: [0.0, 0.0, 1.0],
        ..reference::Key::default()
    };
    assert_eq!(reference::key([0.0, 0.0, 1.0, 1.0], &blue)[3], 0.0);
    assert!(reference::key([0.4, 0.5, 0.7, 1.0], &blue)[2] < 0.55);
}

struct Studio {
    device: wgpu::Device,
    queue: wgpu::Queue,
    mixer: FourDeckCompositor,
    target: wgpu::Texture,
    readback: ProgramReadback,
    plate: Option<std::path::PathBuf>,
}

impl Drop for Studio {
    fn drop(&mut self) {
        if let Some(plate) = &self.plate {
            let _ = std::fs::remove_file(plate);
        }
    }
}

impl Studio {
    /// Deck A holds a plain backdrop, deck B the picture to key.
    fn new() -> Option<Self> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("no GPU adapter; skipping");
            return None;
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let mut mixer = FourDeckCompositor::new(&device, &queue, PROGRAM_FORMAT);
        mixer.set_output_extent(&device, EXTENT);
        mixer.watch_deck_effect_manifests(vec![package_path()]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !mixer.deck_effect_loaded("keying-studio") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            mixer.poll_deck_effect_reload();
        }
        assert!(
            mixer.deck_effect_loaded("keying-studio"),
            "{}",
            mixer.deck_effect_reload_status()
        );
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("keying-test"),
            size: wgpu::Extent3d {
                width: EXTENT[0],
                height: EXTENT[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PROGRAM_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let readback = ProgramReadback::new(&device, EXTENT);
        let mut studio = Self {
            device,
            queue,
            mixer,
            target,
            readback,
            plate: None,
        };
        studio.put(0, |_, _| [255; 4]);
        Some(studio)
    }

    fn put(&mut self, deck: usize, color: impl Fn(u32, u32) -> [u8; 4]) {
        let data: Vec<u8> = (0..EXTENT[1])
            .flat_map(|y| (0..EXTENT[0]).map(move |x| (x, y)))
            .flat_map(|(x, y)| color(x, y))
            .collect();
        let frame = VideoFramePayload::Rgba8(RgbaFrame {
            extent: EXTENT,
            data: data.into(),
        });
        self.mixer
            .upload(&self.device, &self.queue, deck, &frame)
            .unwrap();
    }

    /// Gives deck B a clean plate from a file.
    fn set_plate(&mut self, still: &Still) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("virtual-keying-plate-{}-{next}.png", std::process::id());
        let path = std::env::temp_dir().join(name);
        still.write_png(&path).unwrap();
        self.plate = Some(path);
    }

    /// The mix, as encoded RGB per pixel.
    fn draw(&mut self, wet: f32, settings: Settings) -> Vec<[u8; 3]> {
        let mut slots: [DeckPackageSlot; 4] = std::array::from_fn(|_| DeckPackageSlot::default());
        slots[1] = DeckPackageSlot {
            package_id: "keying-studio".to_owned(),
            mix: wet,
            parameters: settings
                .iter()
                .map(|(id, value)| EffectParameterValue {
                    id: (*id).to_owned(),
                    value: *value,
                })
                .collect(),
            files: virtual_graph::EffectFiles {
                picture: self.plate.clone(),
                lut: None,
            },
            ..DeckPackageSlot::default()
        };
        self.mixer.load_effect_files(&slots);
        let params = MixerParams {
            levels: [1.0, 1.0, 0.0, 0.0],
            output_aspect: EXTENT[0] as f32 / EXTENT[1] as f32,
            ..MixerParams::default()
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.mixer.draw_with_deck_packages(
            &self.device,
            &self.queue,
            &mut encoder,
            &self.target.create_view(&Default::default()),
            params,
            &slots,
        );
        assert!(self.readback.capture(&mut encoder, &self.target));
        self.queue.submit([encoder.finish()]);
        let mut pixels = Vec::new();
        self.readback.flush(&self.device, |frame| {
            for row in frame.data.chunks(frame.stride as usize) {
                let row = &row[..EXTENT[0] as usize * 4];
                pixels.extend(row.chunks(4).map(|p| [p[0], p[1], p[2]]));
            }
        });
        pixels
    }
}

fn at(pixels: &[[u8; 3]], x: u32, y: u32) -> [u8; 3] {
    pixels[(y * EXTENT[0] + x) as usize]
}

/// Blocks of three by three pixels, so that a block's middle is not touched by
/// the sampler's blending. All 14,400 differ, and some are see-through.
fn color_chart(x: u32, y: u32) -> [u8; 4] {
    let index = y / 3 * (EXTENT[0] / 3) + x / 3;
    let steps = [index % 24, index / 24 % 25, index / (24 * 25)];
    let alpha = if index.is_multiple_of(5) { 128 } else { 255 };
    [
        (steps[0] * 255 / 23) as u8,
        (steps[1] * 255 / 24) as u8,
        (steps[2] * 255 / 23) as u8,
        alpha,
    ]
}

#[test]
fn the_shader_agrees_with_the_formulas_on_every_color() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    studio.put(1, color_chart);
    let base = reference::Key::default;
    let cases = [
        ("defaults", base()),
        (
            "a real green screen, everything on",
            reference::Key {
                color: [0.1, 0.69, 0.25],
                tolerance: 0.1,
                softness: 0.2,
                clip: [0.1, 0.15],
                spill: 1.0,
                keep_light: 0.5,
                edge_repair: 1.0,
                ..base()
            },
        ),
        (
            "blue",
            reference::Key {
                color: [0.0, 0.28, 0.73],
                ..base()
            },
        ),
        (
            "exact red",
            reference::Key {
                method: 1,
                color: [0.9, 0.1, 0.2],
                tolerance: 0.2,
                softness: 0.2,
                ..base()
            },
        ),
        (
            "dark",
            reference::Key {
                method: 2,
                ..base()
            },
        ),
        (
            "bright",
            reference::Key {
                method: 3,
                ..base()
            },
        ),
    ];
    for (name, key) in cases {
        let drawn = studio.draw(
            1.0,
            &[
                ("method", key.method as f32),
                ("key-red", key.color[0]),
                ("key-green", key.color[1]),
                ("key-blue", key.color[2]),
                ("tolerance", key.tolerance),
                ("softness", key.softness),
                ("clip-low", key.clip[0]),
                ("clip-high", key.clip[1]),
                ("spill", key.spill),
                ("spill-light", key.keep_light),
                ("edge-repair", key.edge_repair),
            ],
        );
        let mut stepped = 0;
        for y in (1..EXTENT[1]).step_by(3) {
            for x in (1..EXTENT[0]).step_by(3) {
                let source = color_chart(x, y).map(|value| f32::from(value) / 255.0);
                let got = at(&drawn, x, y).map(|v| reference::decode(f32::from(v) / 255.0));
                // Over white, in linear light. Colors and matte are each
                // rounded to 8 bits on the way.
                let over_white = |source: [f32; 4]| {
                    let keyed = reference::key(source, &key);
                    let light = [keyed[0], keyed[1], keyed[2]].map(reference::decode);
                    light.map(|light| light * keyed[3] + 1.0 - keyed[3])
                };
                let close = |want: [f32; 3]| (0..3).all(|i| (want[i] - got[i]).abs() < 3.0 / 255.0);
                if close(over_white(source)) {
                    continue;
                }
                // The deck's picture is stored in 8 bits before it is keyed,
                // and cards differ by one step in that. A steep edge shows it.
                let nearby = (0..27).any(|step| {
                    let mut near = source;
                    for (channel, unit) in [1, 3, 9].into_iter().enumerate() {
                        near[channel] += ((step / unit % 3) as f32 - 1.0) / 255.0;
                    }
                    close(over_white(near.map(|value| value.clamp(0.0, 1.0))))
                });
                let want = over_white(source);
                assert!(nearby, "{name}: {source:?}: want {want:?}, got {got:?}");
                stepped += 1;
            }
        }
        assert!(stepped < 144, "{name}: {stepped} of 14400 colors are off");
    }
}

fn still(color: impl Fn(u32, u32) -> [u8; 4]) -> Still {
    let pixels = (0..EXTENT[1]).flat_map(|y| (0..EXTENT[0]).map(move |x| (x, y)));
    Still {
        extent: EXTENT,
        rgba: pixels.flat_map(|(x, y)| color(x, y)).collect(),
    }
}

#[test]
fn a_clean_plate_keys_every_color_as_the_formula_does() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    // The plate has the same colors in another order, two rows further down
    // and with some in the same place.
    let plate = |x: u32, y: u32| {
        let down = if (x / 3).is_multiple_of(2) { 0 } else { 6 };
        let [r, g, b, _] = color_chart(x, (y + down) % EXTENT[1]);
        [r, g, b, 255]
    };
    studio.put(1, color_chart);
    // Without a plate nothing is known to be background.
    let settings = [
        ("method", 4.0),
        ("tolerance", 0.03),
        ("softness", 0.1),
        ("edge-repair", 1.0),
        ("ignore-shadows", 0.7),
    ];
    let kept = studio.draw(1.0, &settings);
    assert_eq!(at(&kept, 7, 100)[1], color_chart(7, 100)[1]);
    studio.set_plate(&still(plate));
    let drawn = studio.draw(1.0, &settings);
    let (mut gone, mut off) = (0, 0);
    for y in (1..EXTENT[1]).step_by(3) {
        for x in (1..EXTENT[0]).step_by(3) {
            let source = color_chart(x, y).map(|value| f32::from(value) / 255.0);
            let [r, g, b, _] = plate(x, y).map(|value| f32::from(value) / 255.0);
            let key = reference::Key {
                method: 4,
                tolerance: 0.03,
                softness: 0.1,
                edge_repair: 1.0,
                plate: [r, g, b],
                ignore_shadows: 0.7,
                ..reference::Key::default()
            };
            let keyed = reference::key(source, &key);
            gone += u32::from(keyed[3] == 0.0);
            let got = at(&drawn, x, y).map(|v| reference::decode(f32::from(v) / 255.0));
            off += u32::from((0..3).any(|i| {
                let want = reference::decode(keyed[i]) * keyed[3] + 1.0 - keyed[3];
                (want - got[i]).abs() > 6.0 / 255.0
            }));
        }
    }
    assert!((5000..14000).contains(&gone), "{gone} colors were removed");
    assert!(off < 60, "{off} of 14400 colors are off");
}

#[test]
fn a_taken_plate_removes_the_room_and_keeps_who_walks_in() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    let room = |x: u32, y: u32, grain: u32| {
        let noise = ((x * 7 + y * 13 + grain * 29).wrapping_mul(2_654_435_761) >> 29) as u8;
        [
            (60 + x / 6) as u8 + noise,
            (90 + y / 3) as u8 + noise,
            110 + noise,
            255,
        ]
    };
    let mut taker = CleanPlateTaker::new(&studio.device, EXTENT, 1);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut grain = 0;
    let plate = loop {
        grain += 1;
        studio.put(1, |x, y| room(x, y, grain));
        let still = taker.collect(
            &studio.device,
            &studio.queue,
            &mut studio.mixer,
            DeckEffects::default(),
            DeckTransform::default(),
            0.0,
        );
        if let Some(still) = still {
            break still;
        }
        assert!(Instant::now() < deadline, "no plate");
    };
    assert_eq!(plate.extent, EXTENT);
    let middle = &plate.rgba[(135 * EXTENT[0] as usize + 240) * 4..][..4];
    assert!(middle[0].abs_diff(104) <= 2, "averaged: {middle:?}");
    studio.set_plate(&plate);
    studio.put(1, |x, y| match (x, y) {
        (200..=280, 80..) => [180, 130, 110, 255],
        // A shadow on the wall.
        (290..=330, 100..) => room(x, y, 3).map(|v| (f32::from(v) * 0.9) as u8),
        _ => room(x, y, 3),
    });
    let look = load_effect_package(package_path()).unwrap();
    let look = look.manifest.presets.iter().find(|p| p.id == "clean-plate");
    let mut settings: Vec<(&str, f32)> = look
        .unwrap()
        .values
        .iter()
        .map(|(id, value)| (id.as_str(), *value))
        .collect();
    settings.push(("view", 2.0));
    let matte = studio.draw(1.0, &settings);
    for (x, y) in [(40, 40), (440, 200), (100, 250), (310, 200)] {
        assert_eq!(at(&matte, x, y), [0; 3], "room at {x}, {y}");
    }
    for (x, y) in [(240, 100), (210, 260), (270, 180)] {
        assert_eq!(at(&matte, x, y), [255; 3], "person at {x}, {y}");
    }
}

#[test]
fn the_background_wraps_around_the_edge_and_nowhere_else() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    // Warm light on the lower half of the backdrop only.
    studio.put(0, |_, y| {
        if y < EXTENT[1] / 2 {
            [0, 0, 0, 255]
        } else {
            [255, 128, 0, 255]
        }
    });
    studio.put(1, |x, _| {
        if x < EXTENT[0] / 2 {
            [40, 40, 40, 255]
        } else {
            [0, 255, 0, 255]
        }
    });
    let plain = studio.draw(1.0, &[]);
    let wrapped = studio.draw(1.0, &[("wrap", 1.0), ("wrap-width", 40.0)]);
    let edge = EXTENT[0] / 2 - 2;
    let low = at(&wrapped, edge, 220);
    assert!(low[0] > 120 && low[1] > 55 && low[2] <= 42, "{low:?}");
    // Ten pixels here are the width asked for.
    let falling = [2, 5, 8].map(|inside| at(&wrapped, EXTENT[0] / 2 - inside, 220)[0]);
    assert!(falling.is_sorted_by(|a, b| a > b), "{falling:?}");
    for (x, y) in [(edge, 40), (EXTENT[0] / 2 - 13, 220), (30, 220), (400, 220)] {
        assert_eq!(at(&wrapped, x, y), at(&plain, x, y), "at {x}, {y}");
    }
}

/// Red on the left, green screen from the middle on.
fn half_red(x: u32, _: u32) -> [u8; 4] {
    if x < EXTENT[0] / 2 {
        [200, 20, 30, 255]
    } else {
        [0, 255, 0, 255]
    }
}

/// How many pixels of the finished matte are solid along the middle row,
/// counting soft ones in part.
fn solid_width(studio: &mut Studio, settings: Settings) -> f32 {
    let mut settings = settings.to_vec();
    settings.push(("view", 2.0));
    let drawn = studio.draw(1.0, &settings);
    (0..EXTENT[0])
        .map(|x| f32::from(at(&drawn, x, EXTENT[1] / 2)[0]) / 255.0)
        .sum()
}

#[test]
fn the_edge_moves_by_the_pixels_asked_for() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    studio.put(1, half_red);
    let edge = solid_width(&mut studio, &[]);
    assert!((edge - EXTENT[0] as f32 / 2.0).abs() < 0.6, "{edge}");
    for (grow, feather) in [(-16.0, 0.0), (12.0, 0.0), (-12.0, 8.0), (0.0, 16.0)] {
        let moved = solid_width(&mut studio, &[("grow", grow), ("feather", feather)]) - edge;
        assert!(
            (moved - grow / PER_PIXEL).abs() < 0.8,
            "grow {grow}, feather {feather}: moved {moved} pixels"
        );
    }
    let soft = studio.draw(1.0, &[("view", 2.0), ("feather", 20.0)]);
    let steps = (0..EXTENT[0])
        .filter(|x| (13..=242).contains(&at(&soft, *x, 100)[0]))
        .count();
    assert!((6..=11).contains(&steps), "a 20 px feather is {steps} wide");
    // Away from the edge nothing changes.
    assert_eq!(at(&soft, 20, 100), [255; 3]);
    assert_eq!(at(&soft, EXTENT[0] - 20, 100), [0; 3]);
}

#[test]
fn areas_drop_the_studio_and_protect_the_subject() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    // All red: nothing for the key to remove.
    studio.put(1, |_, _| [200, 20, 30, 255]);
    let kept = [
        ("garbage", 1.0),
        ("garbage-x", 0.5),
        ("garbage-y", 0.5),
        ("garbage-width", 0.5),
        ("garbage-height", 0.5),
        ("garbage-feather", 0.0),
    ];
    let drawn = studio.draw(1.0, &kept);
    assert_eq!(at(&drawn, 240, 135), [200, 20, 30]);
    assert_eq!(at(&drawn, 124, 135), [200, 20, 30], "just inside the left");
    assert_eq!(at(&drawn, 116, 135), [255; 3], "just outside the left");
    assert_eq!(at(&drawn, 240, 60), [255; 3], "above");
    let mut round = kept;
    round[0].1 = 2.0;
    let drawn = studio.draw(1.0, &round);
    assert_eq!(at(&drawn, 240, 135), [200, 20, 30]);
    assert_eq!(at(&drawn, 126, 74), [255; 3], "an ellipse has no corners");

    // All green: everything goes except a held area, spill and all.
    studio.put(1, |_, _| [0, 255, 0, 255]);
    let held = [
        ("holdout", 1.0),
        ("holdout-x", 0.25),
        ("holdout-y", 0.5),
        ("holdout-width", 0.2),
        ("holdout-height", 0.2),
        ("holdout-feather", 0.0),
        ("spill", 1.0),
    ];
    let drawn = studio.draw(1.0, &held);
    assert_eq!(at(&drawn, 120, 135), [0, 255, 0]);
    assert_eq!(at(&drawn, 360, 135), [255; 3]);
    // The area to keep has the last word.
    let both: Vec<_> = held
        .into_iter()
        .chain([("garbage", 1.0), ("garbage-x", 0.9), ("garbage-width", 0.1)])
        .collect();
    assert_eq!(at(&studio.draw(1.0, &both), 120, 135), [255; 3]);
}

#[test]
fn views_show_each_stage_and_half_wet_is_half_way() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    studio.put(1, half_red);
    let (red, green) = ((100, 100), (400, 100));
    let mut view = |view: f32| studio.draw(1.0, &[("view", view), ("spill", 1.0)]);
    for matte in [1.0, 2.0] {
        let drawn = view(matte);
        assert_eq!(at(&drawn, red.0, red.1), [255; 3]);
        assert_eq!(at(&drawn, green.0, green.1), [0; 3]);
    }
    assert_eq!(at(&view(3.0), green.0, green.1), [0; 3], "green taken out");
    assert_eq!(at(&view(4.0), green.0, green.1), [0, 255, 0]);
    let half = studio.draw(0.5, &[("spill", 0.0)]);
    let [r, g, b] = at(&half, green.0, green.1);
    assert_eq!(g, 255);
    assert!(r.abs_diff(188) <= 1 && b.abs_diff(188) <= 1, "{r} {b}");
    assert_eq!(at(&half, red.0, red.1), [200, 20, 30]);
}

#[test]
fn looks_only_set_controls_that_exist_within_their_range() {
    let package = load_effect_package(package_path()).unwrap();
    for look in &package.manifest.presets {
        for (id, value) in &look.values {
            let parameter = package.manifest.parameters.iter().find(|p| p.id == *id);
            let parameter = parameter.unwrap_or_else(|| panic!("{}: {id}", look.id));
            assert!(
                (parameter.minimum..=parameter.maximum).contains(value),
                "{}: {id} = {value}",
                look.id
            );
        }
    }
}

/// A screen lit from the left, a stand at its edge, and a person with fine
/// hair and green light on their sides.
fn studio_shot(x: u32, y: u32) -> [u8; 4] {
    const FINE: u32 = 4;
    let mut sum = [0.0_f32; 3];
    for sample in 0..FINE * FINE {
        let u = x as f32 + ((sample % FINE) as f32 + 0.5) / FINE as f32;
        let v = y as f32 + ((sample / FINE) as f32 + 0.5) / FINE as f32;
        let light = 1.05 - u / 1600.0 - v / 1800.0;
        let screen = [0.13 * light, 0.66 * light, 0.27 * light];
        let (dx, dy) = (u - 240.0, v - 105.0);
        let (far, turn) = (dx.hypot(dy * 0.85), dy.atan2(dx));
        let strand = 52.0 + 16.0 * (turn * 41.0).sin().max(0.0) * (turn * 7.0).cos().abs();
        let shoulders = v > 165.0 && (dx / 105.0).powi(2) + ((v - 270.0) / 105.0).powi(2) < 1.0;
        let rim = |inside: f32| (1.0 - inside / 9.0).clamp(0.0, 1.0) * 0.25;
        let color = if u < 26.0 {
            [0.1, 0.1, 0.11]
        } else if (dx / 36.0).powi(2) + ((dy - 8.0) / 44.0).powi(2) < 1.0 {
            let green = rim(36.0 - dx.abs());
            [0.86 - dx / 300.0, 0.64 + green * 0.6, 0.53]
        } else if far < 46.0 && dy < 20.0 || far < strand && dy < 12.0 {
            [0.2, 0.12 + 0.05, 0.08]
        } else if shoulders || dx.abs() < 17.0 && v > 130.0 {
            let green = rim(100.0 - dx.abs());
            [0.24, 0.27 + green, 0.52]
        } else {
            screen
        };
        for (total, value) in sum.iter_mut().zip(color) {
            *total += reference::decode(value);
        }
    }
    let [r, g, b] =
        sum.map(|total| (reference::encode(total / (FINE * FINE) as f32) * 255.0).round() as u8);
    [r, g, b, 255]
}

#[test]
fn the_finder_makes_a_studio_shot_key_in_one_step() {
    let Some(mut studio) = Studio::new() else {
        return;
    };
    studio.put(1, studio_shot);
    let color = find_color(&mut studio).expect("a green screen");
    assert!(color[1] > color[0] + 0.3 && color[1] > color[2] + 0.2);
    let drawn = studio.draw(
        1.0,
        &[
            ("key-red", color[0]),
            ("key-green", color[1]),
            ("key-blue", color[2]),
            ("tolerance", 0.08),
            ("view", 2.0),
        ],
    );
    for (x, y) in [(60, 30), (420, 40), (60, 240), (440, 250)] {
        assert_eq!(at(&drawn, x, y), [0; 3], "screen at {x}, {y}");
    }
    for (x, y) in [(240, 110), (240, 80), (240, 230), (200, 240)] {
        assert_eq!(at(&drawn, x, y), [255; 3], "person at {x}, {y}");
    }
    // An empty deck has no screen, and the finder is free for the next one.
    assert_eq!(find_in(&mut studio, 3), None);
}

fn find_color(studio: &mut Studio) -> Option<[f32; 3]> {
    find_in(studio, 1)
}

fn find_in(studio: &mut Studio, deck: usize) -> Option<[f32; 3]> {
    let mut finder = ScreenColorFinder::new(&studio.device);
    finder.look(
        &studio.device,
        &studio.queue,
        &mut studio.mixer,
        deck,
        DeckEffects::default(),
        0.0,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some((looked_at, color)) = finder.poll(&studio.device) {
            assert_eq!(looked_at, deck);
            return color;
        }
        assert!(Instant::now() < deadline, "no answer");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "draws a sheet to look at"]
fn draw_a_sheet() {
    let mut studio = Studio::new().unwrap();
    studio.put(0, |x, y| {
        [
            (230 - y / 3) as u8,
            (120 + x / 8) as u8,
            (150 + y / 4) as u8,
            255,
        ]
    });
    studio.put(1, studio_shot);
    let [r, g, b] = find_color(&mut studio).unwrap();
    println!("found {r:.3} {g:.3} {b:.3}");
    let package = load_effect_package(package_path()).unwrap();
    let look = |id: &str| -> Vec<(String, f32)> {
        let look = package.manifest.presets.iter().find(|look| look.id == id);
        let mut values: Vec<_> = look.unwrap().values.clone().into_iter().collect();
        values.extend([
            ("garbage".to_owned(), 1.0),
            ("garbage-width".to_owned(), 0.86),
            ("garbage-height".to_owned(), 1.2),
        ]);
        values.retain(|(id, _)| !id.starts_with("key-"));
        for (id, value) in [("key-red", r), ("key-green", g), ("key-blue", b)] {
            values.push((id.to_owned(), value));
        }
        values
    };
    let mut cells = Vec::new();
    for (id, view, wrap) in [
        ("green-screen", 4.0, 0.0),
        ("green-screen", 1.0, 0.0),
        ("green-screen", 2.0, 0.0),
        ("green-screen", 0.0, 0.0),
        ("fine-edges", 0.0, 0.0),
        ("hard-edge", 0.0, 0.0),
        ("fine-edges", 0.0, 0.4),
        ("fine-edges", 0.0, 1.0),
        ("hard-edge", 0.0, 1.0),
    ] {
        let mut settings = look(id);
        settings.extend([("view".to_owned(), view), ("wrap".to_owned(), wrap)]);
        let settings: Vec<_> = settings.iter().map(|(id, v)| (id.as_str(), *v)).collect();
        cells.push(studio.draw(1.0, &settings));
    }
    let mut sheet = format!("P6 {} {} 255\n", EXTENT[0] * 3, EXTENT[1] * 3).into_bytes();
    for row in 0..EXTENT[1] * 3 {
        for column in 0..3 {
            let cell = &cells[(row / EXTENT[1] * 3 + column) as usize];
            for x in 0..EXTENT[0] {
                sheet.extend(at(cell, x, row % EXTENT[1]));
            }
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/keying.ppm");
    std::fs::write(path, sheet).unwrap();
}
