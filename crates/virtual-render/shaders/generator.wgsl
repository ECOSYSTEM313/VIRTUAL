// Draws a generator's picture. The processor has its own painter for the same
// description (crates/virtual-generate: painter.rs, field.rs, finish.rs).
// Every formula here follows it: change both, and the test that compares them
// will tell whether they still agree.

const TAU: f32 = 6.283185307179586;
const PI: f32 = 3.141592653589793;
/// Light is stored this much smaller. Half floats end at 65504, which many
/// lines on top of each other would pass.
const STORE: f32 = 0.0625;
const STORED_MOST: f32 = 60000.0;
const CELL_TABLE: i32 = 32;
const SPECTRUM_BINS: f32 = 64.0;

struct Frame {
    /// Width and height, the share of old light that stays, exposure.
    size: vec4f,
    turn: array<vec4f, 3>,
    /// Centre and the inverse of the fitted radius.
    center: vec4f,
    /// Pixels per unit, perspective, depth fade, line width.
    lens: vec4f,
    /// Length, heads, spread, phase.
    trace: vec4f,
    echoes: array<vec4f, 6>,
    /// Glow, wedges, transparent.
    finish: vec4f,
    /// Sine and cosine of the spin, inverse zoom, reveal.
    place: vec4f,
    /// Half the frame in its own units, and the distance to a corner.
    aspect: vec4f,
    /// The numbers of the field being drawn.
    shade: array<vec4f, 4>,
    palette: array<vec4f, 256>,
}

struct Blur {
    direction: vec2i,
    reach: i32,
    unused: i32,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var close: texture_2d<f32>;
@group(1) @binding(2) var wide: texture_2d<f32>;
@group(1) @binding(3) var smooth_sampler: sampler;
@group(1) @binding(4) var<storage, read> data: array<vec4f>;
@group(1) @binding(5) var chemicals: texture_2d<f32>;
@group(2) @binding(0) var<uniform> blur: Blur;

@vertex
fn vs_whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

// ---------------------------------------------------------------- trails

@fragment
fn fs_keep(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let light = min(textureLoad(picture, vec2i(at.xy), 0).rgb, vec3f(STORED_MOST));
    return vec4f(light * frame.size.z, 0.0);
}

// ----------------------------------------------------------------- lines

struct Line {
    @builtin(position) at: vec4f,
    @location(0) @interpolate(flat) ends: vec4f,
    @location(1) @interpolate(flat) color: vec3f,
}

struct Point {
    at: vec2f,
    fade: f32,
}

fn project(point: vec3f) -> Point {
    let p = (point - frame.center.xyz) * frame.center.w;
    let q = vec3f(dot(frame.turn[0].xyz, p), dot(frame.turn[1].xyz, p), dot(frame.turn[2].xyz, p));
    let divide = CAMERA_DISTANCE / max(CAMERA_DISTANCE - q.z, 0.2);
    let s = 1.0 + (divide - 1.0) * frame.lens.y;
    var out: Point;
    out.at = frame.size.xy * 0.5 + vec2f(q.x, -q.y) * s * frame.lens.x;
    out.fade = 1.0 - frame.lens.z * (1.0 - clamp((q.z + 1.0) * 0.5, 0.0, 1.0));
    return out;
}

fn nowhere() -> Line {
    var line: Line;
    line.at = vec4f(2.0, 2.0, 2.0, 1.0);
    return line;
}

/// Six vertices for each stretch of the segment that is lit: one for a whole
/// path, two for each head of a trace, since a tail can wrap around.
@vertex
fn vs_line(
    @builtin(vertex_index) index: u32,
    @location(0) start: vec4f,
    @location(1) end: vec4f,
    @location(2) path: vec4f,
) -> Line {
    var a = 0.0;
    var b = 1.0;
    if frame.trace.x < 1.0 {
        let span = path.y - path.x;
        if frame.trace.x <= 0.0 || span <= 1e-9 {
            return nowhere();
        }
        let stretch = index / 6u;
        let head = f32(stretch / 2u);
        let shift = f32(stretch % 2u);
        let tip = fract(frame.trace.w + path.z * frame.trace.z + head / frame.trace.y);
        let tail = tip - frame.trace.x / frame.trace.y;
        let from_ = max(path.x, tail + shift);
        let to_ = min(path.y, tip + shift);
        if to_ <= from_ {
            return nowhere();
        }
        a = clamp((from_ - path.x) / span, 0.0, 1.0);
        b = clamp((to_ - path.x) / span, 0.0, 1.0);
    }
    let near = project(mix(start.xyz, end.xyz, a));
    let far = project(mix(start.xyz, end.xyz, b));

    // Cut to the frame (Liang–Barsky): samples are counted along what is left.
    let width = frame.lens.w;
    let margin = width + 2.0;
    let d = far.at - near.at;
    let p = vec4f(-d.x, d.x, -d.y, d.y);
    let q = vec4f(
        near.at.x + margin,
        frame.size.x + margin - near.at.x,
        near.at.y + margin,
        frame.size.y + margin - near.at.y,
    );
    var enter = 0.0;
    var leave = 1.0;
    for (var side = 0; side < 4; side += 1) {
        if p[side] == 0.0 {
            if q[side] < 0.0 {
                return nowhere();
            }
        } else if p[side] < 0.0 {
            enter = max(enter, q[side] / p[side]);
        } else {
            leave = min(leave, q[side] / p[side]);
        }
    }
    if enter > leave {
        return nowhere();
    }
    let from_at = near.at + d * enter;
    let to_at = near.at + d * leave;

    // A box around everything a sample can touch.
    let along = to_at - from_at;
    let extent = length(along);
    var forward = vec2f(1.0, 0.0);
    if extent > 1e-6 {
        forward = along / extent;
    }
    let sideways = vec2f(-forward.y, forward.x);
    var corners = array<vec2f, 6>(
        vec2f(0.0, -1.0), vec2f(1.0, -1.0), vec2f(0.0, 1.0),
        vec2f(0.0, 1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    );
    let corner = corners[index % 6u];
    let at = mix(from_at - forward * 1.5, to_at + forward * 1.5, corner.x)
        + sideways * corner.y * (width * 0.5 + 1.5);

    let echo = min(u32(path.w), 23u);
    let light = frame.echoes[echo / 4u][echo % 4u] * end.w
        * frame.size.w * (near.fade + far.fade) * 0.5;
    var line: Line;
    line.at = vec4f(at / frame.size.xy * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    line.ends = vec4f(from_at, to_at);
    line.color = frame.palette[u32(clamp(start.w, 0.0, 1.0) * 255.0)].rgb * light;
    return line;
}

/// The processor walks along a line and drops a soft 2 × 2 pixel spot at every
/// step. This adds up the spots that reach one pixel.
@fragment
fn fs_line(line: Line) -> @location(0) vec4f {
    let start = line.ends.xy;
    let d = line.ends.zw - start;
    let extent = length(d);
    let steps = clamp(ceil(extent), 1.0, MAX_STEPS);
    let stride = d / steps;
    let across = max(ceil(frame.lens.w), 1.0);
    let spacing = frame.lens.w / across;
    let first = -(across - 1.0) * 0.5 * spacing;
    let from_start = line.at.xy - start;
    // Spots reach the corner of a pixel, no further.
    let reach = 1.4143;
    var normal = vec2f(0.0);
    var lane = 0.0;
    var last_lane = across - 1.0;
    var first_step = 0.0;
    var last_step = steps - 1.0;
    if extent > 1.2e-7 {
        normal = vec2f(-d.y, d.x) / extent;
        let side = dot(from_start, normal);
        lane = max(lane, ceil((side - reach - first) / spacing));
        last_lane = min(last_lane, floor((side + reach - first) / spacing));
        let along = dot(from_start, d) / extent;
        let pace = extent / steps;
        first_step = max(first_step, ceil((along - reach) / pace));
        last_step = min(last_step, floor((along + reach) / pace));
    }
    var sum = 0.0;
    for (; lane <= last_lane; lane += 1.0) {
        let from_lane = from_start - normal * (first + lane * spacing);
        for (var index = first_step; index <= last_step; index += 1.0) {
            let weight = max(vec2f(0.0), 1.0 - abs(from_lane - stride * index));
            sum += weight.x * weight.y;
        }
    }
    return vec4f(line.color * (spacing * sum * STORE), 0.0);
}

// ---------------------------------------------------------------- fields

/// A smooth wave with period 1, close to a sine but far cheaper.
fn wave(turns: f32) -> f32 {
    let x = fract(turns);
    let side = select(-1.0, 1.0, x < 0.5);
    let y = select(x - 0.5, x, x < 0.5);
    return side * 16.0 * y * (0.5 - y);
}

fn ease(low: f32, high: f32, x: f32) -> f32 {
    let t = clamp((x - low) / (high - low), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

/// From a pixel to the space the pictures are drawn in.
fn place(at: vec2f) -> vec2f {
    let p = (at / frame.size.xy * 2.0 - 1.0) * vec2f(frame.aspect.x, -frame.aspect.y);
    let sin_ = frame.place.x;
    let cos_ = frame.place.y;
    return vec2f(p.x * cos_ + p.y * sin_, p.y * cos_ - p.x * sin_) * frame.place.z;
}

/// `shown` holds a tone, 0‥1 through the palette, and a brightness.
fn paint(p: vec2f, shown: vec2f) -> vec4f {
    var light = shown.y;
    let reveal = frame.place.w;
    if reveal < 1.0 {
        light *= 1.0 - ease(reveal * 1.1 - 0.1, reveal * 1.1, length(p) / frame.aspect.z);
    }
    let base = frame.palette[u32(clamp(shown.x, 0.0, 1.0) * 255.0)].rgb;
    // The final tone curve bends each channel alone, which fades strong
    // colours. Undo it in advance and keep the ramp's own colour.
    let strength = light / (1.0 + max(base.r, max(base.g, base.b)) * light);
    let mapped = min(base * strength, vec3f(0.96));
    return vec4f(mapped / (1.0 - mapped) * (frame.size.w * STORE), 0.0);
}

@fragment
fn fs_plasma(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = place(at.xy);
    let frequency = frame.shade[0].x;
    let fold = frame.shade[0].y;
    let detail = frame.shade[0].z;
    let bass = frame.shade[0].w;
    let offset = frame.shade[1].xyz;
    let t = frame.shade[2];
    let t4 = frame.shade[1].w;
    var u = p.x * frequency + offset.x;
    var v = p.y * frequency + offset.y;
    // Each fold bends the space the next one is drawn in.
    let a = vec2f(u + fold * wave(v * 1.1 + t.x), v + fold * wave(u * 0.9 - t.y));
    u = a.x + fold * 0.6 * wave(a.y * 1.9 - t.z + offset.z);
    v = a.y + fold * 0.6 * wave(a.x * 1.7 + t.w);
    let height = (wave(u + t4) + wave(v * 1.2 - t.x) + wave((u + v) * 0.7 + t.y)) / 3.0;
    let bands = 0.5 + 0.5 * wave(height * detail * 0.5 + t.z);
    let light = 0.12 + 0.88 * bands * bands;
    return paint(p, vec2f(0.5 + 0.5 * height, light * (1.5 + bass * 1.2)));
}

@fragment
fn fs_liquid(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = place(at.xy);
    let count = u32(frame.shade[0].x);
    let rim = frame.shade[0].y;
    var sum = 0.0;
    var tone = 0.0;
    for (var index = 0u; index < count; index += 1u) {
        let drop = data[index];
        let d = p - drop.xy;
        let pull = drop.z / (dot(d, d) + 0.0008);
        sum += pull;
        tone += pull * drop.w;
    }
    let inside = ease(0.92, 1.08, sum);
    let edge = ease(0.8, 1.0, sum) * (1.0 - ease(1.05, 1.9, sum));
    let body = inside * (0.55 + 0.45 * min(sum * 0.25, 1.0));
    let near = min(sum * 0.55, 1.0);
    let halo = near * near * near * 0.25;
    let light = (body * (1.0 - rim * 0.75) + edge * (0.4 + rim * 1.6) + halo) * 1.7;
    return paint(p, vec2f(tone / max(sum, 1e-6), light));
}

fn julia(start: vec2f) -> vec2f {
    let limit = i32(frame.shade[0].x);
    let drift = frame.shade[0].z;
    let c = frame.shade[1].xy;
    var z = start;
    var nearest = 1e30;
    for (var index = 0; index < limit; index += 1) {
        let squares = z * z;
        let distance = squares.x + squares.y;
        if distance > 64.0 {
            let escape = f32(index) + 1.0 - log2(log(distance) * 0.5);
            let light = pow(clamp(escape / 30.0, 0.0, 1.0), 1.8);
            return vec2f(wave(escape * 0.021 + drift) * 0.5 + 0.5, light * 2.2);
        }
        nearest = min(nearest, distance);
        z = vec2f(squares.x - squares.y, 2.0 * z.x * z.y) + c;
    }
    // The inside is lit by how close its orbit comes to the middle.
    let orbit = sqrt(nearest);
    return vec2f(min(orbit, 1.0), max(1.0 - orbit, 0.0) * 0.5);
}

@fragment
fn fs_julia(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = place(at.xy);
    return paint(p, julia(p * frame.shade[0].y));
}

@fragment
fn fs_cells(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = place(at.xy);
    let wall = frame.shade[0].y;
    let q = p * frame.shade[0].x + 100.0;
    let cell = floor(q);
    let inner = q - cell;
    var first = 1e30;
    var second = 1e30;
    var tone = 0.0;
    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            let wrapped = ((vec2i(cell) + vec2i(dx, dy)) % CELL_TABLE + CELL_TABLE) % CELL_TABLE;
            let point = data[wrapped.y * CELL_TABLE + wrapped.x];
            let o = vec2f(f32(dx), f32(dy)) + point.xy - inner;
            let distance = dot(o, o);
            if distance < first {
                second = first;
                first = distance;
                tone = point.z;
            } else if distance < second {
                second = distance;
            }
        }
    }
    let gap = sqrt(second) - sqrt(first);
    let line = 1.0 - ease(0.0, wall, gap);
    let bin = u32(tone * (SPECTRUM_BINS - 1.0));
    let heard = data[u32(CELL_TABLE * CELL_TABLE) + bin / 4u][bin % 4u];
    let fill = (0.18 + heard * 1.6) * max(1.0 - sqrt(first), 0.0);
    return paint(p, vec2f(tone, line * 1.5 + fill));
}

@fragment
fn fs_reaction(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = place(at.xy);
    let size = frame.shade[0].xy;
    let raw = (vec2f(p.x, -p.y) / frame.aspect.xy + 1.0) * 0.5 * size - 0.5;
    let q = raw - floor(raw / size) * size;
    let low = min(vec2i(q), vec2i(size) - 1);
    let high = (low + 1) % vec2i(size);
    let t = q - vec2f(low);
    let a = textureLoad(chemicals, low, 0).g;
    let b = textureLoad(chemicals, vec2i(high.x, low.y), 0).g;
    let c = textureLoad(chemicals, vec2i(low.x, high.y), 0).g;
    let d = textureLoad(chemicals, high, 0).g;
    let amount = mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
    // Light from the upper left turns the ridges into relief.
    let slope = (b + d - a - c) + (c + d - a - b);
    let ridge = ease(0.08, 0.3, amount);
    let shine = clamp(slope * 3.0, 0.0, 1.0) * ridge;
    return paint(p, vec2f(min(amount * 2.6, 1.0), ridge * 1.1 + shine * 1.8));
}

/// Starts the chemicals over if asked to, and drops in the stains.
@fragment
fn fs_stain(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let here = vec2i(at.xy);
    let size = vec2i(frame.shade[0].xy);
    var mixture = vec2f(1.0, 0.0);
    if frame.shade[0].z == 0.0 {
        mixture = textureLoad(chemicals, here, 0).rg;
    }
    let count = u32(frame.shade[0].w);
    for (var index = 0u; index < count; index += 1u) {
        let stain = data[index];
        // The shorter way around: the grid wraps.
        let apart = abs(here - vec2i(stain.xy)) % size;
        let distance = length(vec2f(min(apart, size - apart)));
        if distance <= stain.z {
            mixture = select(vec2f(1.0, 0.0), vec2f(0.5, 0.35), distance < stain.z * 0.7);
        }
    }
    return vec4f(mixture, 0.0, 0.0);
}

/// One step of the reaction.
@fragment
fn fs_react(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let here = vec2i(at.xy);
    let size = vec2i(frame.shade[0].xy);
    let low = (here + size - 1) % size;
    let high = (here + 1) % size;
    let mixture = textureLoad(chemicals, here, 0).rg;
    let sides = textureLoad(chemicals, vec2i(low.x, here.y), 0).rg
        + textureLoad(chemicals, vec2i(high.x, here.y), 0).rg
        + textureLoad(chemicals, vec2i(here.x, low.y), 0).rg
        + textureLoad(chemicals, vec2i(here.x, high.y), 0).rg;
    let corners = textureLoad(chemicals, low, 0).rg
        + textureLoad(chemicals, vec2i(high.x, low.y), 0).rg
        + textureLoad(chemicals, vec2i(low.x, high.y), 0).rg
        + textureLoad(chemicals, high, 0).rg;
    let spread = sides * 0.2 + corners * 0.05 - mixture;
    let feed = frame.shade[1].x;
    let kill = frame.shade[1].y;
    let react = mixture.x * mixture.y * mixture.y;
    let next = vec2f(
        mixture.x + spread.x - react + feed * (1.0 - mixture.x),
        mixture.y + 0.5 * spread.y + react - (kill + feed) * mixture.y,
    );
    return vec4f(clamp(next, vec2f(0.0), vec2f(1.0)), 0.0, 0.0);
}

// ------------------------------------------------------------- finishing

fn wrap(value: f32, side: f32) -> f32 {
    return value - floor(value / side) * side;
}

/// Folds the picture into mirrored wedges.
@fragment
fn fs_mirror(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let half_size = frame.size.xy * 0.5;
    let p = at.xy - half_size;
    let radius = length(p);
    let wedge = TAU / frame.finish.y;
    // Fold the angle into one half wedge about straight up.
    var bearing = 0.0;
    if radius > 0.0 {
        bearing = atan2(p.x, -p.y);
    }
    let folded = abs(wrap(bearing + PI / 2.0, wedge) - wedge * 0.5);
    let looked = half_size + radius * vec2f(sin(folded), -cos(folded));
    // Wide frames reach past the short side; reflect back instead of running
    // out of picture.
    let twice = frame.size.xy * 2.0;
    let wrapped = looked - floor(looked / twice) * twice;
    let inside = select(wrapped, twice - wrapped, wrapped > frame.size.xy);
    let light = textureSampleLevel(picture, smooth_sampler, inside / frame.size.xy, 0.0);
    return vec4f(light.rgb, 0.0);
}

/// Averages blocks of 4 × 4 pixels: glow is soft and needs no more.
@fragment
fn fs_shrink(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let corner = vec2i(at.xy) * 4;
    let size = vec2i(frame.size.xy);
    let rows = min(4, size.y - corner.y);
    let columns = min(4, size.x - corner.x);
    var sum = vec3f(0.0);
    for (var y = 0; y < rows; y += 1) {
        for (var x = 0; x < columns; x += 1) {
            // One blinding pixel must not light the room.
            sum += min(textureLoad(picture, corner + vec2i(x, y), 0).rgb, vec3f(4.0 * STORE));
        }
    }
    return vec4f(sum / f32(max(rows, 1) * 4), 0.0);
}

@fragment
fn fs_blur(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let here = vec2i(at.xy);
    let size = vec2i(textureDimensions(picture));
    var sum = vec3f(0.0);
    for (var offset = -blur.reach; offset <= blur.reach; offset += 1) {
        let there = here + blur.direction * offset;
        if all(there >= vec2i(0)) && all(there < size) {
            sum += textureLoad(picture, there, 0).rgb;
        }
    }
    return vec4f(sum / f32(2 * blur.reach + 1), 0.0);
}

/// Adds the glow and turns light into the bytes a deck shows: Reinhard per
/// channel. Transparent output stores straight alpha equal to the brightest
/// channel, so colour × alpha over black looks the same as the opaque picture.
@fragment
fn fs_finish(@builtin(position) at: vec4f) -> @location(0) vec4f {
    var light = min(textureLoad(picture, vec2i(at.xy), 0).rgb, vec3f(STORED_MOST));
    if frame.finish.x > 0.0 {
        let uv = at.xy * 0.25 / vec2f(textureDimensions(wide));
        light += (textureSampleLevel(wide, smooth_sampler, uv, 0.0).rgb * 0.7
            + textureSampleLevel(close, smooth_sampler, uv, 0.0).rgb * 0.5) * frame.finish.x * 1.6;
    }
    light /= STORE;
    let mapped = light / (1.0 + light);
    if frame.finish.z == 0.0 {
        return vec4f(mapped, 1.0);
    }
    let alpha = max(mapped.r, max(mapped.g, mapped.b));
    if alpha <= 1.0 / 512.0 {
        return vec4f(0.0);
    }
    return vec4f(mapped / alpha, alpha);
}
