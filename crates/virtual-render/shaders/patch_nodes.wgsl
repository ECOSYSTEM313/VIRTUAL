// The nodes of a deck patch that are not effect packages. They share the
// packages' bindings and settings block. Pictures are linear light with
// straight alpha; colors the operator sets are encoded values.
//
// `blend.wgsl` is put in front of this file.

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

@group(0) @binding(0) var picture_sampler: sampler;
@group(0) @binding(1) var first: texture_2d<f32>;
@group(0) @binding(2) var second: texture_2d<f32>;
@group(0) @binding(3) var<uniform> globals: Globals;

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

const SECOND_CONNECTED = 8u;
const REC709 = vec3(0.2126, 0.7152, 0.0722);

fn parameter(index: u32) -> f32 {
    return globals.parameters[index / 4u][index % 4u];
}

fn choice(index: u32) -> u32 {
    return u32(round(parameter(index)));
}

fn has_second() -> bool {
    return (globals.resources & SECOND_CONNECTED) != 0u;
}

fn aspect() -> vec2<f32> {
    return vec2(globals.texel_size.y / globals.texel_size.x, 1.0);
}

fn decode(encoded: vec3<f32>) -> vec3<f32> {
    let color = clamp(encoded, vec3(0.0), vec3(1.0));
    return select(pow((color + 0.055) / 1.055, vec3(2.4)), color / 12.92, color <= vec3(0.04045));
}

fn encode(linear: vec3<f32>) -> vec3<f32> {
    let color = clamp(linear, vec3(0.0), vec3(1.0));
    return select(1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, color * 12.92, color <= vec3(0.0031308));
}

fn rotate(point: vec2<f32>, turns: f32) -> vec2<f32> {
    let sine = sin(turns * TAU);
    let cosine = cos(turns * TAU);
    return vec2(cosine * point.x + sine * point.y, cosine * point.y - sine * point.x);
}

fn premultiplied(picture: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    let color = textureSampleLevel(picture, picture_sampler, uv, 0.0);
    return vec4(color.rgb * color.a, color.a);
}

fn straight(color: vec4<f32>) -> vec4<f32> {
    return vec4(color.rgb / max(color.a, 0.00001), color.a);
}

// Mode, amount.
@fragment
fn fs_blend(input: VertexOutput) -> @location(0) vec4<f32> {
    let back = premultiplied(first, input.uv);
    if !has_second() {
        return straight(back);
    }
    let front = textureSampleLevel(second, picture_sampler, input.uv, 0.0);
    return straight(composite(back, front, parameter(1u), choice(0u)));
}

// Channel, invert, black point, white point, amount.
@fragment
fn fs_mask(input: VertexOutput) -> @location(0) vec4<f32> {
    let picture = textureSampleLevel(first, picture_sampler, input.uv, 0.0);
    if !has_second() {
        return picture;
    }
    let color = textureSampleLevel(second, picture_sampler, input.uv, 0.0);
    let encoded = encode(color.rgb * color.a);
    var values = array<f32, 5>(dot(encoded, REC709), color.a, encoded.r, encoded.g, encoded.b);
    var mask = values[min(choice(0u), 4u)];
    let low = parameter(2u);
    mask = clamp((mask - low) / max(parameter(3u) - low, 0.001), 0.0, 1.0);
    if choice(1u) != 0u {
        mask = 1.0 - mask;
    }
    return vec4(picture.rgb, picture.a * mix(1.0, mask, parameter(4u)));
}

// Position X and Y, size, rotation, outside.
@fragment
fn fs_transform(input: VertexOutput) -> @location(0) vec4<f32> {
    let moved = (input.uv - 0.5 - vec2(parameter(0u), parameter(1u)) * 0.5) * aspect();
    var uv = rotate(moved, parameter(3u)) / max(parameter(2u), 0.01) / aspect() + 0.5;
    switch choice(4u) {
        case 0u: {
            if any(uv < vec2(0.0)) || any(uv > vec2(1.0)) {
                return vec4(0.0);
            }
        }
        case 1u: { uv = fract(uv); }
        case 2u: { uv = 1.0 - abs(fract(uv * 0.5) * 2.0 - 1.0); }
        default: { uv = clamp(uv, vec2(0.0), vec2(1.0)); }
    }
    return textureSampleLevel(first, picture_sampler, uv, 0.0);
}

// Radius in lines of a 1080-line picture.
@fragment
fn fs_soften(input: VertexOutput) -> @location(0) vec4<f32> {
    let radius = parameter(0u);
    if radius < 0.05 {
        return textureSampleLevel(first, picture_sampler, input.uv, 0.0);
    }
    let lines = vec2(radius / 1080.0) / aspect();
    // Turning the pattern per pixel trades its rings for fine grain.
    let turn = fract(52.9829189 * fract(dot(input.position.xy, vec2(0.06711056, 0.00583715)))) * TAU;
    var sum = vec4(0.0);
    var weights = 0.0;
    for (var tap = 0u; tap < 48u; tap += 1u) {
        let share = (f32(tap) + 0.5) / 48.0;
        let angle = f32(tap) * 2.39996323 + turn;
        let weight = exp(-2.0 * share);
        sum += premultiplied(first, input.uv + vec2(cos(angle), sin(angle)) * sqrt(share) * lines) * weight;
        weights += weight;
    }
    return straight(sum / weights);
}

// Red, green, blue, opacity.
@fragment
fn fs_color(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4(decode(vec3(parameter(0u), parameter(1u), parameter(2u))), parameter(3u));
}

// Shape, angle, center X and Y, size, first and second color.
@fragment
fn fs_gradient(input: VertexOutput) -> @location(0) vec4<f32> {
    let from_center = (input.uv - vec2(parameter(2u), parameter(3u))) * aspect();
    let size = max(parameter(4u), 0.001);
    var at: f32;
    if choice(0u) == 0u {
        at = rotate(from_center, parameter(1u)).x / size + 0.5;
    } else {
        at = length(from_center) / size;
    }
    let start = vec3(parameter(5u), parameter(6u), parameter(7u));
    let end = vec3(parameter(8u), parameter(9u), parameter(10u));
    return vec4(decode(mix(start, end, smoothstep(0.0, 1.0, at))), 1.0);
}

fn hash(cell: vec3<i32>) -> f32 {
    var h = bitcast<vec3<u32>>(cell) * vec3(1597334673u, 3812015801u, 2798796415u);
    var n = (h.x ^ h.y ^ h.z) * 1597334673u;
    n = (n ^ (n >> 15u)) * 2246822519u;
    return f32(n >> 8u) / 16777215.0;
}

fn value_noise(point: vec3<f32>) -> f32 {
    let cell = vec3<i32>(floor(point));
    let part = fract(point);
    let ease = part * part * (3.0 - 2.0 * part);
    var sum = 0.0;
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let step = vec3<i32>(vec3(corner & 1u, corner >> 1u & 1u, corner >> 2u));
        let weight = mix(1.0 - ease, ease, vec3<f32>(step));
        sum += hash(cell + step) * weight.x * weight.y * weight.z;
    }
    return sum;
}

// Size, detail, speed, contrast, brightness, seed.
@fragment
fn fs_noise(input: VertexOutput) -> @location(0) vec4<f32> {
    // The hashes repeat far away; an hour of show stays well inside.
    var point = vec3(
        (input.uv - 0.5) * aspect() / max(parameter(0u), 0.005),
        globals.time_seconds * parameter(2u),
    ) + vec3(parameter(5u) * 17.0, parameter(5u) * 31.0, 0.0);
    var sum = 0.0;
    var weight = 0.5;
    var weights = 0.0;
    for (var octave = 0u; octave < clamp(choice(1u), 1u, 6u); octave += 1u) {
        sum += value_noise(point) * weight;
        weights += weight;
        weight *= 0.5;
        point = point * 2.03 + 11.7;
    }
    let value = clamp((sum / weights - 0.5) * parameter(3u) + 0.5 + parameter(4u), 0.0, 1.0);
    return vec4(decode(vec3(value)), 1.0);
}

// Shape, center X and Y, width, height, rotation, softness, invert.
@fragment
fn fs_shape(input: VertexOutput) -> @location(0) vec4<f32> {
    let from_center = abs(rotate((input.uv - vec2(parameter(1u), parameter(2u))) * aspect(), parameter(5u)));
    let half_size = max(vec2(parameter(3u) * aspect().x, parameter(4u)) * 0.5, vec2(0.0005));
    var outside: f32;
    if choice(0u) == 0u {
        let beyond = from_center - half_size;
        outside = length(max(beyond, vec2(0.0))) + min(max(beyond.x, beyond.y), 0.0);
    } else {
        outside = (length(from_center / half_size) - 1.0) * min(half_size.x, half_size.y);
    }
    var inside = clamp(0.5 - outside / max(parameter(6u), globals.texel_size.y), 0.0, 1.0);
    if choice(7u) != 0u {
        inside = 1.0 - inside;
    }
    return vec4(1.0, 1.0, 1.0, inside);
}

/// The end of a patch: `first` is the deck's picture, `second` the result.
@fragment
fn fs_output(input: VertexOutput) -> @location(0) vec4<f32> {
    let dry = premultiplied(first, input.uv);
    var wet = vec4(0.0);
    if has_second() {
        wet = premultiplied(second, input.uv);
    }
    return straight(mix(dry, wet, clamp(globals.mix_amount, 0.0, 1.0)));
}

/// `first` over squares that show where it is see-through.
@fragment
fn fs_preview(input: VertexOutput) -> @location(0) vec4<f32> {
    let square = vec2<u32>(input.position.xy) / 10u;
    let ground = select(0.03, 0.06, ((square.x + square.y) & 1u) == 1u);
    let color = premultiplied(first, input.uv);
    return vec4(color.rgb + ground * (1.0 - color.a), 1.0);
}
