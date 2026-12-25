// Blend modes and layering, shared by the mixer and the node patches.

// The non-separable modes carry their own luminance weights in the spec.
// They stay distinct from the Rec. 709 weights the grading code uses.
const BLEND_LUMA: vec3<f32> = vec3(0.3, 0.59, 0.11);
const TAU: f32 = 6.2831853;

fn blend_lum(color: vec3<f32>) -> f32 {
    return dot(color, BLEND_LUMA);
}

fn clip_color(color: vec3<f32>) -> vec3<f32> {
    let luma = blend_lum(color);
    let low = min(color.r, min(color.g, color.b));
    let high = max(color.r, max(color.g, color.b));
    var clipped = color;
    if low < 0.0 {
        clipped = luma + ((clipped - luma) * luma) / max(luma - low, 0.00001);
    }
    if high > 1.0 {
        clipped = luma + ((clipped - luma) * (1.0 - luma)) / max(high - luma, 0.00001);
    }
    return clipped;
}

fn set_lum(color: vec3<f32>, luma: f32) -> vec3<f32> {
    return clip_color(color + (luma - blend_lum(color)));
}

fn blend_sat(color: vec3<f32>) -> f32 {
    return max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
}

fn set_sat(color: vec3<f32>, saturation: f32) -> vec3<f32> {
    let low = min(color.r, min(color.g, color.b));
    let high = max(color.r, max(color.g, color.b));
    if high <= low {
        return vec3(0.0);
    }
    return (color - low) * saturation / (high - low);
}

/// Hue angle in turns, taken from the RGB hexagon's chroma plane.
fn hue_angle(color: vec3<f32>) -> f32 {
    let alpha = color.r - 0.5 * (color.g + color.b);
    let beta = 0.8660254 * (color.g - color.b);
    return atan2(beta, alpha) / TAU;
}

fn hue_rotate(color: vec3<f32>, turns: f32) -> vec3<f32> {
    let angle = turns * TAU;
    let axis = normalize(vec3(1.0));
    return color * cos(angle)
        + cross(axis, color) * sin(angle)
        + axis * dot(axis, color) * (1.0 - cos(angle));
}

fn blend_screen(back: vec3<f32>, front: vec3<f32>) -> vec3<f32> {
    return back + front - back * front;
}

fn blend_color_dodge(back: vec3<f32>, front: vec3<f32>) -> vec3<f32> {
    let dodged = min(vec3(1.0), back / max(vec3(1.0) - front, vec3(0.00001)));
    let saturated = select(dodged, vec3(1.0), front >= vec3(1.0));
    return select(saturated, vec3(0.0), back <= vec3(0.0));
}

fn blend_color_burn(back: vec3<f32>, front: vec3<f32>) -> vec3<f32> {
    let burned = vec3(1.0) - min(vec3(1.0), (vec3(1.0) - back) / max(front, vec3(0.00001)));
    let floored = select(burned, vec3(0.0), front <= vec3(0.0));
    return select(floored, vec3(1.0), back >= vec3(1.0));
}

fn blend_hard_light(back: vec3<f32>, front: vec3<f32>) -> vec3<f32> {
    let low = 2.0 * back * front;
    let high = blend_screen(back, 2.0 * front - vec3(1.0));
    return select(low, high, front > vec3(0.5));
}

fn soft_light_curve(back: vec3<f32>) -> vec3<f32> {
    let low = ((16.0 * back - vec3(12.0)) * back + vec3(4.0)) * back;
    return select(sqrt(max(back, vec3(0.0))), low, back <= vec3(0.25));
}

fn blend_soft_light(back: vec3<f32>, front: vec3<f32>) -> vec3<f32> {
    let darkened = back - (vec3(1.0) - 2.0 * front) * back * (vec3(1.0) - back);
    let lightened = back + (2.0 * front - vec3(1.0)) * (soft_light_curve(back) - back);
    return select(lightened, darkened, front <= vec3(0.5));
}

fn blend_color(back: vec3<f32>, front: vec3<f32>, mode: u32) -> vec3<f32> {
    var result = front;
    switch mode {
        case 1u: {
            result = back + front;
        }
        case 2u: {
            result = blend_screen(back, front);
        }
        case 3u: {
            result = back * front;
        }
        case 4u: {
            result = abs(back - front);
        }
        case 5u: {
            result = max(back, front);
        }
        case 6u: {
            result = min(back, front);
        }
        case 7u: {
            result = blend_hard_light(front, back);
        }
        case 8u: {
            result = blend_color_dodge(back, front);
        }
        case 9u: {
            result = blend_color_burn(back, front);
        }
        case 10u: {
            result = blend_hard_light(back, front);
        }
        case 11u: {
            result = blend_soft_light(back, front);
        }
        case 12u: {
            result = back + front - 2.0 * back * front;
        }
        case 13u: {
            result = back + front - vec3(1.0);
        }
        case 14u: {
            let burn = blend_color_burn(back, 2.0 * front);
            let dodge = blend_color_dodge(back, 2.0 * (front - vec3(0.5)));
            result = select(dodge, burn, front <= vec3(0.5));
        }
        case 15u: {
            result = back + 2.0 * front - vec3(1.0);
        }
        case 16u: {
            let darker = min(back, 2.0 * front);
            let lighter = max(back, 2.0 * front - vec3(1.0));
            result = select(lighter, darker, front <= vec3(0.5));
        }
        case 17u: {
            result = select(vec3(0.0), vec3(1.0), (back + front) >= vec3(1.0));
        }
        case 18u: {
            result = back - front;
        }
        case 19u: {
            result = back / max(front, vec3(0.00001));
        }
        case 20u: {
            result = set_lum(set_sat(front, blend_sat(back)), blend_lum(back));
        }
        case 21u: {
            result = set_lum(set_sat(back, blend_sat(front)), blend_lum(back));
        }
        case 22u: {
            result = set_lum(front, blend_lum(back));
        }
        case 23u: {
            result = set_lum(back, blend_lum(front));
        }
        case 24u: {
            result = select(front, back, blend_lum(back) < blend_lum(front));
        }
        case 25u: {
            result = select(front, back, blend_lum(back) > blend_lum(front));
        }
        // --- Signature modes. Destructive by design; they are instruments,
        // --- not correctness-preserving compositing operators.
        case 26u: {
            // Negation: difference that reflects off black instead of
            // reaching it, so overlapping darks stay luminous.
            result = vec3(1.0) - abs(vec3(1.0) - back - front);
        }
        case 27u: {
            // The layer's brightness drives how far the backdrop inverts,
            // so bright footage punches a photographic negative through.
            result = mix(back, vec3(1.0) - back, blend_lum(front));
        }
        case 28u: {
            result = min(vec3(1.0), back * back / max(vec3(1.0) - front, vec3(0.00001)));
        }
        case 29u: {
            result = min(vec3(1.0), front * front / max(vec3(1.0) - back, vec3(0.00001)));
        }
        case 30u: {
            result = min(back, front) - max(back, front) + vec3(1.0);
        }
        case 31u: {
            // Rotates the backdrop around the grey axis by the layer's own hue
            // angle: identity on greyscale layers, a spinning colour wheel on
            // saturated ones.
            result = hue_rotate(back, hue_angle(front));
        }
        case 32u: {
            // Triangle-wave folding. The layer sets the fold count per channel,
            // so a gradient becomes contour bands that march with the footage.
            let folds = vec3(1.0) + front * 7.0;
            result = abs(fract(back * folds * 0.5) * 2.0 - vec3(1.0));
        }
        case 33u: {
            // Both layers quantise to 5 bits and exclusive-or. Neighbouring
            // input values land far apart, which is the point.
            let levels = 31.0;
            let back_code = vec3<u32>(clamp(back, vec3(0.0), vec3(1.0)) * levels + vec3(0.5));
            let front_code = vec3<u32>(clamp(front, vec3(0.0), vec3(1.0)) * levels + vec3(0.5));
            result = vec3<f32>(back_code ^ front_code) / levels;
        }
        case 34u: {
            // Solarisation with a per-channel threshold supplied by the layer.
            result = select(back, vec3(1.0) - back, back > front);
        }
        default: {
            result = front;
        }
    }
    return clamp(result, vec3(0.0), vec3(1.0));
}

fn composite(back: vec4<f32>, straight_front: vec4<f32>, level: f32, mode: u32) -> vec4<f32> {
    let front_alpha = clamp(straight_front.a * level, 0.0, 1.0);
    let back_alpha = clamp(back.a, 0.0, 1.0);
    let back_color = back.rgb / max(back_alpha, 0.00001);
    let blended = blend_color(back_color, straight_front.rgb, mode);
    let rgb = (1.0 - front_alpha) * back.rgb
        + front_alpha * ((1.0 - back_alpha) * straight_front.rgb + back_alpha * blended);
    let alpha = front_alpha + back_alpha * (1.0 - front_alpha);
    return vec4(rgb, alpha);
}
