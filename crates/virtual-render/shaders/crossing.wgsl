// Mixes finished composites in linear light, one per side of a transition.
// Each side is added to a float target, weighted by how much of it shows at
// the pixel; the sum is then written to the program.

struct Crossing {
    // x: shape, y: progress, z: 1 when this composite holds the incoming
    // picture, w: width of a wipe's soft edge.
    decks: array<vec4<f32>, 4>,
    extent: vec2<f32>,
    count: u32,
    padding: u32,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> crossing: Crossing;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

// How much of the incoming picture shows at a point, in fractions of the
// frame from the top left.
fn incoming(shape: u32, progress: f32, softness: f32, point: vec2<f32>) -> f32 {
    var along = 0.0;
    switch shape {
        case 1u: { along = point.x; }
        case 2u: { along = 1.0 - point.x; }
        case 3u: { along = point.y; }
        case 4u: { along = 1.0 - point.y; }
        default: { return progress; }
    }
    let edge = progress * (1.0 + softness);
    return clamp((edge - along) / softness, 0.0, 1.0);
}

@fragment
fn fs_side(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    var weight = 1.0;
    for (var index = 0u; index < crossing.count; index += 1u) {
        let deck = crossing.decks[index];
        let share = incoming(u32(deck.x), deck.y, deck.w, position.xy / crossing.extent);
        weight *= select(1.0 - share, share, deck.z > 0.5);
    }
    let color = textureLoad(picture, vec2<i32>(position.xy), 0);
    return vec4<f32>(color.rgb * weight, color.a * weight);
}

@fragment
fn fs_sum(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(picture, vec2<i32>(position.xy), 0);
}
