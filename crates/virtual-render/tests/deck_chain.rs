//! What decks can do beyond a picture and an effect: grades with lookup
//! tables, adjustment layers and node patches.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use virtual_graph::{
    DeckPatch, EffectFiles, NodeId, PATCH_BELOW, PATCH_IN, PATCH_PICTURE, node_parameter,
};
use virtual_media::{RgbaFrame, VideoFramePayload};
use virtual_render::{
    ColorLut, DeckEffects, DeckPackageSlot, EffectParameterValue, FourDeckCompositor,
    LayerBlendMode, MixerBus, MixerParams, PATCH_PACKAGE, PROGRAM_FORMAT, ProgramReadback,
};

const EXTENT: [u32; 2] = [192, 108];

type Pixels = Vec<[u8; 3]>;
type Color = [f32; 3];

fn encode(linear: f32) -> f32 {
    let value = linear.max(0.0);
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn decode(encoded: f32) -> f32 {
    let value = encoded.clamp(0.0, 1.0);
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn luma(color: Color) -> f32 {
    0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2]
}

/// Color Studio's formulas, on encoded colors.
fn grade(color: Color, get: impl Fn(&str) -> f32, table: Option<&ColorLut>) -> Color {
    let wheel = |name: &str| {
        ["red", "green", "blue"].map(|channel| get(&format!("{name}-{channel}")) + get(name))
    };
    let warmth = get("temperature") * 0.4;
    let balance = [warmth, -get("tint") * 0.3, -warmth].map(f32::exp2);
    let level = luma(balance);
    let mut c: Color = std::array::from_fn(|i| {
        encode(decode(color[i]) * get("exposure").exp2() * balance[i] / level)
    });
    let (lift, gamma, gain) = (wheel("lift"), wheel("gamma"), wheel("gain"));
    c = std::array::from_fn(|i| {
        let value = c[i] * gain[i].exp2();
        let value = value + lift[i] * (1.0 - value);
        value.max(0.0).powf((-gamma[i]).exp2())
    });
    let pivot = get("pivot");
    c = c.map(|value| ((value - pivot) * get("contrast") + pivot).max(0.0));
    let light = luma(c).clamp(0.0, 1.0);
    let dark = 1.0 - light;
    let moved =
        light + get("shadows") * light * dark.powi(3) + get("highlights") * light.powi(3) * dark;
    c = c.map(|value| value * moved / light.max(0.0001));
    let strength = (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])).clamp(0.0, 1.0);
    let saturation = (get("saturation") * (1.0 + get("vibrance") * (1.0 - strength))).max(0.0);
    let gray = luma(c);
    c = c.map(|value| gray + (value - gray) * saturation);
    let (sin, cos) = (get("hue") * std::f32::consts::TAU).sin_cos();
    let gray = luma(c);
    let (blue, red) = ((c[2] - gray) / 1.8556, (c[0] - gray) / 1.5748);
    let r = gray + (blue * sin + red * cos) * 1.5748;
    let b = gray + (blue * cos - red * sin) * 1.8556;
    c = [r, (gray - 0.2126 * r - 0.0722 * b) / 0.7152, b].map(|value| value.clamp(0.0, 1.0));
    if let Some(table) = table {
        let looked_up = table.sample(c);
        c = std::array::from_fn(|i| c[i] + (looked_up[i] - c[i]) * get("lut"));
    }
    c
}

struct Rig {
    device: wgpu::Device,
    queue: wgpu::Queue,
    mixer: FourDeckCompositor,
    target: wgpu::Texture,
    readback: ProgramReadback,
    slots: [DeckPackageSlot; 4],
    params: MixerParams,
}

impl Rig {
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
        let effects = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../effects");
        let ids = ["color-studio", "chromatic-split", "keying-studio"];
        mixer.watch_deck_effect_manifests(
            ids.iter()
                .map(|id| effects.join(id).join("effect.json"))
                .collect(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ids.iter().all(|id| mixer.deck_effect_loaded(id)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            mixer.poll_deck_effect_reload();
        }
        assert!(
            ids.iter().all(|id| mixer.deck_effect_loaded(id)),
            "{}",
            mixer.deck_effect_reload_status()
        );
        let target = texture(&device, EXTENT);
        let readback = ProgramReadback::new(&device, EXTENT);
        Some(Self {
            device,
            queue,
            mixer,
            target,
            readback,
            slots: Default::default(),
            params: MixerParams {
                output_aspect: EXTENT[0] as f32 / EXTENT[1] as f32,
                ..MixerParams::default()
            },
        })
    }

    fn put(&mut self, deck: usize, color: impl Fn(u32, u32) -> [u8; 4]) {
        let pixels = (0..EXTENT[1]).flat_map(|y| (0..EXTENT[0]).map(move |x| (x, y)));
        let data: Vec<u8> = pixels.flat_map(|(x, y)| color(x, y)).collect();
        let frame = VideoFramePayload::Rgba8(RgbaFrame {
            extent: EXTENT,
            data: data.into(),
        });
        self.mixer
            .upload(&self.device, &self.queue, deck, &frame)
            .unwrap();
    }

    fn draw(&mut self) -> Pixels {
        self.mixer.load_effect_files(&self.slots);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.mixer.draw_with_deck_packages(
            &self.device,
            &self.queue,
            &mut encoder,
            &self.target.create_view(&Default::default()),
            self.params,
            &self.slots,
        );
        assert!(self.readback.capture(&mut encoder, &self.target));
        self.queue.submit([encoder.finish()]);
        read(&self.device, &mut self.readback)
    }
}

fn texture(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("deck-chain-test"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PROGRAM_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn read(device: &wgpu::Device, readback: &mut ProgramReadback) -> Pixels {
    let mut pixels = Vec::new();
    readback.flush(device, |frame| {
        for row in frame.data.chunks(frame.stride as usize) {
            let row = &row[..frame.extent[0] as usize * 4];
            pixels.extend(row.chunks(4).map(|p| [p[0], p[1], p[2]]));
        }
    });
    pixels
}

fn at(pixels: &Pixels, x: u32, y: u32) -> [u8; 3] {
    pixels[(y * EXTENT[0] + x) as usize]
}

fn near(a: [u8; 3], b: [u8; 3], most: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= most)
}

fn values(settings: &[(&str, f32)]) -> Vec<EffectParameterValue> {
    settings
        .iter()
        .map(|(id, value)| EffectParameterValue {
            id: (*id).to_owned(),
            value: *value,
        })
        .collect()
}

fn package(id: &str, settings: &[(&str, f32)]) -> DeckPackageSlot {
    DeckPackageSlot {
        package_id: id.to_owned(),
        parameters: values(settings),
        ..DeckPackageSlot::default()
    }
}

/// A `.cube` file that is gone when the test is over.
struct CubeFile(PathBuf);

impl CubeFile {
    fn new(color: impl Fn(Color) -> Color) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "virtual-chain-{}-{}.cube",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        let mut text = "LUT_3D_SIZE 17\n".to_owned();
        for index in 0..17 * 17 * 17 {
            let steps = [index % 17, index / 17 % 17, index / 289];
            let [r, g, b] = color(steps.map(|step| step as f32 / 16.0));
            text += &format!("{r:.6} {g:.6} {b:.6}\n");
        }
        std::fs::write(&path, text).unwrap();
        Self(path)
    }

    fn files(&self) -> EffectFiles {
        EffectFiles {
            lut: Some(self.0.clone()),
            picture: None,
        }
    }
}

impl Drop for CubeFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Three by three pixels of each color, so that a block's middle is clean.
fn chart(x: u32, y: u32) -> [u8; 4] {
    let index = y / 3 * (EXTENT[0] / 3) + x / 3;
    let step = |unit: u32, count: u32| (index / unit % count * 255 / (count - 1)) as u8;
    [step(1, 13), step(13, 13), step(169, 14), 255]
}

fn check_grade(rig: &mut Rig, name: &str, settings: &[(&str, f32)], cube: Option<&CubeFile>) {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../effects/color-studio/effect.json");
    let schema = virtual_render::load_effect_package(manifest)
        .unwrap()
        .manifest
        .parameters;
    let get = |id: &str| {
        let set = settings
            .iter()
            .find(|(set, _)| *set == id)
            .map(|(_, value)| *value);
        set.unwrap_or_else(|| schema.iter().find(|p| p.id == id).unwrap().default)
    };
    let table = cube.map(|cube| ColorLut::load(&cube.0).unwrap());
    rig.slots[0] = package("color-studio", settings);
    rig.slots[0].files = cube.map(CubeFile::files).unwrap_or_default();
    let drawn = rig.draw();
    for y in (1..EXTENT[1]).step_by(3) {
        for x in (1..EXTENT[0]).step_by(3) {
            let [r, g, b, _] = chart(x, y).map(|value| f32::from(value) / 255.0);
            let want = grade([r, g, b], get, table.as_ref());
            let want = want.map(|value| (value * 255.0).round() as u8);
            let got = at(&drawn, x, y);
            assert!(
                near(want, got, 2),
                "{name}: {r} {g} {b}: want {want:?}, got {got:?}"
            );
        }
    }
}

#[test]
fn every_grading_control_does_what_its_formula_says() {
    let Some(mut rig) = Rig::new() else { return };
    rig.put(0, chart);
    check_grade(&mut rig, "neutral", &[], None);
    let [r, g, b, _] = chart(100, 1);
    assert!(near(at(&rig.draw(), 100, 1), [r, g, b], 1));
    let cases: &[(&str, &[(&str, f32)])] = &[
        ("exposure", &[("exposure", -1.3)]),
        ("balance", &[("temperature", 0.8), ("tint", -0.6)]),
        ("contrast", &[("contrast", 1.6), ("pivot", 0.3)]),
        ("color", &[("saturation", 1.4), ("vibrance", -0.7)]),
        ("ends", &[("shadows", 1.0), ("highlights", -1.0)]),
        (
            "lift",
            &[("lift", 0.1), ("lift-red", 0.15), ("lift-blue", -0.2)],
        ),
        ("gamma", &[("gamma", 0.4), ("gamma-green", -0.7)]),
        ("gain", &[("gain", -0.3), ("gain-blue", 0.8)]),
        ("hue", &[("hue", 0.31)]),
        (
            "all of it",
            &[
                ("exposure", 0.4),
                ("temperature", -0.3),
                ("contrast", 1.2),
                ("lift-blue", 0.05),
                ("gamma", 0.1),
                ("gain-red", 0.2),
                ("shadows", 0.4),
                ("vibrance", 0.5),
                ("hue", -0.05),
            ],
        ),
    ];
    for (name, settings) in cases {
        check_grade(&mut rig, name, settings, None);
    }
}

#[test]
fn a_lookup_table_comes_last_and_a_broken_one_changes_nothing() {
    let Some(mut rig) = Rig::new() else { return };
    rig.put(0, chart);
    let cube = CubeFile::new(|[r, g, b]| [b * b, 1.0 - r, (g + r) / 2.0]);
    check_grade(&mut rig, "table", &[], Some(&cube));
    check_grade(
        &mut rig,
        "after a grade",
        &[("exposure", 0.5), ("lut", 0.6)],
        Some(&cube),
    );

    rig.slots[0] = package("color-studio", &[]);
    let plain = rig.draw();
    std::fs::write(&cube.0, "LUT_3D_SIZE 17\n0 0 0\n").unwrap();
    let broken = CubeFile::new(|color| color);
    std::fs::write(&broken.0, "LUT_3D_SIZE 17\n0 0 0\n").unwrap();
    rig.slots[0].files = broken.files();
    assert_eq!(rig.draw(), plain);
    let status = rig
        .mixer
        .effect_file_status(virtual_render::EffectFileKind::Lut, &broken.0);
    let Some(virtual_render::EffectFileStatus::Failed(problem)) = status else {
        panic!("{status:?}");
    };
    assert!(problem.contains("1 colors"), "{problem}");
}

#[test]
fn a_grade_on_a_deck_does_not_show_steps() {
    let Some(mut rig) = Rig::new() else { return };
    // One dark step of an 8-bit ramp, stretched by two grades in a patch:
    // darkened a lot and brought back.
    rig.put(0, |x, _| {
        [(x / 3) as u8 + 20; 4].map(|v| v).map(|v| v.max(1))
    });
    rig.put(0, |x, _| {
        let value = (x / 3) as u8 + 20;
        [value, value, value, 255]
    });
    let mut patch = DeckPatch::default();
    let down = patch.add("effect.color-studio", [0.0; 2]).unwrap();
    patch.insert_after(NodeId(1), down).unwrap();
    let up = patch.add("effect.color-studio", [0.0; 2]).unwrap();
    patch.insert_after(down, up).unwrap();
    rig.slots[0] = patched(patch, &[(down, "exposure", -4.0), (up, "exposure", 4.0)]);
    let drawn = rig.draw();
    for x in (1..EXTENT[0]).step_by(3) {
        let value = (x / 3) as u8 + 20;
        let got = at(&drawn, x, 50);
        assert!(near(got, [value; 3], 1), "{value} came back as {got:?}");
    }
}

fn patched(patch: DeckPatch, settings: &[(NodeId, &str, f32)]) -> DeckPackageSlot {
    DeckPackageSlot {
        package_id: PATCH_PACKAGE.to_owned(),
        parameters: settings
            .iter()
            .map(|(node, id, value)| EffectParameterValue {
                id: node_parameter(*node, id),
                value: *value,
            })
            .collect(),
        patch: Some(Arc::new(patch)),
        ..DeckPackageSlot::default()
    }
}

fn monochrome() -> DeckEffects {
    DeckEffects {
        saturation: 0.0,
        ..DeckEffects::default()
    }
}

#[test]
fn an_adjustment_treats_both_sides_of_the_crossfader_and_nothing_above() {
    let Some(mut rig) = Rig::new() else { return };
    rig.put(0, |_, _| [220, 40, 60, 255]);
    rig.put(1, |_, _| [30, 90, 230, 255]);
    // Deck D covers the right half, above the adjustment on deck C.
    rig.put(3, |x, _| [40, 200, 40, if x < 96 { 0 } else { 255 }]);
    rig.params.buses = [MixerBus::A, MixerBus::B, MixerBus::A, MixerBus::B];
    rig.params.crossfade_gains = [0.7, 0.3];
    rig.params.levels = [1.0, 1.0, 0.0, 0.0];
    let plain = rig.draw();
    rig.params.adjustments[2] = true;
    rig.params.levels = [1.0; 4];
    let neutral = {
        rig.params.levels[3] = 0.0;
        let drawn = rig.draw();
        rig.params.levels[3] = 1.0;
        drawn
    };
    assert!(
        near(at(&neutral, 20, 50), at(&plain, 20, 50), 1),
        "neutral changes nothing"
    );
    rig.params.effects[2] = monochrome();
    let drawn = rig.draw();
    let [r, g, b] = at(&drawn, 20, 50);
    assert!(r.abs_diff(g) <= 2 && g.abs_diff(b) <= 2, "{r} {g} {b}");
    let light = |[r, g, b]: [u8; 3]| luma([r, g, b].map(|v| decode(f32::from(v) / 255.0)));
    let (before, after) = (light(at(&plain, 20, 50)), light(at(&drawn, 20, 50)));
    assert!((before - after).abs() < 0.02, "{before} {after}");
    // Deck D is on the right bus: 0.3 of it covers 0.3 of deck B.
    let above = at(&drawn, 150, 50);
    assert!(
        above[1] > above[0] + 10,
        "deck D keeps its color: {above:?}"
    );

    // Half way, and pinned on top of everything.
    rig.params.levels[2] = 0.5;
    let half = at(&rig.draw(), 20, 50);
    assert!(half[0] > r && half[0] < at(&plain, 20, 50)[0], "{half:?}");
    rig.params.levels[2] = 1.0;
    rig.params.pinned_deck = Some(2);
    let [r, g, b] = at(&rig.draw(), 150, 50);
    assert!(r.abs_diff(g) <= 2 && g.abs_diff(b) <= 2, "{r} {g} {b}");

    // Placed and cropped, it treats a part of the frame and moves nothing.
    rig.params.pinned_deck = None;
    rig.params.levels[3] = 0.0;
    rig.params.transforms[2].crop[0] = 0.5;
    let drawn = rig.draw();
    assert!(near(at(&drawn, 20, 50), at(&plain, 20, 50), 1));
    let [r, g, b] = at(&drawn, 150, 50);
    assert!(r.abs_diff(g) <= 2 && g.abs_diff(b) <= 2, "{r} {g} {b}");
    rig.params.transforms[2] = Default::default();
    rig.params.transforms[2].scale = 0.5;
    let drawn = rig.draw();
    assert!(near(at(&drawn, 20, 50), at(&plain, 20, 50), 1));
    let [r, g, b] = at(&drawn, 96, 50);
    assert!(r.abs_diff(g) <= 2 && g.abs_diff(b) <= 2, "{r} {g} {b}");
    rig.params.transforms[2] = Default::default();

    // Bypassed, at zero or in the dark it does nothing.
    rig.params.bypassed[2] = true;
    rig.params.levels[3] = 0.0;
    assert!(near(at(&rig.draw(), 20, 50), at(&plain, 20, 50), 1));
}

#[test]
fn adjustments_stack_blend_and_run_packages() {
    let Some(mut rig) = Rig::new() else { return };
    rig.put(0, |_, _| [128, 128, 128, 255]);
    rig.params.levels = [1.0, 1.0, 1.0, 0.0];
    rig.params.adjustments = [false, true, true, false];
    rig.slots[1] = package("color-studio", &[("exposure", 1.0)]);
    rig.slots[2] = package("color-studio", &[("exposure", 1.0)]);
    let twice = decode(f32::from(at(&rig.draw(), 9, 9)[0]) / 255.0);
    let once = decode(128.0 / 255.0);
    assert!((twice / once - 4.0).abs() < 0.08, "{}", twice / once);
    rig.slots = Default::default();
    rig.params.levels[2] = 0.0;
    rig.params.blend_modes[1] = LayerBlendMode::Multiply;
    let squared = decode(f32::from(at(&rig.draw(), 9, 9)[0]) / 255.0);
    assert!((squared - once * once).abs() < 0.005, "{squared}");
}

#[test]
fn patch_nodes_mask_blend_and_reach_the_layers_below() {
    let Some(mut rig) = Rig::new() else { return };
    rig.put(0, |_, _| [200, 40, 40, 255]);
    rig.put(1, |_, _| [40, 40, 200, 255]);
    rig.params.levels = [1.0, 1.0, 0.0, 0.0];
    // The deck's blue on the left, cut by a shape; the picture below,
    // without its color, on the right.
    let mut patch = DeckPatch::default();
    let shape = patch.add("patch.shape", [0.0; 2]).unwrap();
    let mask = patch.add("patch.mask", [0.0; 2]).unwrap();
    let below = patch.add(PATCH_BELOW, [0.0; 2]).unwrap();
    let gray = patch.add("effect.color-studio", [0.0; 2]).unwrap();
    let blend = patch.add("patch.blend", [0.0; 2]).unwrap();
    let output = patch.output().unwrap();
    patch.connect(NodeId(1), mask, PATCH_IN).unwrap();
    patch.connect(shape, mask, "second").unwrap();
    patch.connect(below, gray, PATCH_IN).unwrap();
    patch.connect(gray, blend, PATCH_IN).unwrap();
    patch.connect(mask, blend, "second").unwrap();
    patch.connect(blend, output, PATCH_IN).unwrap();
    let settings = [
        (shape, "x", 0.25),
        (shape, "width", 0.5),
        (shape, "height", 1.5),
        (shape, "softness", 0.0),
        (gray, "saturation", 0.0),
    ];
    rig.slots[1] = patched(patch.clone(), &settings);
    let drawn = rig.draw();
    assert!(
        near(at(&drawn, 40, 50), [40, 40, 200], 1),
        "{:?}",
        at(&drawn, 40, 50)
    );
    let [r, g, b] = at(&drawn, 150, 50);
    assert!(r == g && g == b && r > 60, "{r} {g} {b}");
    assert_eq!(rig.mixer.patch_problem(1), None);

    // Looking at a node draws it even while the deck is off the air, and the
    // audience does not see it.
    rig.params.levels[1] = 0.0;
    rig.mixer.set_patch_preview(&rig.device, Some((1, mask)));
    let drawn = rig.draw();
    assert_eq!(at(&drawn, 40, 50), [200, 40, 40]);
    let preview = rig.mixer.patch_preview().unwrap().texture().clone();
    let size = [preview.width(), preview.height()];
    let mut readback = ProgramReadback::new(&rig.device, size);
    let mut encoder = rig.device.create_command_encoder(&Default::default());
    assert!(readback.capture(&mut encoder, &preview));
    rig.queue.submit([encoder.finish()]);
    let shown = read(&rig.device, &mut readback);
    let shown = |x: u32| shown[(size[1] / 2 * size[0] + x * size[0] / EXTENT[0]) as usize];
    assert!(near(shown(40), [40, 40, 200], 1), "{:?}", shown(40));
    let empty = shown(150);
    assert!(
        empty[0] == empty[2] && empty[0] < 80,
        "see-through: {empty:?}"
    );
    rig.mixer.set_patch_preview(&rig.device, None);

    // A patch that lost a package still shows the rest.
    let lost = patch.add("effect.nowhere", [0.0; 2]).unwrap();
    patch.insert_after(mask, lost).unwrap();
    rig.params.levels[1] = 1.0;
    rig.slots[1] = patched(patch, &settings);
    assert!(near(at(&rig.draw(), 40, 50), [40, 40, 200], 1));
    assert_eq!(
        DeckPatch::default().node(NodeId(1)).unwrap().kind,
        PATCH_PICTURE
    );
}

#[test]
fn a_patch_runs_an_effect_exactly_as_the_deck_does() {
    let Some(mut rig) = Rig::new() else { return };
    rig.put(0, |x, y| {
        let on = (x / 12 + y / 12) % 2 == 0;
        if on {
            [230, 160, 40, 255]
        } else {
            [20, 60, 90, 180]
        }
    });
    rig.slots[0] = package("chromatic-split", &[("amount", 14.0)]);
    rig.slots[0].mix = 0.7;
    let direct = rig.draw();
    let mut patch = DeckPatch::default();
    let node = patch.add("effect.chromatic-split", [0.0; 2]).unwrap();
    patch.insert_after(NodeId(1), node).unwrap();
    rig.slots[0] = patched(
        patch.clone(),
        &[(node, "amount", 14.0), (node, "-mix", 0.7)],
    );
    let nodes = rig.draw();
    let off = direct
        .iter()
        .zip(&nodes)
        .filter(|(a, b)| !near(**a, **b, 1));
    assert_eq!(off.count(), 0);
    // Dry, the patch is not there.
    rig.slots[0].mix = 0.0;
    let dry = rig.draw();
    rig.slots[0] = DeckPackageSlot::default();
    assert_eq!(dry, rig.draw());
}
