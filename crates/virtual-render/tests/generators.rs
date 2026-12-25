//! The graphics card has to draw what the processor draws.

use virtual_generate::{
    Generator, GeneratorInput, GeneratorSettings, LOOKS, RecursivePattern, starting_look,
};
use virtual_media::{TextureFrame, VideoFramePayload};
use virtual_render::{FourDeckCompositor, GeneratorCanvas};

const EXTENT: [u32; 2] = [320, 180];

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

/// The last of a few frames, drawn both ways.
fn both(canvas: &GeneratorCanvas, settings: &GeneratorSettings, frames: usize) -> [Vec<u8>; 2] {
    let [width, height] = settings.resolution;
    let mut out = [(); 2].map(|()| vec![0; (width * height * 4) as usize]);
    let mut painter = canvas.painter().expect("a painter");
    let mut processor = Generator::new(settings.clone());
    let mut card = Generator::new(settings.clone());
    for frame in 0..frames {
        let time = frame as f64 / 30.0;
        let input = GeneratorInput::demo(time);
        processor.render(time, input, &mut out[0]);
        card.render_with(time, input, |picture| {
            painter.paint(picture, Some(&mut out[1])).expect("paint").1
        });
        assert!(card.stats().graphics_card && !processor.stats().graphics_card);
    }
    out
}

/// Mean difference, and the share of bytes that are visibly off, over black.
fn apart([a, b]: &[Vec<u8>; 2]) -> (f64, f64) {
    let (mut sum, mut off) = (0.0, 0.0);
    for (a, b) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        for channel in 0..3 {
            let over_black = |pixel: &[u8]| f64::from(pixel[channel]) * f64::from(pixel[3]) / 255.0;
            let difference = (over_black(a) - over_black(b)).abs();
            sum += difference;
            off += f64::from(u8::from(difference > 12.0));
        }
    }
    let count = a.len() as f64 * 0.75;
    (sum / count, off / count)
}

fn compare(
    name: &str,
    canvas: &GeneratorCanvas,
    settings: &GeneratorSettings,
    frames: usize,
) -> bool {
    let pictures = both(canvas, settings, frames);
    let lit = pictures[1].chunks_exact(4).filter(|p| p[3] > 0).count();
    let (mean, off) = apart(&pictures);
    let agree = lit > 50 && mean < 0.75 && off < 0.005;
    if !agree || std::env::var_os("VIRTUAL_COMPARE").is_some() {
        eprintln!(
            "{} {name}: mean {mean:.3}, {:.3} % off, {lit} lit",
            if agree { "ok " } else { "BAD" },
            off * 100.0
        );
    }
    agree
}

#[test]
fn every_pattern_and_look_matches_the_processor() {
    let Some((device, queue)) = device() else {
        eprintln!("no GPU adapter; skipping generator comparison");
        return;
    };
    let canvas = GeneratorCanvas::new(&device, &queue);
    let current = GeneratorSettings {
        resolution: EXTENT,
        ..Default::default()
    };
    let mut wrong = Vec::new();
    for pattern in RecursivePattern::ALL {
        let plain = GeneratorSettings {
            pattern,
            audio_amount: 0.6,
            ..current.clone()
        };
        if !compare(pattern.label(), &canvas, &plain, 3) {
            wrong.push(pattern.label());
        }
        if !compare(
            &format!("{} look", pattern.label()),
            &canvas,
            &starting_look(pattern, &current),
            3,
        ) {
            wrong.push(pattern.label());
        }
    }
    for look in LOOKS {
        if !compare(look.name, &canvas, &look.settings(&current), 3) {
            wrong.push(look.name);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn every_control_matches_the_processor() {
    let Some((device, queue)) = device() else {
        eprintln!("no GPU adapter; skipping generator comparison");
        return;
    };
    let canvas = GeneratorCanvas::new(&device, &queue);
    let base = GeneratorSettings {
        pattern: RecursivePattern::TorusKnot,
        resolution: EXTENT,
        ..Default::default()
    };
    let with = |change: &dyn Fn(&mut GeneratorSettings)| {
        let mut settings = base.clone();
        change(&mut settings);
        settings
    };
    let cases = [
        ("trails", with(&|s| s.trails = 0.9)),
        ("thick lines", with(&|s| s.line_width = 5.5)),
        ("thin lines", with(&|s| s.line_width = 0.5)),
        ("far zoom", with(&|s| s.zoom = 0.3)),
        ("near zoom", with(&|s| s.zoom = 3.0)),
        ("glow", with(&|s| s.glow = 1.0)),
        ("opaque", with(&|s| s.transparent = false)),
        ("half revealed", with(&|s| s.reveal = 0.5)),
        ("depth fade", with(&|s| s.depth_fade = 1.0)),
        (
            "echoes and tracing",
            with(&|s| {
                s.echo_copies = 7.0;
                s.echo_x = 0.3;
                s.trace_length = 0.4;
                s.trace_heads = 3.0;
                s.trace_speed = 0.3;
                s.trace_spread = 0.7;
            }),
        ),
        (
            "kaleidoscope",
            with(&|s| {
                s.kaleidoscope = 5.0;
                s.glow = 0.5;
            }),
        ),
        ("portrait", with(&|s| s.resolution = [90, 160])),
        (
            "spinning field",
            with(&|s| {
                s.pattern = RecursivePattern::Plasma;
                s.spin_speed = 0.8;
                s.zoom = 1.7;
                s.reveal = 0.6;
                s.trails = 0.8;
            }),
        ),
        (
            "odd size",
            with(&|s| (s.resolution, s.glow) = ([323, 181], 0.7)),
        ),
    ];
    let wrong: Vec<_> = cases
        .iter()
        .filter(|(name, settings)| !compare(name, &canvas, settings, 5))
        .map(|(name, _)| *name)
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The mixer shows the texture, and it is drawn over only once let go.
#[test]
fn finished_textures_are_reused_only_when_nobody_holds_them() {
    let Some((device, queue)) = device() else {
        eprintln!("no GPU adapter; skipping generator textures");
        return;
    };
    let canvas = GeneratorCanvas::new(&device, &queue);
    let mut painter = canvas.painter().unwrap();
    let mut generator = Generator::new(GeneratorSettings {
        resolution: EXTENT,
        ..Default::default()
    });
    let mut time = 0.0;
    let mut paint = || {
        let mut texture = None;
        generator.render_with(time, GeneratorInput::default(), |picture| {
            let (handle, painted) = painter.paint(picture, None).unwrap();
            texture = Some(handle);
            painted
        });
        time += 1.0 / 60.0;
        texture.unwrap()
    };
    let address = |texture: &std::sync::Arc<dyn std::any::Any + Send + Sync>| {
        std::sync::Arc::as_ptr(texture).cast::<()>() as usize
    };
    let first = paint();
    let second = paint();
    assert_ne!(address(&first), address(&second));

    let mut mixer = FourDeckCompositor::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb);
    let show = |mixer: &mut FourDeckCompositor, texture| {
        mixer.upload(
            &device,
            &queue,
            2,
            &VideoFramePayload::Texture(TextureFrame {
                extent: EXTENT,
                texture,
                pixels: None,
            }),
        )
    };
    let shown = address(&first);
    show(&mut mixer, first).unwrap();
    let freed = address(&second);
    drop(second);
    for _ in 0..3 {
        let next = paint();
        assert_eq!(address(&next), freed, "never the one on screen");
    }
    show(&mut mixer, paint()).unwrap();
    assert_eq!(address(&paint()), shown, "back from the mixer");
    assert!(show(&mut mixer, std::sync::Arc::new(1u8)).is_err());
}
