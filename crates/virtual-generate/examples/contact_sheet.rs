//! Renders every pattern, then every ready-made look, into one BMP contact
//! sheet and prints per-pattern timing at a performance resolution.
//!
//! `cargo run --release -p virtual-generate --example contact_sheet -- out.bmp`
//!
//! Add `plain` to draw the patterns with default settings instead of their
//! own starting looks.

use std::time::Instant;

use virtual_generate::{
    Generator, GeneratorInput, GeneratorSettings, LOOKS, RecursivePattern, starting_look,
};

const TILE: [u32; 2] = [480, 270];
const COLUMNS: u32 = 4;

/// Frames of movement before a tile is taken, so particles and chemistry
/// have developed.
const WARM_UP: u32 = 240;

fn main() -> std::io::Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "contact_sheet.bmp".to_owned());
    let plain = std::env::args().nth(2).is_some_and(|mode| mode == "plain");
    let base = GeneratorSettings {
        resolution: TILE,
        transparent: false,
        ..GeneratorSettings::default()
    };
    let mut tiles: Vec<(&str, GeneratorSettings)> = RecursivePattern::ALL
        .into_iter()
        .map(|pattern| {
            let settings = if plain {
                GeneratorSettings {
                    pattern,
                    rotate_speed: 0.0,
                    tilt: -0.2,
                    ..base.clone()
                }
            } else {
                starting_look(pattern, &base)
            };
            (pattern.label(), settings)
        })
        .collect();
    if !plain {
        tiles.extend(LOOKS.iter().map(|look| (look.name, look.settings(&base))));
    }
    let rows = (tiles.len() as u32).div_ceil(COLUMNS);
    let [sheet_w, sheet_h] = [TILE[0] * COLUMNS, TILE[1] * rows];
    let mut sheet = vec![0u8; (sheet_w * sheet_h * 4) as usize];

    // Pictures don't depend on speed, so they share the machine.
    let queue = std::sync::Mutex::new(tiles.iter().enumerate());
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().unwrap().next();
                    let Some((index, (_, settings))) = next else {
                        break;
                    };
                    let mut generator = Generator::new(settings.clone());
                    let mut tile = vec![0u8; (TILE[0] * TILE[1] * 4) as usize];
                    let still = settings.pattern.is_shape() && plain;
                    for frame in 0..if still { 1 } else { WARM_UP } {
                        let seconds = f64::from(frame) / 60.0;
                        generator.render(seconds, GeneratorInput::demo(seconds), &mut tile);
                    }
                    done.lock().unwrap().push((index as u32, tile));
                }
            });
        }
    });
    for (index, tile) in done.into_inner().unwrap() {
        let (col, row) = (index % COLUMNS, index / COLUMNS);
        for y in 0..TILE[1] {
            let src = (y * TILE[0] * 4) as usize;
            let dst = (((row * TILE[1] + y) * sheet_w + col * TILE[0]) * 4) as usize;
            sheet[dst..dst + (TILE[0] * 4) as usize]
                .copy_from_slice(&tile[src..src + (TILE[0] * 4) as usize]);
        }
    }

    // One at a time, so the figures are not each other's.
    for (name, settings) in &tiles {
        for (label, depth) in [("default", settings.depth), ("max", 1.0)] {
            let mut generator = Generator::new(GeneratorSettings {
                depth,
                resolution: [1280, 720],
                ..settings.clone()
            });
            let mut frame = vec![0u8; 1280 * 720 * 4];
            generator.render(0.0, GeneratorInput::demo(0.0), &mut frame);
            let first = generator.stats();
            let mut times: Vec<f64> = (1..=15)
                .map(|i| {
                    let seconds = f64::from(i) / 60.0;
                    let started = Instant::now();
                    generator.render(seconds, GeneratorInput::demo(seconds), &mut frame);
                    started.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(f64::total_cmp);
            let per_frame = times[times.len() / 2];
            println!(
                "{name:<24} {label:<7} depth {:>2}/{:<2} {:>7} segs  gen {:>6.2} ms  frame {:>6.2} ms",
                first.depth,
                first.requested_depth,
                first.segments,
                first.generate_micros as f64 / 1000.0,
                per_frame,
            );
        }
    }
    write_bmp(&path, sheet_w, sheet_h, &sheet)
}

fn write_bmp(path: &str, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    let row = width * 3;
    let padded = row.div_ceil(4) * 4;
    let size = 54 + padded * height;
    let mut out = Vec::with_capacity(size as usize);
    out.extend(b"BM");
    out.extend(size.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend(54u32.to_le_bytes());
    out.extend(40u32.to_le_bytes());
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.extend([0u8; 24]);
    for y in (0..height).rev() {
        for x in 0..width {
            let p = ((y * width + x) * 4) as usize;
            out.extend([rgba[p + 2], rgba[p + 1], rgba[p]]);
        }
        out.extend(std::iter::repeat_n(0u8, (padded - row) as usize));
    }
    std::fs::write(path, out)
}
