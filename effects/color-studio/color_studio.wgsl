// Color Studio: a grade in one pass.
//
// Colors arrive as linear light with straight alpha. Exposure and white
// balance work on light; everything after them works on the encoded values a
// scope shows. The order is the order of the controls, and the lookup table
// comes last. `tests/grading.rs` holds the same formulas in Rust.

struct Globals {
    direction: vec2<f32>,
    texel_size: vec2<f32>,
    radius: f32,
    mix_amount: f32,
    mode: u32,
    feedback: f32,
    time_seconds: f32,
    parameter_count: u32,
    pass_index: u32,
    pass_count: u32,
    parameters: array<vec4<f32>, 8>,
    history_valid: u32,
    deck_index: u32,
    source_extent: vec2<u32>,
    composition_extent: vec2<u32>,
    resources: u32,
}

@group(0) @binding(0) var effect_sampler: sampler;
@group(0) @binding(1) var original_texture: texture_2d<f32>;
@group(0) @binding(3) var<uniform> globals: Globals;
@group(0) @binding(8) var color_table: texture_3d<f32>;

const HAS_LUT = 4u;
const REC709 = vec3(0.2126, 0.7152, 0.0722);

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let corner = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    var output: VertexOutput;
    output.position = vec4(corner * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    output.uv = corner;
    return output;
}

fn parameter(index: u32) -> f32 {
    return globals.parameters[index / 4u][index % 4u];
}

/// The sRGB curve, carried on above white so that a later stage can bring
/// highlights back.
fn encode(linear: vec3<f32>) -> vec3<f32> {
    let color = max(linear, vec3(0.0));
    return select(1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, color * 12.92, color <= vec3(0.0031308));
}

fn decode(encoded: vec3<f32>) -> vec3<f32> {
    let color = clamp(encoded, vec3(0.0), vec3(1.0));
    return select(pow((color + 0.055) / 1.055, vec3(2.4)), color / 12.92, color <= vec3(0.04045));
}

/// Three color offsets and the level that moves all of them.
fn wheel(first: u32) -> vec3<f32> {
    return vec3(parameter(first), parameter(first + 1u), parameter(first + 2u)) + parameter(first + 3u);
}

fn grade(linear: vec3<f32>) -> vec3<f32> {
    // Exposure in stops, then white balance at the same brightness.
    let warmth = parameter(1u) * 0.4;
    var balance = exp2(vec3(warmth, -parameter(2u) * 0.3, -warmth));
    balance /= dot(balance, REC709);
    var color = encode(linear * exp2(parameter(0u)) * balance);

    // Gain holds black, lift holds white, gamma holds both.
    color *= exp2(wheel(17u));
    color += wheel(9u) * (1.0 - color);
    color = pow(max(color, vec3(0.0)), exp2(-wheel(13u)));

    let pivot = parameter(4u);
    color = max((color - pivot) * parameter(3u) + pivot, vec3(0.0));

    // Neither end of the scale moves, and dark never passes bright.
    let light = clamp(dot(color, REC709), 0.0, 1.0);
    let dark = 1.0 - light;
    let moved = light + parameter(7u) * light * dark * dark * dark
        + parameter(8u) * light * light * light * dark;
    color *= moved / max(light, 0.0001);

    // Vibrance leaves colors alone that are strong already.
    let strength = clamp(max(max(color.r, color.g), color.b) - min(min(color.r, color.g), color.b), 0.0, 1.0);
    let saturation = max(parameter(5u) * (1.0 + parameter(6u) * (1.0 - strength)), 0.0);
    color = mix(vec3(dot(color, REC709)), color, saturation);

    let turn = parameter(21u) * 6.2831853;
    if turn != 0.0 {
        let luma = dot(color, REC709);
        let blue = (color.b - luma) / 1.8556;
        let red = (color.r - luma) / 1.5748;
        let turned = vec2(blue * cos(turn) - red * sin(turn), blue * sin(turn) + red * cos(turn));
        let r = luma + turned.y * 1.5748;
        let b = luma + turned.x * 1.8556;
        color = vec3(r, (luma - 0.2126 * r - 0.0722 * b) / 0.7152, b);
    }
    color = clamp(color, vec3(0.0), vec3(1.0));

    if (globals.resources & HAS_LUT) != 0u {
        // Entries sit in the middle of texels.
        let size = f32(textureDimensions(color_table).x);
        let at = (color * (size - 1.0) + 0.5) / size;
        color = mix(color, textureSampleLevel(color_table, effect_sampler, at, 0.0).rgb, parameter(22u));
    }
    return decode(color);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let original = textureSampleLevel(original_texture, effect_sampler, input.uv, 0.0);
    return vec4(mix(original.rgb, grade(original.rgb), clamp(globals.mix_amount, 0.0, 1.0)), original.a);
}
