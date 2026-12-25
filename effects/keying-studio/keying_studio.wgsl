// Keying Studio: one deck picture in, the same picture with a matte out.
//
// Colors arrive as linear light with straight alpha. Keys and spill are worked
// out on the encoded values, the numbers a color picker shows, because screens
// are lit and judged by eye. Mixing the edge back apart is done in linear
// light. `tests/keying.rs` holds the same formulas in Rust and compares them.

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
/// What the audience sees under this deck.
@group(0) @binding(6) var layers_below: texture_2d<f32>;
@group(0) @binding(7) var clean_plate: texture_2d<f32>;

const HAS_BELOW = 1u;
const HAS_PLATE = 2u;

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

const VIEW_RESULT = 0u;
const VIEW_KEY_MATTE = 1u;
const VIEW_FINISHED_MATTE = 2u;
const VIEW_CLEANED = 3u;

const METHOD_CHROMA = 0u;
const METHOD_RGB = 1u;
const METHOD_DARK = 2u;
const METHOD_PLATE = 4u;

const REC709 = vec3(0.2126, 0.7152, 0.0722);
/// Samples of the matte around a pixel while shrinking, growing or feathering.
const MATTE_TAPS = 48u;
/// Samples of the light around a pixel.
const WRAP_TAPS = 40u;

fn parameter(index: u32) -> f32 {
    return globals.parameters[index / 4u][index % 4u];
}

fn choice(index: u32) -> u32 {
    return u32(round(parameter(index)));
}

fn encode(linear: vec3<f32>) -> vec3<f32> {
    let color = clamp(linear, vec3(0.0), vec3(1.0));
    return select(
        1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055,
        color * 12.92,
        color <= vec3(0.0031308),
    );
}

fn decode(encoded: vec3<f32>) -> vec3<f32> {
    let color = clamp(encoded, vec3(0.0), vec3(1.0));
    return select(
        pow((color + 0.055) / 1.055, vec3(2.4)),
        color / 12.92,
        color <= vec3(0.04045),
    );
}

fn key_color() -> vec3<f32> {
    return vec3(parameter(2u), parameter(3u), parameter(4u));
}

/// Blue and red difference: the color without its brightness.
fn chroma(color: vec3<f32>) -> vec2<f32> {
    let luma = dot(color, REC709);
    return vec2((color.b - luma) / 1.8556, (color.r - luma) / 1.5748);
}

/// How much of a pixel to keep, from its color alone.
fn key_matte(color: vec3<f32>) -> f32 {
    let method = choice(1u);
    let tolerance = parameter(5u);
    let softness = max(parameter(6u), 0.0001);
    if method == METHOD_CHROMA {
        let away = distance(chroma(color), chroma(key_color()));
        return smoothstep(tolerance, tolerance + softness, away);
    }
    if method == METHOD_RGB {
        let away = distance(color, key_color()) / sqrt(3.0);
        return smoothstep(tolerance, tolerance + softness, away);
    }
    let luma = dot(color, REC709);
    if method == METHOD_DARK {
        return smoothstep(tolerance, tolerance + softness, luma);
    }
    return smoothstep(tolerance, tolerance + softness, 1.0 - luma);
}

/// Pushes nearly gone areas to nothing and nearly solid ones to solid.
fn clean(matte: f32) -> f32 {
    let low = parameter(7u);
    let high = max(1.0 - parameter(8u), low + 0.001);
    return clamp((matte - low) / (high - low), 0.0, 1.0);
}

/// How much of a pixel to keep because it is not in the clean plate. Cameras
/// are noisy, so both are compared over a few pixels.
fn plate_matte(uv: vec2<f32>) -> f32 {
    if (globals.resources & HAS_PLATE) == 0u {
        return 1.0;
    }
    let line = one_line();
    var difference = vec3(0.0);
    for (var tap = 0u; tap < 5u; tap += 1u) {
        var steps = array<vec2<f32>, 5>(vec2(0.0), vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0));
        let near = uv + steps[tap] * line;
        difference += encode(textureSampleLevel(original_texture, effect_sampler, near, 0.0).rgb)
            - encode(textureSampleLevel(clean_plate, effect_sampler, near, 0.0).rgb);
    }
    difference /= 5.0;
    // A shadow changes brightness and leaves the color be.
    let away = length(vec3(chroma(difference), dot(difference, REC709) * (1.0 - parameter(26u))));
    let tolerance = parameter(5u);
    return smoothstep(tolerance, tolerance + max(parameter(6u), 0.0001), away);
}

/// One line of a 1080-line picture, in texture coordinates.
fn one_line() -> vec2<f32> {
    return globals.texel_size / globals.texel_size.y / 1080.0;
}

fn matte_at(uv: vec2<f32>) -> f32 {
    if choice(1u) == METHOD_PLATE {
        return plate_matte(uv);
    }
    return key_matte(encode(textureSampleLevel(original_texture, effect_sampler, uv, 0.0).rgb));
}

fn cleaned_matte_at(uv: vec2<f32>) -> f32 {
    return clean(matte_at(uv));
}

/// The cleaned matte with its edge moved and softened. The share of a disc
/// that is solid tells how far its centre is from the edge, so one pass can do
/// both. Sizes are pixels of a 1080-line picture, the same at any resolution.
fn shaped_matte(uv: vec2<f32>, centre: f32) -> f32 {
    let grow = parameter(9u);
    let feather = parameter(10u);
    if abs(grow) < 0.01 && feather < 0.01 {
        return centre;
    }
    let soft = max(feather, 0.75);
    let radius = abs(grow) + soft;
    let lines = one_line();
    // Most of a picture is nowhere near an edge. Twelve samples just outside
    // the disc see every straight edge that crosses it; where they all agree
    // with a clear or solid centre there is nothing to move.
    if centre <= 0.0 || centre >= 1.0 {
        var differs = false;
        for (var step = 0u; step < 12u && !differs; step += 1u) {
            let angle = f32(step) * 0.52359878;
            let probe = uv + vec2(cos(angle), sin(angle)) * radius * 1.036 * lines;
            differs = cleaned_matte_at(probe) != centre;
        }
        if !differs {
            return centre;
        }
    }
    var solid = 0.0;
    for (var tap = 0u; tap < MATTE_TAPS; tap += 1u) {
        // Evenly spread over the disc: equal areas, golden angle.
        let reach = sqrt((f32(tap) + 0.5) / f32(MATTE_TAPS)) * radius;
        let angle = f32(tap) * 2.39996323;
        solid += cleaned_matte_at(uv + vec2(cos(angle), sin(angle)) * reach * lines);
    }
    solid /= f32(MATTE_TAPS);
    // Undo the disc's bulge: its middle strips cover more than its rims. A fit
    // of the circle segment's area, within 4% of the radius.
    let cover = 2.0 * solid - 1.0;
    let inside = radius * cover * (0.785 + 0.215 * cover * cover * cover * cover);
    return clamp((inside + grow + soft) / (2.0 * soft), 0.0, 1.0);
}

/// 1 inside a rectangle or ellipse, 0 outside. Reads six parameters.
fn area(uv: vec2<f32>, first: u32) -> f32 {
    let aspect = vec2(globals.texel_size.y / globals.texel_size.x, 1.0);
    let centre = vec2(parameter(first + 1u), parameter(first + 2u));
    let half_size = max(vec2(parameter(first + 3u), parameter(first + 4u)) * 0.5 * aspect, vec2(0.0001));
    let from_centre = abs(uv - centre) * aspect;
    var outside: f32;
    if choice(first) == 1u {
        let beyond = from_centre - half_size;
        outside = length(max(beyond, vec2(0.0))) + min(max(beyond.x, beyond.y), 0.0);
    } else {
        outside = (length(from_centre / half_size) - 1.0) * min(half_size.x, half_size.y);
    }
    return clamp(0.5 - outside / max(parameter(first + 5u), globals.texel_size.y), 0.0, 1.0);
}

/// The areas to keep and to hold, on top of a matte.
fn masked(uv: vec2<f32>, matte: f32) -> f32 {
    var result = matte;
    if choice(20u) != 0u {
        result = max(result, area(uv, 20u));
    }
    if choice(14u) != 0u {
        result *= area(uv, 14u);
    }
    return result;
}

/// The subject with the background's light on it: what reaches a pixel from
/// the places around it where the background shows. Never brighter than that
/// background, so that fine hair does not start to glow.
fn wrapped(uv: vec2<f32>, subject: vec3<f32>) -> vec3<f32> {
    let radius = parameter(28u);
    let lines = one_line();
    // As with the edge: where no edge is near there is nothing to add.
    var near_edge = cleaned_matte_at(uv) < 1.0 || choice(14u) != 0u;
    for (var step = 0u; step < 12u && !near_edge; step += 1u) {
        let angle = f32(step) * 0.52359878;
        near_edge = cleaned_matte_at(uv + vec2(cos(angle), sin(angle)) * radius * 1.036 * lines) < 1.0;
    }
    if !near_edge {
        return subject;
    }
    var light = vec3(0.0);
    var open = 0.0;
    for (var tap = 0u; tap < WRAP_TAPS; tap += 1u) {
        let reach = sqrt((f32(tap) + 0.5) / f32(WRAP_TAPS)) * radius;
        let angle = f32(tap) * 2.39996323;
        let place = uv + vec2(cos(angle), sin(angle)) * reach * lines;
        let clear = 1.0 - masked(place, cleaned_matte_at(place));
        light += textureSampleLevel(layers_below, effect_sampler, place, 0.0).rgb * clear;
        open += clear;
    }
    // On a straight edge half of the surroundings are background.
    let share = min(open * 2.0 / f32(WRAP_TAPS), 1.0) * parameter(27u);
    return mix(subject, max(subject, light / max(open, 0.001)), share);
}

/// Takes the screen's light off the subject. `matte` is how much of the pixel
/// is subject.
fn clean_color(uv: vec2<f32>, linear: vec3<f32>, matte: f32) -> vec3<f32> {
    if choice(1u) == METHOD_PLATE && (globals.resources & HAS_PLATE) != 0u {
        if matte <= 0.02 || matte >= 1.0 {
            return linear;
        }
        let plate = textureSampleLevel(clean_plate, effect_sampler, uv, 0.0).rgb;
        let subject = (linear - (1.0 - matte) * plate) / matte;
        return mix(linear, clamp(subject, vec3(0.0), vec3(1.0)), parameter(13u));
    }
    if choice(1u) > METHOD_RGB {
        return linear;
    }
    let key = key_color();
    var color = linear;
    // An edge pixel is part subject, part screen: subtract the screen's part.
    if matte > 0.02 && matte < 1.0 {
        let subject = (linear - (1.0 - matte) * decode(key)) / matte;
        color = mix(color, clamp(subject, vec3(0.0), vec3(1.0)), parameter(13u));
    }
    var encoded = encode(color);
    let before = dot(encoded, REC709);
    let amount = parameter(11u);
    if key.g >= key.r && key.g >= key.b {
        encoded.g -= max(encoded.g - max(encoded.r, encoded.b), 0.0) * amount;
    } else if key.b >= key.r {
        encoded.b -= max(encoded.b - max(encoded.r, encoded.g), 0.0) * amount;
    } else {
        encoded.r -= max(encoded.r - max(encoded.g, encoded.b), 0.0) * amount;
    }
    encoded += (before - dot(encoded, REC709)) * parameter(12u);
    return decode(encoded);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let original = textureSampleLevel(original_texture, effect_sampler, input.uv, 0.0);
    let view = choice(0u);
    let key = matte_at(input.uv);
    if view == VIEW_KEY_MATTE {
        return vec4(decode(vec3(key)), 1.0);
    }
    let cleaned = clean(key);
    var matte = shaped_matte(input.uv, cleaned);
    var rgb = clean_color(input.uv, original.rgb, cleaned);
    if choice(20u) != 0u {
        let held = area(input.uv, 20u);
        matte = max(matte, held);
        rgb = mix(rgb, original.rgb, held);
    }
    if choice(14u) != 0u {
        matte *= area(input.uv, 14u);
    }
    let alpha = original.a * matte;
    if view == VIEW_FINISHED_MATTE {
        return vec4(decode(vec3(alpha)), 1.0);
    }
    if view == VIEW_CLEANED {
        return vec4(rgb, 1.0);
    }
    if view != VIEW_RESULT {
        return original;
    }
    if parameter(27u) > 0.0001 && (globals.resources & HAS_BELOW) != 0u && alpha > 0.0 {
        rgb = wrapped(input.uv, rgb);
    }
    // Wet: weigh both pictures by what is visible of them.
    let wet = clamp(globals.mix_amount, 0.0, 1.0);
    let mixed = mix(original.a, alpha, wet);
    let light = mix(original.rgb * original.a, rgb * alpha, wet);
    return vec4(light / max(mixed, 0.00001), mixed);
}
