struct MixerGlobals {
    levels: vec4<f32>,
    source_kinds: vec4<u32>,
    contrast: vec4<f32>,
    saturation: vec4<f32>,
    hue: vec4<f32>,
    black_level: vec4<f32>,
    white_level: vec4<f32>,
    gamma: vec4<f32>,
    pixelate: vec4<f32>,
    luma_key: vec4<f32>,
    neon: vec4<f32>,
    fractal: vec4<f32>,
    spiral_fold: vec4<f32>,
    kali_fold: vec4<f32>,
    koch_fold: vec4<f32>,
    jitter: vec4<f32>,
    wave_distort: vec4<f32>,
    vortex_distort: vec4<f32>,
    block_jitter: vec4<f32>,
    rgb_jitter: vec4<f32>,
    julia_fold: vec4<f32>,
    polynomial_fold: vec4<f32>,
    find_edges: vec4<f32>,
    bit_reduction: vec4<f32>,
    blacklight: vec4<f32>,
    bloom: vec4<f32>,
    bloom_threshold: vec4<f32>,
    bloom_radius: vec4<f32>,
    bloom_chroma: vec4<f32>,
    mirror: vec4<u32>,
    effect_slot_groups_0: vec4<u32>,
    effect_slot_groups_1: vec4<u32>,
    effect_slot_groups_2: vec4<u32>,
    effect_slot_enabled_0: vec4<u32>,
    effect_slot_enabled_1: vec4<u32>,
    effect_slot_enabled_2: vec4<u32>,
    effect_slot_mix_0: vec4<f32>,
    effect_slot_mix_1: vec4<f32>,
    effect_slot_mix_2: vec4<f32>,
    position_x: vec4<f32>,
    position_y: vec4<f32>,
    scale: vec4<f32>,
    rotation: vec4<f32>,
    flip_horizontal: vec4<u32>,
    flip_vertical: vec4<u32>,
    crop_left: vec4<f32>,
    crop_right: vec4<f32>,
    crop_top: vec4<f32>,
    crop_bottom: vec4<f32>,
    source_modes: vec4<u32>,
    blend_modes: vec4<u32>,
    bus_assignments: vec4<u32>,
    crossfade_gains: vec2<f32>,
    master_opacity: f32,
    time_seconds: f32,
    output_aspect: f32,
    blackout: u32,
    pinned_deck: u32,
    // One bit per deck that treats the mix under it instead of a picture.
    adjustment_mask: u32,
    deck_override_mask: vec4<u32>,
    layer_order: vec4<u32>,
}

struct EffectConfig {
    contrast: f32,
    saturation: f32,
    hue: f32,
    black_level: f32,
    white_level: f32,
    gamma: f32,
    pixelate: f32,
    luma_key: f32,
    neon: f32,
    fractal: f32,
    spiral_fold: f32,
    kali_fold: f32,
    koch_fold: f32,
    jitter: f32,
    wave_distort: f32,
    vortex_distort: f32,
    block_jitter: f32,
    rgb_jitter: f32,
    julia_fold: f32,
    polynomial_fold: f32,
    find_edges: f32,
    bit_reduction: f32,
    blacklight: f32,
    bloom: f32,
    bloom_threshold: f32,
    bloom_radius: f32,
    bloom_chroma: f32,
    mirror: u32,
    slot_groups: vec4<u32>,
    slot_enabled: vec4<u32>,
    slot_mix: vec4<f32>,
}

@group(0) @binding(0) var source_sampler: sampler;
@group(0) @binding(1) var source_a: texture_2d<f32>;
@group(0) @binding(2) var source_b: texture_2d<f32>;
@group(0) @binding(3) var source_c: texture_2d<f32>;
@group(0) @binding(4) var source_d: texture_2d<f32>;
@group(0) @binding(5) var alpha_a: texture_2d<f32>;
@group(0) @binding(6) var alpha_b: texture_2d<f32>;
@group(0) @binding(7) var alpha_c: texture_2d<f32>;
@group(0) @binding(8) var alpha_d: texture_2d<f32>;
@group(0) @binding(9) var<uniform> globals: MixerGlobals;
@group(1) @binding(0) var deck_override_a: texture_2d<f32>;
@group(1) @binding(1) var deck_override_b: texture_2d<f32>;
@group(1) @binding(2) var deck_override_c: texture_2d<f32>;
@group(1) @binding(3) var deck_override_d: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let positions = array(
        vec2(-1.0, -1.0),
        vec2( 3.0, -1.0),
        vec2(-1.0,  3.0),
    );
    let uvs = array(
        vec2(0.0, 1.0),
        vec2(2.0, 1.0),
        vec2(0.0, -1.0),
    );
    var output: VertexOutput;
    output.position = vec4(positions[index], 0.0, 1.0);
    output.uv = uvs[index];
    return output;
}

fn ycocg_to_rgba(encoded: vec4<f32>) -> vec4<f32> {
    let scale = encoded.b * (255.0 / 8.0) + 1.0;
    let cocg = (encoded.rg - vec2(0.5)) / scale;
    let y = encoded.a;
    return vec4(
        y + cocg.x - cocg.y,
        y + cocg.y,
        y - cocg.x - cocg.y,
        1.0,
    );
}

fn interpret(primary: vec4<f32>, alpha: f32, kind: u32) -> vec4<f32> {
    if kind == 1u {
        return ycocg_to_rgba(primary);
    }
    if kind == 2u {
        return vec4(1.0, 1.0, 1.0, primary.r);
    }
    if kind == 3u {
        let color = ycocg_to_rgba(primary);
        return vec4(color.rgb, alpha);
    }
    return primary;
}

fn sample_source(
    primary: texture_2d<f32>,
    alpha_texture: texture_2d<f32>,
    uv: vec2<f32>,
    kind: u32,
) -> vec4<f32> {
    return interpret(
        textureSampleLevel(primary, source_sampler, uv, 0.0),
        textureSampleLevel(alpha_texture, source_sampler, uv, 0.0).r,
        kind,
    );
}

// Blend modes follow the separable and non-separable definitions in W3C
// Compositing and Blending Level 1, which is also what Photoshop implements.
// One deliberate difference: this engine composites in linear light, while
// Photoshop evaluates in gamma space, so mid-tone behaviour is smoother here
// and exact numeric parity with a Photoshop screenshot is not a goal.
//
// `mode` is uniform across the draw, so these branches cost a scalar jump
// rather than per-pixel divergence.

fn layer_uv(
    input_uv: vec2<f32>,
    position: vec2<f32>,
    scale: f32,
    rotation: f32,
    flip_horizontal: u32,
    flip_vertical: u32,
    source_aspect: f32,
    crop: vec4<f32>,
    source_mode: u32,
) -> vec3<f32> {
    var local = input_uv - vec2(0.5) - position * 0.5;
    let angle = -rotation * 6.2831853;
    let sine = sin(angle);
    let cosine = cos(angle);
    local = vec2(
        cosine * local.x - sine * local.y,
        sine * local.x + cosine * local.y,
    ) / max(scale, 0.05);
    if flip_horizontal != 0u {
        local.x = -local.x;
    }
    if flip_vertical != 0u {
        local.y = -local.y;
    }
    var uv = local + vec2(0.5);
    if any(uv < vec2(0.0)) || any(uv > vec2(1.0)) {
        return vec3(uv, 0.0);
    }

    let crop_min = vec2(crop.x, crop.z);
    let crop_size = max(vec2(1.0 - crop.x - crop.y, 1.0 - crop.z - crop.w), vec2(0.02));
    let cropped_aspect = source_aspect * crop_size.x / crop_size.y;
    if source_mode == 0u {
        var content_scale = vec2(1.0);
        if globals.output_aspect > cropped_aspect {
            content_scale.x = cropped_aspect / globals.output_aspect;
        } else {
            content_scale.y = globals.output_aspect / cropped_aspect;
        }
        uv = (uv - vec2(0.5)) / content_scale + vec2(0.5);
        if any(uv < vec2(0.0)) || any(uv > vec2(1.0)) {
            return vec3(uv, 0.0);
        }
    } else if source_mode == 1u {
        var sample_scale = vec2(1.0);
        if globals.output_aspect > cropped_aspect {
            sample_scale.y = cropped_aspect / globals.output_aspect;
        } else {
            sample_scale.x = globals.output_aspect / cropped_aspect;
        }
        uv = (uv - vec2(0.5)) * sample_scale + vec2(0.5);
    }
    return vec3(crop_min + uv * crop_size, 1.0);
}

// Triangle-wave repeat into 0..1, so folded coordinates that leave the frame
// reflect back into the image instead of clamping to its edge.
fn mirror_wrap(v: vec2<f32>) -> vec2<f32> {
    return vec2(1.0) - abs(fract(v * 0.5) * 2.0 - 1.0);
}

// Log-polar kaleidoscope: the fold seam twists with log radius and drifts in
// time, so wedges spiral into the centre instead of radiating straight out.
fn spiral_fold_uv(uv: vec2<f32>, amount: f32) -> vec2<f32> {
    let centered = uv - vec2(0.5);
    let radius = max(length(centered), 0.0001);
    let angle = atan2(centered.y, centered.x) / 6.2831853;
    let segments = mix(3.0, 10.0, amount);
    let twist = log(radius) * mix(0.25, 1.5, amount) + globals.time_seconds * 0.05;
    let wedge = abs(fract((angle + twist) * segments + 0.5) - 0.5) / segments * 6.2831853;
    return vec2(cos(wedge), sin(wedge)) * radius + vec2(0.5);
}

// Kaliset inversion fold, p = |p| / dot(p, p) - c. Amount sets a fractional
// iteration depth; neighbouring depths are blended so sweeps never pop.
fn kali_fold_uv(uv: vec2<f32>, amount: f32) -> vec2<f32> {
    let depth = mix(1.0, 8.0, amount);
    let whole = u32(floor(depth));
    let drift = vec2(sin(globals.time_seconds * 0.13), cos(globals.time_seconds * 0.11)) * 0.02;
    let c = vec2(mix(0.95, 0.6, amount), mix(0.8, 0.5, amount)) + drift;
    var p = (uv - vec2(0.5)) * 2.0;
    var previous = p;
    for (var i = 0u; i <= whole; i = i + 1u) {
        previous = p;
        p = abs(p) / max(dot(p, p), 0.02) - c;
    }
    return mirror_wrap(mix(previous, p, fract(depth)) * 0.5 + vec2(0.5));
}

// Koch snowflake fold: mirror into one sixth, then repeatedly scale by three
// and reflect across the 120 degree edge normal. Local cell coordinates tile
// the image along the curve, blended between depths like the Kali fold.
fn koch_fold_uv(uv: vec2<f32>, amount: f32) -> vec2<f32> {
    let depth = mix(1.0, 5.0, amount);
    let whole = u32(floor(depth));
    var p = (uv - vec2(0.5)) * 2.4;
    p.x = abs(p.x);
    let edge = vec2(0.5, -0.8660254);
    p.y += 0.2886751;
    p -= edge * max(0.0, dot(p - vec2(0.5, 0.0), edge)) * 2.0;
    let normal = vec2(0.8660254, -0.5);
    p.x += 0.5;
    var previous = p;
    for (var i = 0u; i <= whole; i = i + 1u) {
        previous = p;
        p *= 3.0;
        p.x = abs(p.x - 1.5) - 0.5;
        p -= normal * min(0.0, dot(p, normal)) * 2.0;
    }
    return mirror_wrap(mix(previous, p, fract(depth)) * 0.5 + vec2(0.5));
}

// Bounded quadratic/cubic complex iteration, blended between depths.
// Reflection keeps every orbit finite, including the centre and frame corners.
fn polynomial_fold_uv(uv: vec2<f32>, amount: f32, cubic: bool) -> vec2<f32> {
    let depth = 1.0 + amount * 5.0;
    let whole = u32(floor(depth));
    let drift = vec2(sin(globals.time_seconds * 0.11), cos(globals.time_seconds * 0.09)) * 0.04;
    let c = vec2(-0.67, 0.26) + drift;
    var z = (uv - vec2(0.5)) * 2.0;
    var previous = z;
    for (var i = 0u; i <= whole; i = i + 1u) {
        previous = z;
        let square = vec2(z.x * z.x - z.y * z.y, 2.0 * z.x * z.y);
        var next = square + c;
        if cubic {
            next = vec2(
                square.x * z.x - square.y * z.y,
                square.x * z.y + square.y * z.x,
            ) + c.yx;
        }
        z = (mirror_wrap(next * 0.35 + vec2(0.5)) - vec2(0.5)) * 2.4;
    }
    return mirror_wrap(mix(previous, z, fract(depth)) * 0.5 + vec2(0.5));
}

fn jitter_hash(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

fn geometry_effect_uv(input_uv: vec2<f32>, effect: EffectConfig) -> vec2<f32> {
    var uv = input_uv;
    if effect.mirror != 0u {
        uv.x = abs(uv.x * 2.0 - 1.0);
    }
    if effect.fractal > 0.0001 {
        let centered = uv - vec2(0.5);
        let radius = length(centered);
        let angle = atan2(centered.y, centered.x);
        let segments = mix(2.0, 12.0, effect.fractal);
        let folded = abs(fract(angle / 6.2831853 * segments + 0.5) - 0.5);
        let kaleidoscope = vec2(cos(folded * 6.2831853), sin(folded * 6.2831853))
            * radius + vec2(0.5);
        uv = mix(uv, kaleidoscope, effect.fractal);
    }
    if effect.spiral_fold > 0.0001 {
        uv = mix(uv, spiral_fold_uv(uv, effect.spiral_fold), effect.spiral_fold);
    }
    if effect.kali_fold > 0.0001 {
        uv = mix(uv, kali_fold_uv(uv, effect.kali_fold), effect.kali_fold);
    }
    if effect.koch_fold > 0.0001 {
        uv = mix(uv, koch_fold_uv(uv, effect.koch_fold), effect.koch_fold);
    }
    if effect.julia_fold > 0.0001 {
        uv = mix(uv, polynomial_fold_uv(uv, effect.julia_fold, false), effect.julia_fold);
    }
    if effect.polynomial_fold > 0.0001 {
        uv = mix(uv, polynomial_fold_uv(uv, effect.polynomial_fold, true), effect.polynomial_fold);
    }
    if effect.wave_distort > 0.0001 {
        let phase = globals.time_seconds * 1.7;
        let offset = vec2(sin(uv.y * 22.0 + phase), sin(uv.x * 17.0 - phase * 0.73));
        uv = mirror_wrap(uv + offset * effect.wave_distort * 0.09);
    }
    if effect.vortex_distort > 0.0001 {
        // Twist in aspect-corrected space so the vortex stays round.
        let aspect = vec2(max(globals.output_aspect, 0.01), 1.0);
        let p = (uv - vec2(0.5)) * aspect;
        let angle = effect.vortex_distort * 9.0 * exp(-length(p) * 3.0);
        let rotated = vec2(
            cos(angle) * p.x - sin(angle) * p.y,
            sin(angle) * p.x + cos(angle) * p.y,
        );
        uv = mirror_wrap(rotated / aspect + vec2(0.5));
    }
    if effect.block_jitter > 0.0001 {
        let block = floor(uv * mix(8.0, 40.0, effect.block_jitter));
        let tick = floor(globals.time_seconds * 18.0);
        let shift = vec2(jitter_hash(block + tick), jitter_hash(block.yx + tick + 19.0)) - vec2(0.5);
        uv = mirror_wrap(uv + shift * effect.block_jitter * 0.3);
    }
    if effect.jitter > 0.0001 {
        let row = floor(uv.y * mix(24.0, 240.0, effect.jitter));
        let noise = fract(sin(row * 78.233 + floor(globals.time_seconds * 24.0) * 17.17) * 43758.5453);
        uv.x += (noise - 0.5) * effect.jitter * 0.16;
        uv.y += sin(globals.time_seconds * 18.0 + uv.x * 40.0) * effect.jitter * 0.006;
    }
    if effect.pixelate > 0.0001 {
        uv = (floor(uv / effect.pixelate) + vec2(0.5)) * effect.pixelate;
    }
    return clamp(uv, vec2(0.0), vec2(1.0));
}

fn effect_uv_slot(input_uv: vec2<f32>, effect: EffectConfig, slot: u32) -> vec2<f32> {
    if effect.slot_enabled[slot] == 0u || effect.slot_groups[slot] != 0u {
        return input_uv;
    }
    let effected = geometry_effect_uv(input_uv, effect);
    return mix(input_uv, effected, effect.slot_mix[slot]);
}

fn effect_uv(input_uv: vec2<f32>, effect: EffectConfig) -> vec2<f32> {
    var uv = effect_uv_slot(input_uv, effect, 0u);
    uv = effect_uv_slot(uv, effect, 1u);
    return effect_uv_slot(uv, effect, 2u);
}

// Bloom is gathered inside the composite pass rather than as a separate
// bright-pass/blur pipeline: the mixer samples every deck once already, and a
// per-deck ping-pong chain would cost four more render targets at composition
// resolution. A 16-tap golden-angle disc is a coarser blur than a true
// separable Gaussian, but at these radii the difference is invisible against
// moving footage.
const BLOOM_TAPS: u32 = 16u;
const GOLDEN_ANGLE: f32 = 2.39996323;
const BLOOM_FALLOFF: f32 = 2.5;

/// Isolate the light above the threshold with a quadratic knee, so bloom fades
/// in as footage brightens instead of popping on at a hard cutoff.
fn bright_pass(color: vec3<f32>, threshold: f32) -> vec3<f32> {
    let knee = max(threshold * 0.5, 0.0001);
    let luma = dot(max(color, vec3(0.0)), vec3(0.2126, 0.7152, 0.0722));
    let soft = clamp(luma - threshold + knee, 0.0, 2.0 * knee);
    let contribution = max(soft * soft / (4.0 * knee), luma - threshold);
    return max(color, vec3(0.0)) * (max(contribution, 0.0) / max(luma, 0.0001));
}

fn bloom_light(
    primary: texture_2d<f32>,
    alpha_texture: texture_2d<f32>,
    uv: vec2<f32>,
    kind: u32,
    effect: EffectConfig,
) -> vec3<f32> {
    let dimensions = max(vec2<f32>(textureDimensions(primary)), vec2(1.0));
    let texel = 1.0 / dimensions;
    // Scale the radius off the smaller dimension so a given setting spreads the
    // same distance whatever resolution the clip happens to be.
    let radius = effect.bloom_radius * 0.12 * min(dimensions.x, dimensions.y);

    var accumulated = vec3(0.0);
    var weights = vec3(0.0);
    for (var tap = 0u; tap < BLOOM_TAPS; tap = tap + 1u) {
        let step = (f32(tap) + 0.5) / f32(BLOOM_TAPS);
        let angle = f32(tap) * GOLDEN_ANGLE;
        // sqrt distributes taps evenly across the disc; without it they crowd
        // the centre and the bloom develops a hard core.
        let offset = vec2(cos(angle), sin(angle)) * sqrt(step) * radius * texel;
        let sampled = sample_source(
            primary,
            alpha_texture,
            clamp(uv + offset, vec2(0.0), vec2(1.0)),
            kind,
        );
        // Longer red falloff than blue reproduces how real diffusion spreads
        // wavelengths unevenly. Free: it only reweights taps already taken.
        let spread = BLOOM_FALLOFF * vec3(
            1.0 - 0.55 * effect.bloom_chroma,
            1.0,
            1.0 + 0.55 * effect.bloom_chroma,
        );
        let weight = exp(-step * spread);
        accumulated += bright_pass(sampled.rgb, effect.bloom_threshold) * weight * sampled.a;
        weights += weight;
    }
    return accumulated / max(weights, vec3(0.0001));
}

fn edge_strength(
    primary: texture_2d<f32>,
    alpha_texture: texture_2d<f32>,
    uv: vec2<f32>,
    kind: u32,
) -> f32 {
    let dimensions = vec2<f32>(textureDimensions(primary));
    let texel = 1.0 / max(dimensions, vec2(1.0));
    let left = sample_source(primary, alpha_texture, uv - vec2(texel.x, 0.0), kind).rgb;
    let right = sample_source(primary, alpha_texture, uv + vec2(texel.x, 0.0), kind).rgb;
    let up = sample_source(primary, alpha_texture, uv - vec2(0.0, texel.y), kind).rgb;
    let down = sample_source(primary, alpha_texture, uv + vec2(0.0, texel.y), kind).rgb;
    let luma_weights = vec3(0.2126, 0.7152, 0.0722);
    let gradient = vec2(dot(right - left, luma_weights), dot(down - up, luma_weights));
    return clamp(length(gradient) * 3.0, 0.0, 1.0);
}

fn apply_color_group(color: vec4<f32>, effect: EffectConfig) -> vec4<f32> {
    var rgb = max(color.rgb, vec3(0.0));
    let luma = dot(rgb, vec3(0.2126, 0.7152, 0.0722));
    rgb = mix(vec3(luma), rgb, effect.saturation);
    rgb = hue_rotate(rgb, effect.hue);
    rgb = (rgb - vec3(0.5)) * effect.contrast + vec3(0.5);
    rgb = clamp(
        (rgb - vec3(effect.black_level))
            / max(effect.white_level - effect.black_level, 0.01),
        vec3(0.0),
        vec3(1.0),
    );
    rgb = pow(rgb, vec3(1.0 / max(effect.gamma, 0.1)));

    if effect.bit_reduction > 0.0001 {
        let steps = max(2.0, floor(mix(256.0, 2.0, effect.bit_reduction)));
        rgb = floor(rgb * steps + vec3(0.5)) / steps;
    }
    return vec4(clamp(rgb, vec3(0.0), vec3(1.0)), color.a);
}

fn apply_stylize_group(
    color: vec4<f32>,
    edge: f32,
    bloom: vec3<f32>,
    source_luma: f32,
    effect: EffectConfig,
) -> vec4<f32> {
    var rgb = max(color.rgb, vec3(0.0));
    if effect.blacklight > 0.0001 {
        let inverse = vec3(1.0) - rgb;
        let ultraviolet = vec3(
            inverse.b * 0.35 + rgb.r * 0.2,
            inverse.g * 0.08 + rgb.b * 0.25,
            inverse.r * 0.65 + rgb.b,
        );
        rgb = mix(rgb, ultraviolet, effect.blacklight);
    }
    if effect.neon > 0.0001 {
        let neon_color = vec3(edge * 0.15, edge * edge * 0.9, edge);
        rgb = mix(rgb, rgb * 0.25 + neon_color * 1.8, effect.neon);
    }
    if effect.find_edges > 0.0001 {
        let edge_color = vec3(edge);
        rgb = mix(rgb, edge_color, effect.find_edges);
    }
    if effect.bloom > 0.0001 {
        // Additive: bloom is light the lens scattered, not a colour choice.
        rgb += bloom * effect.bloom * 2.5;
    }

    var alpha = color.a;
    if effect.luma_key > 0.0001 {
        alpha *= smoothstep(effect.luma_key - 0.05, effect.luma_key + 0.05, source_luma);
    }
    return vec4(clamp(rgb, vec3(0.0), vec3(1.0)), alpha);
}

fn apply_effect_slot(
    color: vec4<f32>,
    edge: f32,
    bloom: vec3<f32>,
    source_luma: f32,
    effect: EffectConfig,
    slot: u32,
) -> vec4<f32> {
    if effect.slot_enabled[slot] == 0u {
        return color;
    }
    var effected = color;
    if effect.slot_groups[slot] == 1u {
        effected = apply_color_group(color, effect);
    } else if effect.slot_groups[slot] == 2u {
        effected = apply_stylize_group(color, edge, bloom, source_luma, effect);
    }
    return mix(color, effected, effect.slot_mix[slot]);
}

fn apply_color_effects(
    color: vec4<f32>,
    edge: f32,
    bloom: vec3<f32>,
    effect: EffectConfig,
) -> vec4<f32> {
    let source_luma = dot(max(color.rgb, vec3(0.0)), vec3(0.2126, 0.7152, 0.0722));
    var resolved = apply_effect_slot(color, edge, bloom, source_luma, effect, 0u);
    resolved = apply_effect_slot(resolved, edge, bloom, source_luma, effect, 1u);
    return apply_effect_slot(resolved, edge, bloom, source_luma, effect, 2u);
}

fn stylize_slot_active(effect: EffectConfig, slot: u32) -> bool {
    return effect.slot_enabled[slot] != 0u
        && effect.slot_groups[slot] == 2u
        && effect.slot_mix[slot] > 0.0001;
}

fn process_source(
    primary: texture_2d<f32>,
    alpha_texture: texture_2d<f32>,
    input_uv: vec2<f32>,
    kind: u32,
    effect: EffectConfig,
) -> vec4<f32> {
    let uv = effect_uv(input_uv, effect);
    var color = sample_source(primary, alpha_texture, uv, kind);
    // RGB jitter needs extra samples, so it runs here rather than in the UV
    // prepass, scaled by the combined wet of every enabled Geometry slot.
    var geometry_wet = 0.0;
    for (var slot = 0u; slot < 3u; slot = slot + 1u) {
        if effect.slot_enabled[slot] != 0u && effect.slot_groups[slot] == 0u {
            geometry_wet = 1.0 - (1.0 - geometry_wet) * (1.0 - effect.slot_mix[slot]);
        }
    }
    if effect.rgb_jitter > 0.0001 && geometry_wet > 0.0001 {
        let tick = floor(globals.time_seconds * 24.0);
        let shift = vec2(
            jitter_hash(vec2(tick, 7.0)) - 0.5,
            jitter_hash(vec2(13.0, tick)) - 0.5,
        ) * effect.rgb_jitter * 0.12;
        let red = sample_source(primary, alpha_texture, mirror_wrap(uv + shift), kind);
        let blue = sample_source(primary, alpha_texture, mirror_wrap(uv - shift), kind);
        let alpha = max(color.a, max(red.a, blue.a));
        let rgb = vec3(red.r * red.a, color.g * color.a, blue.b * blue.a) / max(alpha, 0.00001);
        color = mix(color, vec4(rgb, alpha), geometry_wet);
    }
    var edge = 0.0;
    let stylize_active = stylize_slot_active(effect, 0u)
        || stylize_slot_active(effect, 1u)
        || stylize_slot_active(effect, 2u);
    if stylize_active && (effect.neon > 0.0001 || effect.find_edges > 0.0001) {
        edge = edge_strength(primary, alpha_texture, uv, kind);
    }
    var bloom = vec3(0.0);
    if stylize_active && effect.bloom > 0.0001 {
        bloom = bloom_light(primary, alpha_texture, uv, kind, effect);
    }
    return apply_color_effects(color, edge, bloom, effect);
}

fn process_layer(
    primary: texture_2d<f32>,
    alpha_texture: texture_2d<f32>,
    transformed_uv: vec3<f32>,
    kind: u32,
    level: f32,
    effect: EffectConfig,
) -> vec4<f32> {
    // A zero level cannot reach the output: `composite` scales the layer's
    // alpha by it, and the CPU already folds bypass and solo exclusion into
    // the same value. Bailing here skips the whole per-layer effect chain,
    // which matters most for the multi-tap gathers - bloom alone is 16
    // samples per deck per pixel whether or not the deck is being seen.
    if transformed_uv.z == 0.0 || level <= 0.0 {
        return vec4(0.0);
    }
    return process_source(primary, alpha_texture, transformed_uv.xy, kind, effect);
}

fn effect_config(index: u32) -> EffectConfig {
    return EffectConfig(
        globals.contrast[index], globals.saturation[index], globals.hue[index],
        globals.black_level[index], globals.white_level[index], globals.gamma[index],
        globals.pixelate[index], globals.luma_key[index], globals.neon[index],
        globals.fractal[index], globals.spiral_fold[index], globals.kali_fold[index],
        globals.koch_fold[index], globals.jitter[index],
        globals.wave_distort[index],
        globals.vortex_distort[index],
        globals.block_jitter[index],
        globals.rgb_jitter[index],
        globals.julia_fold[index],
        globals.polynomial_fold[index],
        globals.find_edges[index],
        globals.bit_reduction[index], globals.blacklight[index], globals.bloom[index],
        globals.bloom_threshold[index], globals.bloom_radius[index], globals.bloom_chroma[index],
        globals.mirror[index],
        vec4(globals.effect_slot_groups_0[index], globals.effect_slot_groups_1[index], globals.effect_slot_groups_2[index], 0u),
        vec4(globals.effect_slot_enabled_0[index], globals.effect_slot_enabled_1[index], globals.effect_slot_enabled_2[index], 0u),
        vec4(globals.effect_slot_mix_0[index], globals.effect_slot_mix_1[index], globals.effect_slot_mix_2[index], 0.0),
    );
}

/// An adjustment has no picture to place: its position, scale, rotation and
/// crop say which part of the frame it treats, and that part stays put.
fn adjustment_area(input_uv: vec2<f32>, index: u32) -> vec3<f32> {
    let aspect = vec2(globals.output_aspect, 1.0);
    let position = vec2(globals.position_x[index], globals.position_y[index]);
    let local = (input_uv - vec2(0.5) - position * 0.5) * aspect;
    let angle = -globals.rotation[index] * 6.2831853;
    let turned = vec2(
        cos(angle) * local.x - sin(angle) * local.y,
        sin(angle) * local.x + cos(angle) * local.y,
    );
    let uv = turned / aspect / max(globals.scale[index], 0.05) + vec2(0.5);
    let low = vec2(globals.crop_left[index], globals.crop_top[index]);
    let high = vec2(1.0) - vec2(globals.crop_right[index], globals.crop_bottom[index]);
    return vec3(input_uv, select(0.0, 1.0, all(uv >= low) && all(uv <= high)));
}

fn transformed_layer_uv(input_uv: vec2<f32>, index: u32, source_aspect: f32) -> vec3<f32> {
    if is_adjustment(index) {
        return adjustment_area(input_uv, index);
    }
    return layer_uv(
        input_uv,
        vec2(globals.position_x[index], globals.position_y[index]),
        globals.scale[index],
        globals.rotation[index],
        globals.flip_horizontal[index],
        globals.flip_vertical[index],
        source_aspect,
        vec4(globals.crop_left[index], globals.crop_right[index], globals.crop_top[index], globals.crop_bottom[index]),
        globals.source_modes[index],
    );
}

fn process_deck_a(input_uv: vec2<f32>) -> vec4<f32> {
    let dimensions = textureDimensions(source_a);
    let aspect = f32(dimensions.x) / max(f32(dimensions.y), 1.0);
    return process_layer(source_a, alpha_a, transformed_layer_uv(input_uv, 0u, aspect), globals.source_kinds.x, globals.levels.x, effect_config(0u));
}

fn process_deck_b(input_uv: vec2<f32>) -> vec4<f32> {
    let dimensions = textureDimensions(source_b);
    let aspect = f32(dimensions.x) / max(f32(dimensions.y), 1.0);
    return process_layer(source_b, alpha_b, transformed_layer_uv(input_uv, 1u, aspect), globals.source_kinds.y, globals.levels.y, effect_config(1u));
}

fn process_deck_c(input_uv: vec2<f32>) -> vec4<f32> {
    let dimensions = textureDimensions(source_c);
    let aspect = f32(dimensions.x) / max(f32(dimensions.y), 1.0);
    return process_layer(source_c, alpha_c, transformed_layer_uv(input_uv, 2u, aspect), globals.source_kinds.z, globals.levels.z, effect_config(2u));
}

fn process_deck_d(input_uv: vec2<f32>) -> vec4<f32> {
    let dimensions = textureDimensions(source_d);
    let aspect = f32(dimensions.x) / max(f32(dimensions.y), 1.0);
    return process_layer(source_d, alpha_d, transformed_layer_uv(input_uv, 3u, aspect), globals.source_kinds.w, globals.levels.w, effect_config(3u));
}

const NO_DECK: u32 = 4u;

/// The mix as the audience sees it before the master level: every layer, or
/// only the ones under `stop`.
fn mix_layers(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, stop: u32) -> vec4<f32> {
    var layers = array<vec4<f32>, 4>(a, b, c, d);
    var bus_a = vec4(0.0);
    var bus_b = vec4(0.0);
    let gains = globals.crossfade_gains;
    // layer_order lists deck indices bottom to top; the pinned deck is
    // skipped here and drawn over the crossfaded result instead.
    for (var slot = 0u; slot < 4u; slot = slot + 1u) {
        let deck = globals.layer_order[slot];
        if deck == globals.pinned_deck {
            continue;
        }
        if deck == stop {
            break;
        }
        if is_adjustment(deck) {
            // It treats what is seen, which is the sum of both buses, and the
            // buses have to stay apart for the layers above it. Where it
            // darkens, both are scaled; where it lightens, both get the light.
            let seen = bus_a.rgb * gains.x + bus_b.rgb * gains.y;
            let wanted = composite(vec4(seen, 1.0), layers[deck], globals.levels[deck], globals.blend_modes[deck]).rgb;
            let darker = min(wanted / max(seen, vec3(0.00001)), vec3(1.0));
            let lighter = max(wanted - seen, vec3(0.0)) / max(gains.x + gains.y, 0.00001);
            bus_a = vec4(bus_a.rgb * darker + lighter, bus_a.a);
            bus_b = vec4(bus_b.rgb * darker + lighter, bus_b.a);
            continue;
        }
        if globals.bus_assignments[deck] == 0u {
            bus_a = composite(bus_a, layers[deck], globals.levels[deck], globals.blend_modes[deck]);
        } else {
            bus_b = composite(bus_b, layers[deck], globals.levels[deck], globals.blend_modes[deck]);
        }
    }
    var mixed = bus_a * gains.x + bus_b * gains.y;
    if stop == NO_DECK && globals.pinned_deck < 4u {
        let deck = globals.pinned_deck;
        if is_adjustment(deck) {
            mixed.a = 1.0;
        }
        mixed = composite(mixed, layers[deck], globals.levels[deck], globals.blend_modes[deck]);
    }
    return mixed;
}

fn is_adjustment(deck: u32) -> bool {
    return (globals.adjustment_mask >> deck & 1u) != 0u;
}

fn composite_layers(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>) -> vec4<f32> {
    return vec4(mix_layers(a, b, c, d, NO_DECK).rgb * globals.master_opacity, 1.0);
}

/// Decks are precomposed at more than 8 bits, but nothing brighter than white
/// comes in or goes out.
fn precomposed(layer: vec4<f32>) -> vec4<f32> {
    return clamp(layer, vec4(0.0), vec4(1.0));
}

@fragment fn fs_deck_a(input: VertexOutput) -> @location(0) vec4<f32> { return precomposed(process_deck_a(input.uv)); }
@fragment fn fs_deck_b(input: VertexOutput) -> @location(0) vec4<f32> { return precomposed(process_deck_b(input.uv)); }
@fragment fn fs_deck_c(input: VertexOutput) -> @location(0) vec4<f32> { return precomposed(process_deck_c(input.uv)); }
@fragment fn fs_deck_d(input: VertexOutput) -> @location(0) vec4<f32> { return precomposed(process_deck_d(input.uv)); }

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    if globals.blackout != 0u {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    return composite_layers(
        process_deck_a(input.uv),
        process_deck_b(input.uv),
        process_deck_c(input.uv),
        process_deck_d(input.uv),
    );
}

fn finished_deck_a(uv: vec2<f32>) -> vec4<f32> {
    if globals.deck_override_mask.x != 0u {
        return precomposed(textureSampleLevel(deck_override_a, source_sampler, uv, 0.0));
    }
    return process_deck_a(uv);
}

fn finished_deck_b(uv: vec2<f32>) -> vec4<f32> {
    if globals.deck_override_mask.y != 0u {
        return precomposed(textureSampleLevel(deck_override_b, source_sampler, uv, 0.0));
    }
    return process_deck_b(uv);
}

fn finished_deck_c(uv: vec2<f32>) -> vec4<f32> {
    if globals.deck_override_mask.z != 0u {
        return precomposed(textureSampleLevel(deck_override_c, source_sampler, uv, 0.0));
    }
    return process_deck_c(uv);
}

fn finished_deck_d(uv: vec2<f32>) -> vec4<f32> {
    if globals.deck_override_mask.w != 0u {
        return precomposed(textureSampleLevel(deck_override_d, source_sampler, uv, 0.0));
    }
    return process_deck_d(uv);
}

@fragment
fn fs_main_with_deck_overrides(input: VertexOutput) -> @location(0) vec4<f32> {
    if globals.blackout != 0u {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    return composite_layers(
        finished_deck_a(input.uv),
        finished_deck_b(input.uv),
        finished_deck_c(input.uv),
        finished_deck_d(input.uv),
    );
}

fn is_under(deck: u32, top: u32) -> bool {
    if deck == top || deck == globals.pinned_deck {
        return false;
    }
    if top == globals.pinned_deck {
        return true;
    }
    for (var slot = 0u; slot < 4u; slot = slot + 1u) {
        if globals.layer_order[slot] == deck {
            return true;
        }
        if globals.layer_order[slot] == top {
            return false;
        }
    }
    return false;
}

/// What the audience sees under a deck. The decks there are finished first.
fn mix_below(uv: vec2<f32>, top: u32) -> vec4<f32> {
    var a = vec4(0.0);
    var b = vec4(0.0);
    var c = vec4(0.0);
    var d = vec4(0.0);
    if is_under(0u, top) { a = finished_deck_a(uv); }
    if is_under(1u, top) { b = finished_deck_b(uv); }
    if is_under(2u, top) { c = finished_deck_c(uv); }
    if is_under(3u, top) { d = finished_deck_d(uv); }
    return vec4(clamp(mix_layers(a, b, c, d, top).rgb, vec3(0.0), vec3(1.0)), 1.0);
}

@fragment fn fs_below_a(input: VertexOutput) -> @location(0) vec4<f32> { return mix_below(input.uv, 0u); }
@fragment fn fs_below_b(input: VertexOutput) -> @location(0) vec4<f32> { return mix_below(input.uv, 1u); }
@fragment fn fs_below_c(input: VertexOutput) -> @location(0) vec4<f32> { return mix_below(input.uv, 2u); }
@fragment fn fs_below_d(input: VertexOutput) -> @location(0) vec4<f32> { return mix_below(input.uv, 3u); }
