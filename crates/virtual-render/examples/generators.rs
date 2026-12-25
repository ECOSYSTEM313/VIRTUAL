//! Times every generator on the processor and on the graphics card, at 1080p.
//!
//! `cargo run --release -p virtual-render --example generators -- [decks] [processor|card]`
//!
//! Prints the milliseconds between finished frames when each deck draws as
//! fast as it can. That many painters draw at the same time, as in a show, so
//! 16.7 is the limit for 60 fps on every deck. Naming one of the two runs it
//! alone, to compare the processor time they use.

use std::time::Instant;

use virtual_generate::{
    Generator, GeneratorInput, GeneratorSettings, RecursivePattern, starting_look,
};
use virtual_render::GeneratorCanvas;

const FRAMES: usize = 30;
/// Building shapes, textures and pipelines is not part of the pace.
const WARM_UP: usize = 4;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let decks: usize = arguments
        .next()
        .and_then(|decks| decks.parse().ok())
        .unwrap_or(1);
    let only = arguments.next();
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter =
        pollster::block_on(instance.request_adapter(&Default::default())).expect("a graphics card");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default())).expect("a device");
    let canvas = GeneratorCanvas::new(&device, &queue);
    println!(
        "{} · 1920×1080 · {decks} at once · ms per frame",
        adapter.get_info().name
    );
    println!("{:<28}{:>12}{:>12}", "", "processor", "card");
    for pattern in RecursivePattern::ALL {
        let current = GeneratorSettings {
            resolution: [1920, 1080],
            ..Default::default()
        };
        let look = starting_look(pattern, &current);
        print!("{:<28}", pattern.label());
        for (name, on_card) in [("processor", false), ("card", true)] {
            if only.as_ref().is_some_and(|only| only != name) {
                print!("{:>12}", "–");
                continue;
            }
            let slowest = std::thread::scope(|scope| {
                let decks: Vec<_> = (0..decks)
                    .map(|_| scope.spawn(|| pace(&canvas, &look, on_card)))
                    .collect();
                decks
                    .into_iter()
                    .map(|deck| deck.join().unwrap())
                    .fold(0.0, f64::max)
            });
            print!("{slowest:>12.2}");
        }
        println!();
    }
}

fn pace(canvas: &GeneratorCanvas, settings: &GeneratorSettings, on_card: bool) -> f64 {
    let mut generator = Generator::new(settings.clone());
    let mut painter = canvas.painter().expect("a painter");
    let mut pixels = vec![0; 1920 * 1080 * 4];
    let mut started = Instant::now();
    for frame in 0..WARM_UP + FRAMES {
        if frame == WARM_UP {
            started = Instant::now();
        }
        let time = frame as f64 / 60.0;
        let input = GeneratorInput::demo(time);
        if on_card {
            // The painter itself waits when the card falls behind.
            generator.render_with(time, input, |picture| {
                painter.paint(picture, None).expect("paint").1
            });
        } else {
            generator.render(time, input, &mut pixels);
        }
    }
    started.elapsed().as_secs_f64() * 1000.0 / FRAMES as f64
}
