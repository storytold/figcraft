// A glass pane's pixel: the backdrop seen through a thick lens that curves down at the rim, bent
// towards the shape's core (or, with `splay`, away from the layer's centre), each colour channel by
// a slightly different amount (dispersion), the bevel catching the light as a thin rim and a faint
// gradient across the curve — the same arithmetic the CPU paints with (render `glass.rs`).

struct Params {
    cw: f32,
    ch: f32,
    m: f32,
    pad: f32,
    depth: f32,
    bevel: f32,
    refraction: f32,
    dispersion: f32,
    splay: f32,
    band: f32,
    reach: f32,
    floor: f32,
    fall: f32,
    intensity: f32,
    light_x: f32,
    light_y: f32,
    centre_x: f32,
    centre_y: f32,
    // Pad to 80 bytes (a multiple of 16, as a uniform struct must be).
    _pad0: f32,
    _pad1: f32,
};

@group(0) @binding(0) var frosted: texture_2d<f32>;
@group(0) @binding(1) var frosted_sampler: sampler;
@group(0) @binding(2) var coverage: texture_2d<f32>;
@group(0) @binding(3) var distance: texture_2d<f32>;
@group(0) @binding(4) var normals: texture_2d<f32>;
@group(0) @binding(5) var toward: texture_2d<f32>;
@group(0) @binding(6) var<uniform> p: Params;

// The CPU's constants (render `glass.rs`).
const PROFILE_EXP: f32 = 3.5;
const MAX_BEND: f32 = 0.999;
const RIM_BEND: f32 = 0.2;
const HL_LO: f32 = 0.35;
const HL_SECONDARY: f32 = 0.6;
const BROAD: f32 = 0.05;
const ONE_SAMPLE_SPLIT_PX: f32 = 1.0 / 256.0;
const DISPERSION_STEPS: i32 = 8;

// `x` from `a` to `b` as 0 to 1, clamped (a span under 1e-5 counts as 1e-5).
fn lin(a: f32, b: f32, x: f32) -> f32 {
    return clamp((x - a) / max(b - a, 1e-5), 0.0, 1.0);
}

// `x` from `a` to `b` as a smooth 0-to-1 step (Hermite), clamped.
fn smoothstep_(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp((x - a) / max(b - a, 1e-5), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// How much of the rim light falls `x` pixels in from the edge, for a `bevel` pixels deep.
fn rim_light_at(x: f32, bevel: f32) -> f32 {
    return smoothstep_(-bevel - 0.001, -0.2 * bevel, -x);
}

// How much light an edge catches, `facing` the cosine between its outward normal and the light.
fn catches(facing: f32) -> f32 {
    return smoothstep_(HL_LO, 1.0, facing) + HL_SECONDARY * smoothstep_(HL_LO, 1.0, -facing);
}

// How strongly the gradient across the curve shows `x` pixels in from the edge.
fn sheen_at(x: f32, depth: f32, bevel: f32) -> f32 {
    let v = lin(-depth, -bevel + 1e-4, -x);
    return v * v;
}

// How far the backdrop moves `x` pixels in from the edge: a thick lens's profile.
fn bend_at(x: f32, depth: f32, bevel: f32, refraction: f32) -> f32 {
    if (x >= max(depth, 1e-4) + bevel) {
        return 0.0;
    }
    let sd = -x;
    let t = lin(-depth - bevel, -bevel, sd);
    let most = MAX_BEND * depth;
    let core = clamp(pow(t, PROFILE_EXP) * depth * refraction, -most, most);
    let rim = refraction * RIM_BEND * most;
    let u = lin(-bevel - 1e-4, -0.3 * bevel, sd);
    return core + (rim - core) * u;
}

// Bilinear sample of the premultiplied frosted backdrop at pixel coordinates `(x, y)` (centres at
// +0.5), each channel 0..=255; transparent outside. Matches the CPU's `sample`.
fn texel(xi: i32, yi: i32) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(frosted));
    if (xi < 0 || yi < 0 || xi >= dims.x || yi >= dims.y) {
        return vec4<f32>(0.0);
    }
    // Rgba8Unorm samples come back 0–1; the CPU works in 0–255 a channel.
    return textureLoad(frosted, vec2<i32>(xi, yi), 0) * 255.0;
}

fn sample(x: f32, y: f32) -> vec4<f32> {
    let q = vec2<f32>(x - 0.5, y - 0.5);
    let q0 = floor(q);
    let t = q - q0;
    let i0 = vec2<i32>(q0);
    let a = texel(i0.x, i0.y);
    let b = texel(i0.x + 1, i0.y);
    let c = texel(i0.x, i0.y + 1);
    let d = texel(i0.x + 1, i0.y + 1);
    let top = a + (b - a) * t.x;
    let bot = c + (d - c) * t.x;
    return top + (bot - top) * t.y;
}

// The backdrop seen at `(x, y)` moved by `(dx, dy)`, its channels split by `k`: red moves up to `k`
// further, blue up to `k` less, each smeared along the move by a triangular window of
// `DISPERSION_STEPS`. Matches the CPU's `dispersed`.
fn dispersed(x: f32, y: f32, dx: f32, dy: f32, k: f32) -> vec4<f32> {
    if (k < 0.001 || sqrt(dx * dx + dy * dy) * k < ONE_SAMPLE_SPLIT_PX) {
        let s = sample(x + dx, y + dy);
        return vec4<f32>(min(s.r, s.a), min(s.g, s.a), min(s.b, s.a), s.a);
    }
    let last = f32(DISPERSION_STEPS - 1);
    var acc = vec4<f32>(0.0);
    var sum = 0.0;
    for (var i = 1; i < DISPERSION_STEPS - 1; i = i + 1) {
        let t = f32(i) / last - 0.5;
        let w = 1.0 - abs(2.0 * t);
        let r = sample(x + dx * (1.0 + (t + 0.5) * k), y + dy * (1.0 + (t + 0.5) * k));
        let g = sample(x + dx * (1.0 + t * k), y + dy * (1.0 + t * k));
        let b = sample(x + dx * (1.0 + (t - 0.5) * k), y + dy * (1.0 + (t - 0.5) * k));
        acc.x = acc.x + r.r * w;
        acc.y = acc.y + g.g * w;
        acc.z = acc.z + b.b * w;
        acc.w = acc.w + max(r.a, max(g.a, b.a)) * w;
        sum = sum + w;
    }
    let a = acc.w / sum;
    return vec4<f32>(min(acc.x / sum, a), min(acc.y / sum, a), min(acc.z / sum, a), a);
}

// `base` (premultiplied 0–255) with `add` (levels) added to its colour, at coverage `c`. Where that
// is more than the backdrop's alpha holds the alpha rises with it, so the light shows there too.
// Matches the CPU's `lit`.
fn lit(base: vec4<f32>, add: f32, c: f32) -> vec4<f32> {
    let col = base.rgb + vec3<f32>(add);
    let a = clamp(max(max(base.a, 0.0), max(col.r, max(col.g, col.b))), 0.0, 255.0);
    let out = clamp(col, vec3<f32>(0.0), vec3<f32>(a)) * c;
    // Back to 0–1 for the Rgba8Unorm target.
    return vec4<f32>(
        round(clamp(out.x, 0.0, 255.0)),
        round(clamp(out.y, 0.0, 255.0)),
        round(clamp(out.z, 0.0, 255.0)),
        round(clamp(a * c, 0.0, 255.0)),
    ) / 255.0;
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let q = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(q * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let out = vec2<i32>(i32(pos.x), i32(pos.y));
    let at = out + vec2<i32>(i32(p.m), i32(p.m));
    let c = textureLoad(coverage, at, 0).r;
    if (c <= 0.0) {
        return vec4<f32>(0.0);
    }
    let d = textureLoad(distance, at, 0).r;
    let inward = textureLoad(normals, at, 0).rg;
    let tc = textureLoad(toward, at, 0).rg;
    let bx = f32(out.x) + p.pad + 0.5;
    let by = f32(out.y) + p.pad + 0.5;
    var base: vec4<f32>;
    var add = 0.0;
    if (d >= p.depth + p.bevel) {
        // Past the curve nothing bends and no light falls.
        base = dispersed(bx, by, 0.0, 0.0, 0.0);
    } else {
        // The curve's outward direction: away from its core (`tc` is inward), turned by `splay`
        // towards the way away from the centre (not renormalised: where the two part, less bends).
        var away = vec2<f32>(0.0);
        if (p.splay > 0.0) {
            let pxv = (f32(out.x) + 0.5) - p.centre_x;
            let pyv = (f32(out.y) + 0.5) - p.centre_y;
            let l = sqrt(pxv * pxv + pyv * pyv);
            if (l > 1e-6) {
                away = vec2<f32>(pxv / l, pyv / l);
            }
        }
        let out_dir = -tc * (1.0 - p.splay) + away * p.splay;
        let bend = bend_at(d, p.depth, p.bevel, p.refraction);
        let k = select(0.0, p.dispersion, bend != 0.0);
        base = dispersed(bx, by, -out_dir.x * bend, -out_dir.y * bend, k);
        let facing = -(inward.x * p.light_x + inward.y * p.light_y);
        let rim = rim_light_at(d, p.bevel) * catches(facing);
        let sheen = -(out_dir.x * p.light_x + out_dir.y * p.light_y) * sheen_at(d, p.depth, p.bevel) * BROAD;
        add = 255.0 * p.intensity * (rim + sheen);
    }
    return lit(base, add, c);
}
