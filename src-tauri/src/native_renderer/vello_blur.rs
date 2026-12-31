//! Blurs for Vello's views, on the GPU in compute shaders: what's blurred
//! is drawn by Vello into slots of a texture, which these blur in place, as
//! Skia blurs a layer, for the view to draw from like an image. Wide blurs
//! are blurred smaller, as Skia's are: the slot's averaged down in blocks
//! till the blur reaches 10 pixels at most, blurred, then scaled back up, through
//! glass if that's what it's for. Noise and grain are done the same way, over
//! what their layer drew, as draw.rs's shaders do them for Skia

use vello::{low_level::vello_encoding::Lately, wgpu};
use wgpu::hal::api::Dx12;
use windows::core::Interface as _;
use windows::Win32::Graphics::Direct3D12::{ID3D12Device1, ID3D12Pageable, ID3D12Resource, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

const SHADER: &str = r#"
struct Blur {
    // Its slot in the texture Vello drew into, level 0
    slot: vec4<i32>,
    // Where it's blurred, in the work textures, at its level
    work: vec4<i32>,
    // How far it's blurred each way, at its level and at level 0
    reach: vec2<f32>,
    full_reach: vec2<f32>,
    // The area it's clamped to, from the slot's corner, level 0
    clamp: vec4<f32>,
    // Noise's and grain's octaves, for the seed of their own
    octave_set: u32,
    // Whether it's how high a shape of glass is, kept as `split` does
    height: u32,
    level: u32,
    // 1 to a box, 2 to a flat one, which takes none of what's outside it away
    clamped: u32,
    // Blurred, noise over it, or grain
    kind: u32,
    // Noise's kind: multitone, monotone or duotone. Of a blur, 1 where it's of
    // its pixels alone, as they're as big as Figma's
    noise: u32,
    density: f32,
    // Grain alone: 1 where it's kept to what's drawn's outline, 2 where
    // that's blurred
    clipped: u32,
    // From a pixel of the slot to the effect's own space
    to_effect: vec4<f32>,
    to_effect_at: vec2<f32>,
    frequency: vec2<f32>,
    center: vec2<f32>,
    // Which glass it is
    glass: u32,
    zero: u32,
    color: vec4<f32>,
    secondary: vec4<f32>,
    // How far grain moves what's drawn for each 1 its fields are from 0,
    // in the slot's pixels
    push: vec4<f32>,
}

// Glass, in its layer's units, from the layer's middle, worked out in a slot
// of its own, `out`
struct Glass {
    // From a pixel of `out` to the layer
    to_layer: vec4<f32>,
    to_layer_at: vec2<f32>,
    // Half the layer's size
    half_size: vec2<f32>,
    // Back to the pixels of `out`, but for where it starts
    to_slot: vec4<f32>,
    radii: vec4<f32>,
    smoothings: vec4<f32>,
    // Where the light's from, and how strong it is
    light: vec2<f32>,
    strength: f32,
    // How much of it bends from the middle, rather than in from its edge
    splay: f32,
    // How far in from its edge it bends what's under it, and how much
    distance: f32,
    intensity: f32,
    bevel: f32,
    dispersion: f32,
    // Rectangles' corners, all the same or not, or a shape
    kind: u32,
    height_level: u32,
    edge_level: u32,
    // 1 where it's drawn into what another effect's made from, which keeps
    // a pixel's colors only as far as it's there, 2 where it may show past
    // its edge, and 8 where it's drawn in a layer
    ways: u32,
    // Where a shape blurred by how far in it bends, and by its bevel, are
    // in the work texture
    height: vec4<i32>,
    edge: vec4<i32>,
    // What's under it all, the page's color or nothing
    page: vec4<f32>,
    out: vec4<i32>,
    // From a pixel of `out` to one of the slot of what's under it, and of
    // its shape's for how high it is and for its bevel: how many of those
    // one is, and where its corner is
    under: vec4<f32>,
    high: vec4<f32>,
    beveled: vec4<f32>,
}

fn under(g: Glass, p: vec2<f32>) -> vec2<f32> {
    return p * g.under.x + g.under.yz;
}

fn high(g: Glass, p: vec2<f32>) -> vec2<f32> {
    return p * g.high.x + g.high.yz;
}

fn beveled(g: Glass, p: vec2<f32>) -> vec2<f32> {
    return p * g.beveled.x + g.beveled.yz;
}

@group(0) @binding(0) var<storage, read> blurs: array<Blur>;
@group(0) @binding(1) var<storage, read> tiles: array<vec4<u32>>;
@group(0) @binding(2) var src: texture_2d<f32>;
@group(0) @binding(3) var work_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var slot_out: texture_storage_2d<rgba8unorm, write>;
// Figma's noise octaves: each one's seed and two gradient scales, 12 for each
// layer's seed
@group(0) @binding(5) var<storage, read> octaves: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read> glasses: array<Glass>;
@group(0) @binding(7) var between: sampler;
@group(0) @binding(8) var drawn_in: texture_2d<f32>;

struct At {
    blur: Blur,
    p: vec2<i32>,
    ok: bool,
}

fn at(wid: vec3<u32>, groups: vec3<u32>, lid: vec3<u32>) -> At {
    var out: At;
    let index = wid.x + wid.y * groups.x;
    if index >= arrayLength(&tiles) {
        out.ok = false;
        return out;
    }
    let tile = tiles[index];
    out.blur = blurs[tile.x];
    out.p = vec2<i32>(tile.yz * 16u + lid.xy);
    out.ok = true;
    return out;
}

fn load(rect: vec4<i32>, p: vec2<i32>) -> vec4<f32> {
    if any(p < vec2(0)) || any(p >= rect.zw) {
        return vec4(0.0);
    }
    return textureLoad(src, rect.xy + p, 0);
}

// How high a shape of glass is, as what half a float holds of it and in blue
// the rest. Glass goes by how steep it is, over as little as a hundredth of
// it, where half a float alone made steps of what's seen through it up close
fn split(height: f32) -> vec4<f32> {
    let held = unpack2x16float(pack2x16float(vec2(height, 0.0))).x;
    return vec4(0.0, 0.0, height - held, held);
}

fn whole(c: vec4<f32>) -> f32 {
    return c.a + c.b;
}

// Vello's slot, unpremultiplied, averaged in blocks of its level and
// premultiplied
@compute @workgroup_size(16, 16)
fn down(@builtin(workgroup_id) wid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let a = at(wid, groups, lid);
    if !a.ok || any(a.p >= a.blur.work.zw) {
        return;
    }
    let size = 1 << a.blur.level;
    var sum = vec4(0.0);
    for (var y = 0; y < size; y += 1) {
        for (var x = 0; x < size; x += 1) {
            let c = load(a.blur.slot, a.p * size + vec2(x, y));
            sum += vec4(c.rgb * c.a, c.a);
        }
    }
    sum /= f32(size * size);
    if a.blur.height != 0u {
        sum = split(sum.a);
    }
    textureStore(work_out, a.blur.work.xy + a.p, sum);
}

// Weighted as Figma's blurs are, less evenly from the middle to `reach`
fn tent(p: vec2<i32>, rect: vec4<i32>, step: vec2<i32>, reach: f32, exact: u32) -> vec4<f32> {
    var sum = load(rect, p);
    // Narrower than its neighbors are apart, as much of them as spreads it as
    // far as the whole of it would, rather than none at all
    if reach < 1.2 && exact == 0u {
        let w = reach * reach / (12.0 - 2.0 * reach * reach);
        return (sum + (load(rect, p + step) + load(rect, p - step)) * w) / (1.0 + 2.0 * w);
    }
    var weights = 1.0;
    // Two neighbors at a time each way, taken from between them by the GPU
    // as Figma's blur takes them, where both are in `rect`
    let size = vec2<f32>(textureDimensions(src));
    for (var i = 1; f32(i) < reach; i += 2) {
        let near = 1.0 - f32(i) / reach;
        let far = max(1.0 - f32(i + 1) / reach, 0.0);
        let toward = far / (near + far);
        sum += pair(rect, p + step * i, step, near, far, toward, size) + pair(rect, p - step * i, -step, near, far, toward, size);
        weights += 2.0 * (near + far);
    }
    return sum / weights;
}

// `tent` of how high a shape of glass is, from its pixels alone, as the GPU
// takes what's between two only as near as a 256th
fn tent_of_height(p: vec2<i32>, rect: vec4<i32>, step: vec2<i32>, reach: f32) -> vec4<f32> {
    if reach < 1.2 {
        return split(whole(tent(p, rect, step, reach, 0u)));
    }
    var sum = whole(load(rect, p));
    var weights = 1.0;
    for (var i = 1; f32(i) < reach; i += 1) {
        let w = 1.0 - f32(i) / reach;
        sum += (whole(load(rect, p + step * i)) + whole(load(rect, p - step * i))) * w;
        weights += 2.0 * w;
    }
    return split(sum / weights);
}

// `at`, in pixels, as one of the 256 places between two that a texture's read
// at, and a bit past it, so it's that one whichever way it's rounded once it's
// divided by the texture's size, which goes by all that was drawn before
fn placed(at: vec2<f32>) -> vec2<f32> {
    return (floor(at * 256.0 + 0.5) + 0.25) / 256.0;
}

// `p` and the pixel `step` past it, weighted `near` and `far`, taken from
// `toward` of the way from one to the other
fn pair(rect: vec4<i32>, p: vec2<i32>, step: vec2<i32>, near: f32, far: f32, toward: f32, size: vec2<f32>) -> vec4<f32> {
    let next = p + step;
    if any(min(p, next) < vec2(0)) || any(max(p, next) >= rect.zw) {
        return load(rect, p) * near + load(rect, next) * far;
    }
    let at = vec2<f32>(rect.xy + p) + 0.5 + vec2<f32>(step) * toward;
    return textureSampleLevel(src, between, placed(at) / size, 0.0) * (near + far);
}

@compute @workgroup_size(16, 16)
fn horizontal(@builtin(workgroup_id) wid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let a = at(wid, groups, lid);
    if !a.ok || any(a.p >= a.blur.work.zw) {
        return;
    }
    if a.blur.height != 0u {
        textureStore(work_out, a.blur.work.xy + a.p, tent_of_height(a.p, a.blur.work, vec2(1, 0), a.blur.reach.x));
        return;
    }
    textureStore(work_out, a.blur.work.xy + a.p, tent(a.p, a.blur.work, vec2(1, 0), a.blur.reach.x, a.blur.noise));
}

@compute @workgroup_size(16, 16)
fn vertical(@builtin(workgroup_id) wid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let a = at(wid, groups, lid);
    if !a.ok || any(a.p >= a.blur.work.zw) {
        return;
    }
    if a.blur.height != 0u {
        textureStore(work_out, a.blur.work.xy + a.p, tent_of_height(a.p, a.blur.work, vec2(0, 1), a.blur.reach.y));
        return;
    }
    textureStore(work_out, a.blur.work.xy + a.p, tent(a.p, a.blur.work, vec2(0, 1), a.blur.reach.y, a.blur.noise));
}

// Figma's fractal noise, as draw.rs's FBM: gradient noise on a grid hashed
// as Figma does, in three octaves
// Never anything but 0, which the GPU's compiler isn't to know
var<private> zero: u32;

fn cell_hash(cell: vec2<f32>) -> f32 {
    var t = dot(cell, vec2(12.9898, 78.233));
    // Rounded before it's taken away, as Figma's is: the hash is down to the
    // last bit, which as one step the GPU keeps more of
    let turns = floor(t / 3.14159) * 3.14159;
    t = t - bitcast<f32>(bitcast<u32>(turns) ^ zero);
    return fract(sin(t * 2.71828) * 438.5453 + 1.73205);
}

fn component(cell: vec2<f32>, k: vec2<f32>, s: f32) -> f32 {
    return 2.0 * (fract(sin(dot(k, cell) * 0.0625) * (s + 312.0)) - 0.5);
}

// Corner `cell` of an octave's grid, whose hash is `a`
fn slope(cell: vec2<f32>, a: f32, octave: vec3<f32>) -> vec2<f32> {
    let s1 = octave.x * a * 1.61803 + 18.345;
    let s2 = octave.x * a * 0.61803 + 21.543;
    let gx = component(cell, vec2(12.42, 78.23) * octave.y, s1);
    let gy = component(cell, vec2(-19.98, 31.21) * octave.z, s2);
    return vec2(gx, gy) / length(vec2(gx, gy));
}

// What's worked out of the noise: the luminance of its first three fields,
// which as they're added up is noise of their slopes added up, or the first
// two, or all four. Each is how many slopes a corner has
const LUMA: u32 = 1u;
const PAIR: u32 = 2u;
const FIELDS: u32 = 4u;

struct Slopes {
    x: vec4<f32>,
    y: vec4<f32>,
}

// The first of the effect's octaves
var<private> first_octave: u32;

fn slopes(what: u32, octave: u32, cell: vec2<f32>) -> Slopes {
    let a = cell_hash(cell);
    let at = first_octave + octave;
    let g0 = slope(cell, a, octaves[at].xyz);
    let g1 = slope(cell, a, octaves[at + 3u].xyz);
    if what == PAIR {
        return Slopes(vec4(g0.x, g1.x, 0.0, 0.0), vec4(g0.y, g1.y, 0.0, 0.0));
    }
    let g2 = slope(cell, a, octaves[at + 6u].xyz);
    if what == LUMA {
        let g = 0.213 * g0 + 0.715 * g1 + 0.072 * g2;
        return Slopes(vec4(g.x, 0.0, 0.0, 0.0), vec4(g.y, 0.0, 0.0, 0.0));
    }
    let g3 = slope(cell, a, octaves[at + 9u].xyz);
    return Slopes(vec4(g0.x, g1.x, g2.x, g3.x), vec4(g0.y, g1.y, g2.y, g3.y));
}

// The corners of each octave's grid a tile's between, worked out once for all
// of its pixels, for the octaves there's room for: their slopes, packed.
// Without it each pixel's samples work out the same ones again and again
const ROOM: i32 = 8192;
var<workgroup> corners: array<u32, ROOM>;

struct Grid {
    // Its first corner, and the last a sample may be past
    low: vec2<f32>,
    high: vec2<f32>,
    // How many words a row of it takes, and the first's, less than nothing
    // where there was no room
    across: i32,
    start: i32,
}
var<private> grids: array<Grid, 3>;

// Works out the `index`th of the corners from `low` to `high`, both in the
// first octave's grid, and every 256th after it
fn gather(what: u32, low: vec2<f32>, high: vec2<f32>, index: u32) {
    let each = i32(what);
    var start = 0;
    for (var octave = 0u; octave < 3u; octave += 1u) {
        let scale = f32(1u << octave);
        let first = floor(low * scale);
        let size = vec2<i32>(min(floor(high * scale) - first, vec2(4096.0))) + 2;
        let all = size.x * size.y;
        if start + all * each > ROOM {
            grids[octave].start = -1;
            continue;
        }
        grids[octave] = Grid(first, first + vec2<f32>(size - 2), size.x * each, start);
        for (var i = i32(index); i < all; i += 256) {
            let found = slopes(what, octave, first + vec2(f32(i % size.x), f32(i / size.x)));
            let word = start + i * each;
            for (var field = 0; field < each; field += 1) {
                corners[word + field] = pack2x16snorm(vec2(found.x[field], found.y[field]));
            }
        }
        start += all * each;
    }
}

fn gathered(what: u32, word: i32) -> Slopes {
    let g0 = unpack2x16snorm(corners[word]);
    if what == LUMA {
        return Slopes(vec4(g0.x, 0.0, 0.0, 0.0), vec4(g0.y, 0.0, 0.0, 0.0));
    }
    let g1 = unpack2x16snorm(corners[word + 1]);
    if what == PAIR {
        return Slopes(vec4(g0.x, g1.x, 0.0, 0.0), vec4(g0.y, g1.y, 0.0, 0.0));
    }
    let g2 = unpack2x16snorm(corners[word + 2]);
    let g3 = unpack2x16snorm(corners[word + 3]);
    return Slopes(vec4(g0.x, g1.x, g2.x, g3.x), vec4(g0.y, g1.y, g2.y, g3.y));
}

// The noise at `q`, from -1.75 to 1.75
fn fbm(what: u32, q: vec2<f32>) -> vec4<f32> {
    var sum = vec4(0.0);
    for (var octave = 0u; octave < 3u; octave += 1u) {
        let scale = f32(1u << octave);
        let p = q * scale;
        var c = floor(p);
        var a: Slopes;
        var b: Slopes;
        var d: Slopes;
        var e: Slopes;
        if grids[octave].start >= 0 {
            c = clamp(c, grids[octave].low, grids[octave].high);
            let at = vec2<i32>(c - grids[octave].low);
            let across = grids[octave].across;
            let word = grids[octave].start + at.x * i32(what) + at.y * across;
            a = gathered(what, word);
            b = gathered(what, word + i32(what));
            d = gathered(what, word + across);
            e = gathered(what, word + across + i32(what));
        } else {
            a = slopes(what, octave, c);
            b = slopes(what, octave, c + vec2(1.0, 0.0));
            d = slopes(what, octave, c + vec2(0.0, 1.0));
            e = slopes(what, octave, c + vec2(1.0, 1.0));
        }
        let f = p - c;
        let u = f * f * (3.0 - 2.0 * f);
        let top = mix(f.x * a.x + f.y * a.y, (f.x - 1.0) * b.x + f.y * b.y, u.x);
        let bottom = mix(f.x * d.x + (f.y - 1.0) * d.y, (f.x - 1.0) * e.x + (f.y - 1.0) * e.y, u.x);
        sum += mix(top, bottom, u.y) / scale;
    }
    return sum;
}

// Where Figma takes noise and grain in a pixel, from its middle
const SAMPLES: u32 = 16u;
fn sample_at(i: u32) -> vec2<f32> {
    let at = quarter(i);
    switch i >> 2u {
        case 0u: { return at + vec2(-0.0625, -0.1875); }
        case 1u: { return at + vec2(0.1875, -0.0625); }
        case 2u: { return at + vec2(-0.1875, 0.0625); }
        default: { return at + vec2(0.0625, 0.1875); }
    }
}

// The middle of the quarter of a pixel that place is in, from the pixel's
fn quarter(i: u32) -> vec2<f32> {
    return vec2(f32(i & 1u), f32((i >> 1u) & 1u)) * 0.5 - 0.25;
}

fn band(v: f32, upper: bool, density: f32) -> f32 {
    let low = 10.0 * (select(0.25, 0.75, upper) - density / 4.0);
    let high = low + 10.0 * (density / 2.0);
    let x = v * 10.0;
    return step(low, x) * (1.0 - step(high, x));
}

// Figma's noise effect, as draw.rs's NOISE, at `q` in its grid
fn noise(b: Blur, q: vec2<f32>) -> vec4<f32> {
    if b.noise == 0u {
        let v = (fbm(FIELDS, q) + 1.0) / 2.0;
        let a = band(v.w, false, b.density) * b.color.a;
        return vec4((2.0 * v.xyz - 0.5) * a, a);
    }
    let luma = (fbm(LUMA, q).x + 1.0) / 2.0;
    let low = band(luma, false, b.density);
    if b.noise == 1u {
        return vec4(b.color.rgb, 1.0) * low * b.color.a;
    }
    if low == 1.0 {
        return vec4(b.secondary.rgb, 1.0) * b.secondary.a;
    }
    return vec4(b.color.rgb, 1.0) * band(luma, true, b.density) * b.color.a;
}

// Vello's slot at `p`, premultiplied
fn drawn(rect: vec4<i32>, p: vec2<i32>) -> vec4<f32> {
    let c = load(rect, p);
    return vec4(c.rgb * c.a, c.a);
}

// What the layer drew at a pixel, premultiplied, and how much of the pixel
// it covers
struct Part {
    color: vec4<f32>,
    covers: f32,
}

// What it drew at `p`. An edge's pixel is as seen through as it's covered,
// between one that's covered whole and one that's hardly so, but for what's
// `blurred`, which is seen through all over each pixel
fn part(rect: vec4<i32>, p: vec2<i32>, blurred: bool) -> Part {
    let c = load(rect, p);
    if blurred {
        return Part(vec4(c.rgb * c.a, c.a), 1.0);
    }
    if c.a <= 0.0 || c.a >= 1.0 {
        return Part(vec4(c.rgb * c.a, c.a), c.a);
    }
    let around = vec4(load(rect, p - vec2(1, 0)).a, load(rect, p + vec2(1, 0)).a, load(rect, p - vec2(0, 1)).a, load(rect, p + vec2(0, 1)).a);
    if min(min(around.x, around.y), min(around.z, around.w)) > 0.5 * c.a {
        return Part(vec4(c.rgb * c.a, c.a), 1.0);
    }
    let a = max(c.a, max(max(around.x, around.y), max(around.z, around.w)));
    return Part(vec4(c.rgb * a, a), c.a / a);
}

// What the layer drew at `center`, in the slot's pixels, moved by `by` and
// kept to its outline, moved less where it's clear, so it's not moved past
// the outline. Figma does it to samples, which are in the shape or out of
// it, so this takes each by how much of its pixel is in
fn moved(b: Blur, here: Part, center: vec2<f32>, by: vec2<f32>) -> vec4<f32> {
    let blurred = b.clipped == 2u;
    let there = part(b.slot, vec2<i32>(floor(center + by)), blurred);
    if there.covers <= 0.0 {
        return here.color;
    }
    let c = part(b.slot, vec2<i32>(floor(center + by * pow(here.color.a * there.color.a, 0.2))), blurred);
    return mix(here.color, c.color, there.covers * c.covers);
}

// Noise over what the layer drew in its slot, only where it drew, as
// draw.rs's NOISE_OVER, or what it drew moved by grain's two fields,
// premultiplied into the filtered texture
@compute @workgroup_size(16, 16)
fn effect(@builtin(workgroup_id) wid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    let a = at(wid, groups, lid);
    let b = a.blur;
    zero = b.zero;
    first_octave = b.octave_set * 12u;
    let turn = mat2x2(b.to_effect.xy * b.frequency, b.to_effect.zw * b.frequency);
    let shift = (b.to_effect_at - b.center) * b.frequency;
    let what = select(select(LUMA, FIELDS, b.noise == 0u), PAIR, b.kind == 2u);
    if a.ok {
        let middle = turn * (vec2<f32>(a.p - vec2<i32>(lid.xy)) + 8.0) + shift;
        let reach = (abs(turn[0]) + abs(turn[1])) * 8.0;
        gather(what, middle - reach, middle + reach, index);
    }
    workgroupBarrier();
    if !a.ok || any(a.p >= b.slot.zw) {
        return;
    }
    let here = drawn(b.slot, a.p);
    var c = vec4(0.0);
    if here.a > 0.0 || (b.kind == 2u && b.clipped == 0u) {
        let center = vec2<f32>(a.p) + 0.5;
        let q = turn * center + shift;
        let own = part(b.slot, a.p, b.clipped == 2u);
        let push = mat2x2(b.push.xy, b.push.zw);
        for (var i = 0u; i < SAMPLES; i += 1u) {
            let by = sample_at(i);
            let at = q + turn * by;
            if b.kind == 1u {
                c += noise(b, at);
            } else if b.clipped == 0u {
                c += drawn(b.slot, vec2<i32>(floor(center + by + push * fbm(PAIR, at).xy)));
            } else {
                c += moved(b, own, center + by, push * fbm(PAIR, at).xy) * own.covers;
            }
        }
        c /= f32(SAMPLES);
        if b.kind == 1u {
            c = c * here.a + here * (1.0 - c.a * here.a);
        }
    }
    textureStore(slot_out, b.work.xy + a.p, clamp(c, vec4(0.0), vec4(1.0)));
}

// How much of a blur reaching `reach` at `x` falls between `low` and `high`
fn inside(x: f32, low: f32, high: f32, reach: f32) -> f32 {
    if reach <= 1.0 {
        return select(0.0, 1.0, x >= low && x <= high);
    }
    let a = clamp((vec2(low, high) - x) / reach, vec2(-1.0), vec2(1.0));
    let below = 0.5 + a - 0.5 * a * abs(a);
    return below.y - below.x;
}

// What's blurred at `level` in `rect` of the work texture, at `p` in the
// slot's pixels, bilinear
fn blurred(rect: vec4<i32>, level: u32, p: vec2<f32>) -> vec4<f32> {
    let u = p / f32(1u << level) - 0.5;
    let i = vec2<i32>(floor(u));
    let f = u - floor(u);
    let top = mix(load(rect, i), load(rect, i + vec2(1, 0)), f.x);
    let bottom = mix(load(rect, i + vec2(0, 1)), load(rect, i + vec2(1, 1)), f.x);
    return mix(top, bottom, f.y);
}

// As `blurred`, taken by the GPU where all four pixels it's between are in
// `rect`, for glass, which takes so many
fn seen(rect: vec4<i32>, level: u32, p: vec2<f32>) -> vec4<f32> {
    let u = p / f32(1u << level) - 0.5;
    let i = vec2<i32>(floor(u));
    if any(i < vec2(0)) || any(i + 1 >= rect.zw) {
        return blurred(rect, level, p);
    }
    return textureSampleLevel(src, between, placed(vec2<f32>(rect.xy) + u + 0.5) / vec2<f32>(textureDimensions(src)), 0.0);
}

// The glass is over what isn't blurred, taken from its slot as it was drawn,
// and `work` is where it goes, on its way to its own. Made into a shader of
// its own, as told apart while it runs it crashes Windows' software renderer
override clear: bool = false;

// What's under glass at `p` in the slot's pixels, blurred, or as it was
// drawn, premultiplied, where it isn't
fn beneath(b: Blur, p: vec2<f32>) -> vec4<f32> {
    if !clear {
        return seen(b.work, b.level, p);
    }
    let u = p - 0.5;
    let i = vec2<i32>(floor(u));
    // Returned from in here rather than after it, it crashes Windows' software
    // renderer too
    var c = vec4(0.0, 0.0, 0.0, 0.5);
    if all(i >= vec2(0)) && all(i + 1 < b.slot.zw) {
        c = textureSampleLevel(drawn_in, between, placed(vec2<f32>(b.slot.xy) + p) / vec2<f32>(textureDimensions(drawn_in)), 0.0);
    }
    // All there, it's the same premultiplied
    if c.a >= 1.0 || c.a <= 0.0 {
        return c * c.a;
    }
    let f = u - floor(u);
    let top = mix(solid(b, i), solid(b, i + vec2(1, 0)), f.x);
    let bottom = mix(solid(b, i + vec2(0, 1)), solid(b, i + vec2(1, 1)), f.x);
    return mix(top, bottom, f.y);
}

fn solid(b: Blur, p: vec2<i32>) -> vec4<f32> {
    if any(p < vec2(0)) || any(p >= b.slot.zw) {
        return vec4(0.0);
    }
    let c = textureLoad(drawn_in, b.slot.xy + p, 0);
    return vec4(c.rgb * c.a, c.a);
}

// Scaled back up to the slot, bilinear, divided by the blur of the area
// it's clamped to if it is, premultiplied
@compute @workgroup_size(16, 16)
fn up(@builtin(workgroup_id) wid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let a = at(wid, groups, lid);
    if !a.ok || any(a.p >= a.blur.slot.zw) {
        return;
    }
    // Past the box, it's as at the nearest of it
    let here = vec2<f32>(a.p) + 0.5;
    let x = select(here, clamp(here, a.blur.clamp.xy, a.blur.clamp.zw), a.blur.clamped != 0u);
    var c: vec4<f32>;
    if a.blur.level == 0u && all(x == here) {
        c = load(a.blur.work, a.p);
    } else {
        c = blurred(a.blur.work, a.blur.level, x);
    }
    if a.blur.clamped == 1u {
        let w = inside(x.x, a.blur.clamp.x, a.blur.clamp.z, a.blur.full_reach.x) * inside(x.y, a.blur.clamp.y, a.blur.clamp.w, a.blur.full_reach.y);
        c = select(vec4(0.0), c / w, w > 0.0);
    }
    c += a.blur.color * (1.0 - c.a);
    textureStore(slot_out, a.blur.slot.xy + a.p, clamp(c, vec4(0.0), vec4(1.0)));
}

// How far `p` is from a box `half_size` each way, less than nothing inside
fn to_box(p: vec2<f32>, half_size: vec2<f32>) -> f32 {
    let d = abs(p) - half_size;
    return length(max(d, vec2(0.0))) + min(max(d.x, d.y), 0.0);
}

fn to_rounded(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let r = min(radius, min(half_size.x, half_size.y));
    return to_box(p, half_size - r) - r;
}

// The same with the corner smoothed as Figma's are: an arc, and on either
// side of it a curve to where the edge's straight
fn to_smoothed(p: vec2<f32>, half_size: vec2<f32>, radius: f32, smoothing: f32) -> f32 {
    let least = min(half_size.x, half_size.y);
    if radius <= 0.0 {
        return to_box(p, half_size);
    }
    // Where there's no room for all of it, it's smoothed less
    let s = max(smoothing - max(radius * (1.0 + smoothing) - least, 0.0) / radius, 0.0);
    let r = min(radius, least);
    if s <= 0.00001 {
        return to_rounded(p, half_size, r);
    }
    // In from the corner along each edge, the same either side of the
    // diagonal
    let inward = half_size - abs(p);
    let c = vec2(max(inward.x, inward.y), min(inward.x, inward.y));
    let reach = (1.0 + s) * r;
    if c.x >= reach {
        return -c.y;
    }
    let quarter = 1.5707963;
    let turn = 0.5 * quarter * s;
    let out = c - r;
    // Of the arc, between the curves
    if dot(-out, vec2(0.70710678)) >= length(out) * cos(0.5 * quarter * (1.0 - s)) {
        return length(out) - r;
    }
    let x = r * tan(0.5 * turn) * cos(turn);
    let y = x * tan(turn);
    let third = (reach - sin(0.5 * quarter * (1.0 - s)) * r * 1.41421356 - x - y) / 3.0;
    let p0 = vec2(reach, 0.0);
    let p1 = vec2(reach - 2.0 * third, 0.0);
    let p2 = vec2(reach - 3.0 * third, 0.0);
    let p3 = vec2(reach - 3.0 * third - x, y);
    let k3 = p3 - 3.0 * p2 + 3.0 * p1 - p0;
    let k2 = 3.0 * (p2 - 2.0 * p1 + p0);
    let k1 = 3.0 * (p1 - p0);
    var nearest = 1e9;
    for (var start = 0.0; start <= 1.0; start += 0.5) {
        var t = start;
        for (var i = 0; i < 3; i += 1) {
            let to = ((k3 * t + k2) * t + k1) * t + p0 - c;
            let along = (3.0 * k3 * t + 2.0 * k2) * t + k1;
            t = clamp(t - dot(to, along) / max(dot(along, along), 1e-9), 0.0, 1.0);
        }
        nearest = min(nearest, length(((k3 * t + k2) * t + k1) * t + p0 - c));
    }
    return -nearest;
}

// Corners that aren't the same, each of a box twice as big, whose other
// corners are out of the way: as Figma has them, around from the bottom right
fn to_uneven(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>, smoothings: vec4<f32>) -> f32 {
    var d = to_box(p, half_size);
    let all = 2.0 * half_size;
    d = max(d, to_smoothed(half_size + p, all, radii.x, smoothings.x));
    d = max(d, to_smoothed(vec2(half_size.x - p.x, half_size.y + p.y), all, radii.y, smoothings.y));
    d = max(d, to_smoothed(half_size - p, all, radii.z, smoothings.z));
    return max(d, to_smoothed(vec2(half_size.x + p.x, half_size.y - p.y), all, radii.w, smoothings.w));
}

fn unit(v: vec2<f32>) -> vec2<f32> {
    let square = dot(v, v);
    return select(vec2(0.0), v / sqrt(max(square, 1e-20)), square > 1e-10);
}

// Which way is out at `p`, were the corners rounded by `radii`
fn outward(g: Glass, p: vec2<f32>, radii: vec4<f32>) -> vec2<f32> {
    if g.kind == 0u {
        let r = min(min(g.half_size.x, g.half_size.y), radii.x);
        let d = abs(p) - (g.half_size - r);
        if max(d.x, d.y) <= select(0.0, -g.bevel, g.bevel >= radii.x) {
            return vec2(0.0);
        }
        return unit(d - min(min(d.x, d.y), 0.0)) * sign(p);
    }
    let none = vec4(0.0);
    let at = to_uneven(p, g.half_size, radii, none);
    return (vec2(to_uneven(p + vec2(0.1, 0.0), g.half_size, radii, none), to_uneven(p + vec2(0.0, 0.1), g.half_size, radii, none)) - at) / 0.1;
}

// From 0 at `low` to 1 at `high`
fn along(low: f32, high: f32, x: f32) -> f32 {
    return clamp((x - low) / max(high - low, 0.00001), 0.0, 1.0);
}

// How high a shape of glass is at `p`, in the pixels of `out`
fn height(g: Glass, p: vec2<f32>) -> f32 {
    return whole(blurred(g.height, g.height_level, high(g, p)));
}

// Whether what `bend` was last asked for is past a box of glass's edge
var<private> past: bool;

// Which of a tile's pixels are along glass's edge, how it's bent and lit at
// their corners and whether those are past its edge, then which of them are
// taken in 16 places, and what each part of those took, see `glass`
var<workgroup> edges: array<u32, 256>;
var<workgroup> bends: array<vec4<f32>, 289>;
var<workgroup> fine: array<u32, 256>;
var<workgroup> fine_count: atomic<u32>;
var<workgroup> took: array<vec4<f32>, 256>;

// How far glass bends what's under it at `here`, in the slot's pixels, how
// much of its edge is there to be lit, which way that faces, and its sheen
struct Bent {
    by: vec2<f32>,
    lit: f32,
    out: vec2<f32>,
    sheen: f32,
}

// Whether glass bends what's under it so far that Figma draws that at twice the
// view's pixels, as `GlassLook::deep`
fn deep(g: Glass) -> bool {
    return g.intensity * g.distance >= 10.0;
}

// Whether what's under it is in pixels as big as Figma has them, which it's
// taken from between at each quarter of a pixel of the view
fn as_figma(g: Glass) -> bool {
    return (g.ways & 4u) != 0u;
}

// How much of a shape of glass is there at `here`, blurred as its bevel.
// Where glass bends far, Figma's light is as if it had this at twice the view's
// pixels, as it has what's under it, where that of a bevel only a pixel or two
// wide goes from all to none sooner. Drawn that fine it'd take the GPU a tenth
// more, so it's made steeper instead, by what comes nearest Figma's pictures
fn there(g: Glass, here: vec2<f32>) -> f32 {
    let a = blurred(g.edge, g.edge_level, beveled(g, here)).a;
    if !deep(g) {
        return a;
    }
    let wide = max(g.bevel * length(g.to_slot.xy), 0.6);
    return clamp(0.5 + (a - 0.5) * (1.0 + 0.12 * clamp((2.0 - wide) / 1.4, 0.0, 1.0)), 0.0, 1.0);
}

fn bend(g: Glass, here: vec2<f32>) -> Bent {
    let p = mat2x2(g.to_layer.xy, g.to_layer.zw) * here + g.to_layer_at;
    // How far it's bent, and how much of its edge is here to be lit
    var push = vec2(0.0);
    var lit = 0.0;
    var out = vec2(0.0);
    var sheen = 0.0;
    let most = 0.999 * g.distance;
    if g.kind < 2u {
        let d = to_edge(g, p);
        past = d > 0.0;
        if d > -g.distance - g.bevel {
            let deep = pow(along(-g.distance - g.bevel, -g.bevel, d), 3.5) * g.distance * g.intensity;
            let rim = along(-g.bevel - 0.0001, -0.3 * g.bevel, d);
            let wide = outward(g, p, max(g.radii, vec4(max(g.bevel, g.distance))));
            let way = mix(wide, unit(p), g.splay);
            push = -way * mix(clamp(deep, -most, most), 0.2 * g.intensity * most, rim);
            lit = smoothstep(-g.bevel - 0.001, -0.2 * g.bevel, d);
            if lit > 0.0 {
                out = outward(g, p, g.radii);
            }
            sheen = 0.05 * pow(along(-g.distance, -g.bevel + 0.0001, d), 2.0) * dot(way, g.light);
        }
    }
    let to_slot = mat2x2(g.to_slot.xy, g.to_slot.zw);
    if g.kind == 2u {
        // Bent up the slope of its shape blurred, as if that's how high it is
        let step = clamp(g.distance, 1.0, 6.0);
        let across = to_slot * vec2(step, 0.0);
        let down = to_slot * vec2(0.0, step);
        let slope = vec2(height(g, here + across) - height(g, here - across), height(g, here + down) - height(g, here - down)) / (2.0 * step);
        let way = mix(unit(slope), -unit(p), g.splay);
        let lean = way * length(slope) * (g.distance - 1.0) * 0.5;
        let curved = sign(lean) * pow(abs(lean), vec2(1.4)) * g.intensity;
        lit = smoothstep(0.0, 0.5, 2.0 - 2.0 * there(g, here));
        push = mix(clamp(curved * g.distance, vec2(-most), vec2(most)), curved * 0.2 * most, lit);
        out = unit(way);
    }
    let by = to_slot * push;
    return Bent(by, lit, out, sheen);
}

// As `beneath`, the mean of the places `apart` either side of `p`. Where they
// are all between the same pixels, that's what's in their middle
fn around(b: Blur, p: vec2<f32>, apart: f32) -> vec4<f32> {
    let u = p / f32(1u << b.level) - 0.5;
    let far = apart / f32(1u << b.level);
    let by = select(vec2(0.0), vec2(apart), floor(u - far) != floor(u + far));
    if by.x == 0.0 && by.y == 0.0 {
        return beneath(b, p);
    }
    if by.x == 0.0 || by.y == 0.0 {
        return 0.5 * (beneath(b, p - by) + beneath(b, p + by));
    }
    return 0.25 * (beneath(b, p - by) + beneath(b, p + by) + beneath(b, p + vec2(by.x, -by.y)) + beneath(b, p + vec2(-by.x, by.y)));
}

// What's seen through glass at `here`, in the pixels of `out`, over what's
// under it blurred in the work texture: bent in from its edge, its colors
// apart, and lit along its edge, as Figma's is. Where nothing of that
// reaches, it's what's under it
fn through(b: Blur, g: Glass, here: vec2<f32>, bent: Bent, apart: f32) -> vec4<f32> {
    let by = bent.by;
    let lit = bent.lit;
    let out = bent.out;
    let sheen = bent.sheen;
    var c: vec4<f32>;
    // Its colors apart, each spread out in as many steps as show: Figma's
    // six, or one or two as far apart where that's no further than it's
    // blurred anyway
    let spread = length(by) * g.dispersion;
    if g.dispersion < 0.001 || spread < 0.1 {
        c = around(b, under(g, here + by), apart);
    } else {
        var steps = 6;
        if 0.4 * spread <= 1.0 + 0.6 * b.full_reach.x / g.under.x {
            steps = select(2, 1, spread < 1.0);
        }
        var weights = 0.0;
        for (var i = 0; i < steps; i += 1) {
            var t = (f32(i) + 1.0) / 7.0 - 0.5;
            if steps < 6 {
                t = select(0.396 * f32(i) - 0.198, 0.0, steps == 1);
            }
            let w = 1.0 - abs(2.0 * t);
            let red = around(b, under(g, here + by * (1.0 + (t + 0.5) * g.dispersion)), apart);
            let green = around(b, under(g, here + by * (1.0 + t * g.dispersion)), apart);
            let blue = around(b, under(g, here + by * (1.0 + (t - 0.5) * g.dispersion)), apart);
            // As much there as the most of them, so where the page shows
            // through one and not another it's darker, as it is in Figma
            c += vec4(red.r, green.g, blue.b, max(max(red.a, green.a), blue.a)) * w;
            weights += w;
        }
        c /= weights;
    }
    let facing = dot(out, g.light);
    let shine = lit * (smoothstep(0.35, 1.0, -facing) + 0.6 * smoothstep(0.35, 1.0, facing)) + sheen;
    var over = c.rgb + g.strength * shine;
    // In a layer Figma puts the page under it later, so its dark side takes
    // no more than what's under it there has
    if (g.ways & 8u) != 0u {
        over = max(over, vec3(0.0));
    }
    c = clamp(vec4(over, c.a) + g.page * (1.0 - c.a), vec4(0.0), vec4(1.0));
    // Light's added to whatever it's drawn over, as Figma adds it, even
    // where nothing's under it. Where what it's drawn into keeps no more of
    // a pixel's colors than of the pixel, the light has to be there itself
    if (g.ways & 1u) != 0u {
        return vec4(c.rgb, max(c.a, max(c.r, max(c.g, c.b))));
    }
    return c;
}

// How far `p` is from the edge of a rectangle of glass, less than nothing
// inside
fn to_edge(g: Glass, p: vec2<f32>) -> f32 {
    if g.kind == 0u {
        return to_smoothed(p, g.half_size, g.radii.x, g.smoothings.x);
    }
    return to_uneven(p, g.half_size, g.radii, g.smoothings);
}

// Glass, as it is in 16 places of each pixel along its edge, as Figma's is in
// all, where it bends so much more across a pixel than further in. Only those
// inside its edge count, as how much of the pixel they are is up to its shape.
// Where it's bent and lit about the same at the pixel's corners, all inside
// it, the pixel's middle is as all of it. The tile's pixels taken in 16
// places are shared out between all of it, so it's no slower than as many
// of its own are. Past its edge, where none of it shows, nothing's worked out,
// but for what's under a mask that shows it
@compute @workgroup_size(16, 16)
fn glass(@builtin(workgroup_id) wid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    let a = at(wid, groups, lid);
    let g = glasses[a.blur.glass];
    let here = vec2<f32>(a.p) + 0.5;
    let ours = a.ok && all(a.p < g.out.zw);
    var inside = ours;
    var edge = false;
    if inside {
        if g.kind < 2u {
            // A pixel's corners are no further than this from its middle
            let corner = 0.71 * length(g.to_layer.xy);
            let d = to_edge(g, mat2x2(g.to_layer.xy, g.to_layer.zw) * here + g.to_layer_at);
            edge = d > -g.bevel - corner;
            // Two pixels, as what's turned is taken from between them
            inside = d <= 3.0 * corner;
        } else {
            let some = blurred(g.edge, g.edge_level, beveled(g, here)).a;
            edge = some < 0.99;
            inside = some > 0.0;
        }
    }
    inside = inside || ours && (g.ways & 2u) != 0u;
    edge = edge && inside;
    edges[index] = u32(edge);
    if index == 0u {
        atomicStore(&fine_count, 0u);
    }
    workgroupBarrier();
    // Each corner once, for the four pixels it's a corner of
    let origin = a.p - vec2<i32>(lid.xy);
    for (var k = index; k < 289u; k += 256u) {
        let at = vec2(k % 17u, k / 17u);
        let low = max(at, vec2(1u)) - 1u;
        let high = min(at, vec2(15u));
        if a.ok && (edges[low.x + low.y * 16u] | edges[high.x + low.y * 16u] | edges[low.x + high.y * 16u] | edges[high.x + high.y * 16u]) != 0u {
            let corner = bend(g, vec2<f32>(origin + vec2<i32>(at)));
            bends[k] = vec4(corner.by, corner.lit, select(0.0, 1.0, past));
        }
    }
    workgroupBarrier();
    var c = vec4(0.0);
    // Where it's in `fine`, if it's taken in 16 places
    var at_fine = 256u;
    if inside {
        let middle = bend(g, here);
        if edge {
            var most = 0.0;
            var outside = false;
            for (var i = 0u; i < 4u; i += 1u) {
                let corner = bends[lid.x + (i & 1u) + (lid.y + (i >> 1u)) * 17u];
                outside = outside || corner.w > 0.0;
                most = max(most, max(length(corner.xy - middle.by), 4.0 * abs(corner.z - middle.lit)));
            }
            edge = outside || most > 0.5;
        }
        if edge {
            at_fine = atomicAdd(&fine_count, 1u);
            fine[at_fine] = index;
        } else {
            c = through(a.blur, g, here, middle, select(0.0, 0.25 * g.under.x, as_figma(g)));
        }
    }
    workgroupBarrier();
    // Each of those by as many as there's room for, each of them taking as
    // many of its 16 places
    let count = atomicLoad(&fine_count);
    var lanes = SAMPLES;
    while lanes > 1u && lanes * count > 256u {
        lanes /= 2u;
    }
    let each = SAMPLES / lanes;
    var all = vec4(0.0);
    var within = vec4(0.0);
    var counted = 0u;
    if index / lanes < count {
        let pixel = fine[index / lanes];
        let there = vec2<f32>(origin + vec2(i32(pixel % 16u), i32(pixel / 16u))) + 0.5;
        let first = (index % lanes) * each;
        for (var i = first; i < first + each; i += 1u) {
            let p = there + sample_at(i);
            let one = through(a.blur, g, select(p, there + quarter(i), as_figma(g)), bend(g, p), 0.0);
            all += one;
            if !past {
                within += one;
                counted += 1u;
            }
        }
    }
    bends[index] = within;
    took[index] = all;
    edges[index] = counted;
    workgroupBarrier();
    if !ours {
        return;
    }
    if at_fine < 256u {
        all = vec4(0.0);
        within = vec4(0.0);
        counted = 0u;
        for (var k = at_fine * lanes; k < (at_fine + 1u) * lanes; k += 1u) {
            all += took[k];
            within += bends[k];
            counted += edges[k];
        }
        c = select(all / f32(SAMPLES), within / f32(max(counted, 1u)), counted > 0u);
    }
    textureStore(slot_out, select(g.out.xy, a.blur.work.xy, clear) + a.p, c);
}
"#;

/// One blur of a slot
#[derive(Clone)]
pub struct Job {
    /// The slot, in the texture Vello drew into
    pub slot: [i32; 4],
    /// How far it's blurred, in pixels, each way
    pub reach: (f32, f32),
    /// The area it's clamped to, from the slot's corner, see `up`
    pub clamp: Option<[f32; 4]>,
    pub effect: Effect,
}

/// What's done to a slot besides blurring it
#[derive(Clone)]
pub enum Effect {
    /// Over the page's color, where it's behind something and shows that
    Blur { page: [f32; 4] },
    /// Figma's noise over it (see draw.rs's `NOISE`): `to_effect` takes
    /// a pixel of the slot, from its corner, to the effect's own space.
    /// `octaves` are those of its seed
    Noise { to_effect: [f32; 6], frequency: [f32; 2], center: [f32; 2], kind: u32, density: f32, color: [f32; 4], secondary: [f32; 4], octaves: [f32; 36] },
    /// It moved by grain's fields, by `push` for each 1 they are, kept to
    /// its outline if it's `clipped`, which is soft where it's `blurred`
    Grain { to_effect: [f32; 6], frequency: [f32; 2], center: [f32; 2], push: [f32; 4], clipped: bool, blurred: bool, octaves: [f32; 36] },
    /// Blurred, then seen through glass
    Glass(Glass),
}

/// Figma's glass, in its layer's units
#[derive(Clone)]
pub struct Glass {
    /// From a pixel of `out` to the layer's space, from its middle, and
    /// back, but for where it starts
    pub to_layer: [f32; 6],
    pub to_slot: [f32; 4],
    /// What's under what's under it: the page's color, or nothing
    pub page: [f32; 4],
    /// The slots its shape's in, where it's no rectangle, for how high it
    /// is and for its bevel: each slot, from a pixel of `out` to one of it
    /// as `under` is, and how far it's blurred, in its pixels. How high it is
    /// is blurred much more, so it's in pixels as much bigger
    pub shape: Option<[([i32; 4], [f32; 3], f32); 2]>,
    pub look: GlassLook,
    /// Whether it's drawn into what another effect's made from
    pub nested: bool,
    /// Whether it may show past its edge
    pub past: bool,
    /// Whether it's in a layer of Figma's, not straight on the page
    pub layer: bool,
    /// The slot glass is worked out in, at the view's pixels, where it shows
    pub out: [i32; 4],
    /// From a pixel of `out` to one of the slot of what's under it, from
    /// their corners: how many of those to one of `out`, and where `out`'s
    /// corner is
    pub under: [f32; 3],
    /// Whether those are as big as Figma has them, see `GlassLook::pixel`
    pub exact: bool,
}

/// How far glass's shape is blurred for its bevel at least, in the view's
/// pixels. Figma takes its shape's maps from between their pixels, as they're
/// seldom lined up with the view's, which spreads its lit edge over about a
/// pixel however far out it's zoomed. Blurred less, as a bevel of a unit is
/// zoomed out, the lit edge is thinner than a pixel and shows dotted, only
/// where the pixels along it are part covered, where Figma's is whole
const LEAST_BEVEL: f32 = 0.6;

/// How many of the view's pixels wide the tiles Figma draws its canvas in are,
/// from the page's origin
pub const FIGMA_TILE: f64 = 256.0;

/// How many of the view's pixels a unit is at most where what's under deep glass
/// is drawn as fine as Figma's
const FINE_TO: f64 = 0.4;

/// What glass looks like, wherever it's drawn
#[derive(Clone)]
pub struct GlassLook {
    pub half_size: [f32; 2],
    /// Its corners, from the top left around
    pub radii: [f32; 4],
    pub smoothings: [f32; 4],
    /// Where the light's from, in the layer's space
    pub light: [f32; 2],
    pub strength: f32,
    pub splay: f32,
    /// How far in from its edge it bends what's under it
    pub distance: f32,
    pub intensity: f32,
    pub bevel: f32,
    pub dispersion: f32,
}

impl GlassLook {
    /// That of glass `node`, but for where its light's from
    pub fn of(node: &super::rt::Node) -> Self {
        let ext = node.ext();
        let number = |value: Option<f32>| value.filter(|value| value.is_finite()).unwrap_or(0.0);
        let corners = ext.glass_rect_corner_info.as_ref();
        let each = |values: Option<&Vec<f32>>| std::array::from_fn(|i| values.and_then(|values| values.get(i).or(values.first())).copied().filter(|v| v.is_finite()).unwrap_or(0.0));
        GlassLook {
            half_size: ext.rect_center_point.unwrap_or([0.0, 0.0]),
            radii: each(corners.map(|corners| &corners.corner_radii)),
            smoothings: each(corners.map(|corners| &corners.corner_smoothings)),
            light: [0.0, 0.0],
            strength: number(ext.light_intensity),
            splay: number(ext.splay),
            distance: number(ext.refraction_distance).max(0.0),
            intensity: number(ext.refraction_intensity),
            bevel: number(ext.bevel_size),
            dispersion: number(ext.chromatic_aberration).max(0.0),
        }
    }

    /// Whether it bends what's under it so far that Figma draws that finer.
    /// Told from its canvas with only that changed: at 9 it doesn't yet, at 10
    /// it does, whatever the zoom
    pub fn deep(&self) -> bool {
        self.intensity * self.distance >= 10.0
    }

    /// How many of the view's pixels one of what's under it is in Figma, where
    /// it's `stretch` pixels to a unit and blurred `reach` of them: a little
    /// over one. It draws each tile of its canvas smaller, for what this is
    /// blurred and bent from past the tile's edge to be in it too, and rounds
    /// that to half a pixel. Deep glass's tiles are twice as big, which ours
    /// is only as far out as `fine`
    pub fn pixel(&self, stretch: f64, reach: f64) -> f64 {
        let past = reach + (self.intensity * self.distance) as f64 * stretch;
        let tile = if self.deep() { 2.0 * FIGMA_TILE } else { FIGMA_TILE };
        let across = tile * FIGMA_TILE / (FIGMA_TILE + 2.0 * past);
        FIGMA_TILE / ((2.0 * across).round() / 2.0).max(1.0)
    }

    /// Whether it's deep, and so far out that what's under it is drawn as fine
    /// as Figma's: further in little of that shows, and it'd take the GPU up to
    /// a quarter longer
    pub fn fine(&self, stretch: f64) -> bool {
        self.deep() && stretch <= FINE_TO
    }

    /// Whether its corners are all the same
    pub fn even(&self) -> bool {
        self.radii.iter().all(|r| *r == self.radii[0]) && self.smoothings.iter().all(|s| *s == self.smoothings[0])
    }

    /// How far either side of a place the slope of a shape is told from, in
    /// the layer's units
    pub fn slope_step(&self) -> f32 {
        self.distance.clamp(1.0, 6.0)
    }

    /// How far its shape's blurred for how high it is and for its bevel, in
    /// a slot's pixels, `stretch` of them to its units and `pixel` of them to
    /// one of the view's. The height's blurred less than that, as drawing it
    /// in pixels and taking what's between them blurs it by about that
    /// already, but the bevel isn't, as its light's then thin and broken
    /// where Figma's is whole, and never less than `LEAST_BEVEL`
    pub fn shape_reaches(&self, stretch: f32, pixel: f32) -> [f32; 2] {
        let height = self.distance * 0.5 * stretch;
        [(height * height - 0.85).max(0.0).sqrt(), (self.bevel * stretch).max(LEAST_BEVEL * pixel)]
    }
}

impl Job {
    /// The slot that stands in for it: glass's own, or the one it's blurred in
    pub fn shown(&self) -> [i32; 4] {
        match &self.effect {
            Effect::Glass(glass) => glass.out,
            _ => self.slot,
        }
    }
}

impl Effect {
    /// Whether its slot's blurred, as under glass too
    fn blurs(&self) -> bool {
        matches!(self, Self::Blur { .. } | Self::Glass(_))
    }

    /// What it does, in numbers, to tell whether it's the same as before
    pub fn numbers(&self) -> impl Iterator<Item = f32> {
        let (kind, numbers): (u8, Vec<&[f32]>) = match self {
            Self::Blur { page } => (0, vec![page]),
            Self::Noise { to_effect, frequency, center, kind, density, color, secondary, octaves } => (1 + *kind as u8, vec![to_effect, frequency, center, std::slice::from_ref(density), color, secondary, octaves]),
            Self::Grain { to_effect, frequency, center, push, clipped, blurred, octaves } => (8 + *clipped as u8 + 2 * *blurred as u8, vec![to_effect, frequency, center, push, octaves]),
            Self::Glass(Glass { to_layer, to_slot, page, look, nested, past, layer, exact, .. }) => {
                let look = [&look.half_size[..], &look.radii, &look.smoothings, &look.light].into_iter().chain([&look.strength, &look.splay, &look.distance, &look.intensity, &look.bevel, &look.dispersion].map(std::slice::from_ref));
                (16 + *nested as u8 + 2 * *past as u8 + 4 * *exact as u8 + 8 * *layer as u8, [&to_layer[..], to_slot, page].into_iter().chain(look).collect())
            }
        };
        std::iter::once(kind as f32).chain(numbers.concat())
    }
}

/// Tiles of a batch of blurs: at their level, in the slots that take them
/// as they are, and in those of glass
#[derive(Default)]
struct Batch {
    small: Vec<[u32; 4]>,
    big: Vec<[u32; 4]>,
    glass: Vec<[u32; 4]>,
    /// Glass over what isn't blurred
    direct: Vec<[u32; 4]>,
}

/// Textures from this size up ask to stay in the card's own memory, and go
/// before a bigger one's made
const BIG: u64 = 32 << 20;

fn bytes(width: u32, height: u32, format: wgpu::TextureFormat) -> u64 {
    width as u64 * height as u64 * format.block_copy_size(None).unwrap_or(4) as u64
}

/// A texture for shaders to write, which asks Windows to keep it in the card's
/// own memory if it's big. Windows puts some in the computer's now and then, more
/// as the card's fills up, where shaders take seconds over what takes 20 ms
pub fn on_card(device: &wgpu::Device, label: &str, width: u32, height: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    let desc = wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    };
    let dxgi = match format {
        wgpu::TextureFormat::Rgba8Unorm => DXGI_FORMAT_R8G8B8A8_UNORM,
        wgpu::TextureFormat::Rgba16Float => DXGI_FORMAT_R16G16B16A16_FLOAT,
        _ => return device.create_texture(&desc),
    };
    let big = bytes(width, height, format) >= BIG;
    match big.then(|| kept_on_card(device, width, height, dxgi)).flatten() {
        Some(raw) => {
            let hal = unsafe { <Dx12 as wgpu::hal::Api>::Device::texture_from_raw(raw, format, desc.dimension, desc.size, 1, 1) };
            unsafe { device.create_texture_from_hal::<Dx12>(hal, &desc, wgpu::TextureUses::UNINITIALIZED) }
        }
        None => device.create_texture(&desc),
    }
}

fn kept_on_card(device: &wgpu::Device, width: u32, height: u32, format: DXGI_FORMAT) -> Option<ID3D12Resource> {
    let raw: ID3D12Device1 = unsafe { device.as_hal::<Dx12>() }?.raw_device().cast().ok()?;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: width as u64,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    unsafe { raw.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.ok()?;
    let made = made?;
    let page: ID3D12Pageable = made.cast().ok()?;
    let _ = unsafe { raw.SetResidencyPriority(1, &Some(page), &D3D12_RESIDENCY_PRIORITY_HIGH) };
    Some(made)
}

/// Lets go of `textures` before ones of `size` take their place, waiting for
/// the GPU to be done with them if they're big and those are bigger, so both
/// are never held at once
pub fn drop_from_card<const N: usize>(device: &wgpu::Device, textures: Option<[wgpu::Texture; N]>, size: (u32, u32)) {
    let Some(textures) = textures else { return };
    let big = textures.iter().map(|texture| bytes(texture.width(), texture.height(), texture.format())).sum::<u64>() >= BIG;
    let bigger = textures.iter().any(|texture| size.0 as u64 * size.1 as u64 > texture.width() as u64 * texture.height() as u64);
    drop(textures);
    if big && bigger {
        let _ = device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
    }
}

pub struct Blurrer {
    down: wgpu::ComputePipeline,
    horizontal: wgpu::ComputePipeline,
    vertical: wgpu::ComputePipeline,
    filter: wgpu::ComputePipeline,
    up: wgpu::ComputePipeline,
    glass: wgpu::ComputePipeline,
    clear_glass: wgpu::ComputePipeline,
    between: wgpu::Sampler,
    /// Two textures blurs are worked on in, kept while big enough
    pub work: Option<(wgpu::Texture, wgpu::Texture, u32, u32)>,
    /// What noise, grain and glass over what isn't blurred make, on its way
    /// back to their slots, kept while big enough
    pub filtered: Option<(wgpu::Texture, u32, u32)>,
    /// How big each of `work` and `filtered` was needed lately
    needed: [Lately<2>; 2],
    /// Dev tools
    pub timer: Option<vello::Timer>,
}

/// Tests: what the textures' sides are a multiple of, made again wherever
/// they'd be another size, 0 for as they are otherwise
#[cfg(test)]
pub static SIDES_BY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Pixels of a texture that's kept however little of it's needed
const SMALL: u64 = 1 << 19;

/// How big to make a texture that has to hold `size`, where it's `has` now,
/// None where it's fine as it is: made again if it's too small, or more than
/// twice as big as holds all that was needed `lately`. One too small is made
/// for `size` alone, as one wide and one high enough for all takes far more.
/// Small ones are kept, as making one takes longer than its memory's worth
pub fn remade(has: Option<(u32, u32)>, size: (u32, u32), lately: &mut Lately<2>) -> Option<(u32, u32)> {
    #[cfg(test)]
    if let by @ 1.. = SIDES_BY.load(std::sync::atomic::Ordering::Relaxed) {
        let to = (size.0.max(1).next_multiple_of(by), size.1.max(1).next_multiple_of(by));
        return (has != Some(to)).then_some(to);
    }
    let step = |size: u32| size.max(1).div_ceil(256) * 256;
    let area = |(width, height): (u32, u32)| width as u64 * height as u64;
    let [width, height] = lately.most([size.0, size.1]);
    let all = (step(width), step(height));
    match has.filter(|has| has.0 >= size.0 && has.1 >= size.1) {
        Some(has) if area(has) <= (2 * area(all)).max(SMALL) => None,
        Some(_) => Some(all),
        None => Some((step(size.0), step(size.1))),
    }
}

/// A `Glass` of the shader's
const GLASS_BYTES: usize = 240;

/// A `Blur` of the shader's
const INFO_BYTES: usize = 192;

/// Blurred at a level where it reaches at most this far, as Skia does
const MOST_REACH: f32 = 10.0;

/// Blocks a level's pixels are each the average of at most, a slot's
/// level 12 at the most
const LEVELS: u32 = 12;

/// The level a blur reaching `reach` pixels is blurred at, where it reaches
/// at most `MOST_REACH`
pub fn level(reach: f32) -> u32 {
    (reach / MOST_REACH).log2().ceil().clamp(0.0, LEVELS as f32) as u32
}

/// Glass's shape and what's under it are blurred at a level where they reach
/// at most this far, as Figma's blur takes as many pixels each way. Glass
/// bends what's under it by its shape's slope and shows it bigger, so where
/// they're blurred at a coarser level, as other blurs are, its pixels show
/// as streaks that Figma's have none of
const GLASS_REACH: f32 = 64.0;

/// The level glass's shape or what's under it, blurred `reach` pixels, is
/// blurred at, where it reaches at most `GLASS_REACH`
pub fn glass_level(reach: f32) -> u32 {
    (reach / GLASS_REACH).log2().ceil().clamp(0.0, LEVELS as f32) as u32
}

/// How far to blur at a level, in its pixels, to come out as wide as one of
/// `reach` of those is without a level: averaging to the level and taking
/// what's blurred from between its pixels spread it too, which made wide
/// blurs up to 3% wider than Figma's
fn within_level(reach: f32) -> f32 {
    // How far a tent spreads, squared, and what those two add
    let spread = |reach: f32| {
        let steps = (1..).map(|i| i as f32).take_while(|i| *i < reach).map(|i| (i * i, 1.0 - i / reach));
        let (sum, weights) = steps.fold((0.0, 0.5), |(sum, weights), (far, weight)| (sum + far * weight, weights + weight));
        sum / weights
    };
    const LEVEL: f32 = 1.0 / 12.0 + 1.0 / 6.0;
    let wanted = reach * reach / 6.0 - LEVEL;
    let (mut low, mut high) = (0.0, reach);
    for _ in 0..12 {
        let middle = 0.5 * (low + high);
        // As narrow as `tent` takes on its own
        let spreads = if middle < 1.2 { middle * middle / 6.0 } else { spread(middle) };
        *(if spreads < wanted { &mut low } else { &mut high }) = middle;
    }
    0.5 * (low + high)
}

/// How far past `reach` a blur takes from, in pixels: a pixel and a half of
/// its level each way, as it's taken from between them
pub fn past_reach(reach: f32) -> f32 {
    1.5 * (1u32 << level(reach)) as f32
}

/// Rows of the work textures blurs take before the next are blurred in a
/// batch of their own, which bounds their memory however many a view has
const WORK_ROWS: u32 = 1024;

impl Blurrer {
    /// Bytes its own textures take
    pub fn holds(&self) -> u64 {
        let work = self.work.as_ref().map_or(0, |(texture, ..)| 2 * bytes(texture.width(), texture.height(), texture.format()));
        work + self.filtered.as_ref().map_or(0, |(texture, ..)| bytes(texture.width(), texture.height(), texture.format()))
    }

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("ligma blur"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let made_on = device.clone();
        let with = move |(entry, constants): (&str, &[(&str, f64)])| {
            made_on.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                // What's shared by a tile is always written before it's read
                compilation_options: wgpu::PipelineCompilationOptions { constants, zero_initialize_workgroup_memory: false },
                cache: None,
            })
        };
        // All at once, as glass takes seconds the first time, and with the
        // room DXC goes deep in
        const PROGRAMS: [(&str, &[(&str, f64)]); 7] = [("down", &[]), ("horizontal", &[]), ("vertical", &[]), ("effect", &[]), ("up", &[]), ("glass", &[]), ("glass", &[("clear", 1.0)])];
        let mut made = super::pool::spread(PROGRAMS.len(), PROGRAMS.to_vec(), with.clone()).into_iter().zip(PROGRAMS).map(|(made, program)| made.unwrap_or_else(|| with(program)));
        let [down, horizontal, vertical, filter, up, glass, clear_glass] = std::array::from_fn(|_| made.next().unwrap());
        Self { down, horizontal, vertical, filter, up, glass, clear_glass, between: device.create_sampler(&wgpu::SamplerDescriptor { label: Some("ligma blur between"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() }), work: None, filtered: None, needed: Default::default(), timer: vello::Timer::new(device, queue) }
    }

    /// Blurs `jobs` in place in `texture`, Vello's, as the next of
    /// `encoder`'s work
    pub fn blur(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, jobs: &[Job], width: u32) -> Result<(), String> {
        if jobs.is_empty() {
            return Ok(());
        }
        let mut infos: Vec<u8> = Vec::with_capacity(jobs.len() * INFO_BYTES);
        let mut glasses: Vec<u8> = Vec::new();
        // The octaves of each seed noise and grain have
        let mut sets: Vec<[f32; 36]> = Vec::new();
        // Blurs' tiles, in batches that each fit the work textures, which
        // are used again for the next
        let mut batches: Vec<Batch> = vec![Batch::default()];
        let mut filters: Vec<[u32; 4]> = Vec::new();
        let width = width.max(16);
        // Where each is worked on, shelved: blurs in the work textures, noise,
        // grain and glass over what isn't blurred in the filtered one
        let mut shelves = [(0u32, 0u32, 0u32); 2];
        // How much of the work textures and the filtered one they take
        let mut work_size = (0, 0);
        let mut filtered_width = 0;
        // Where each of those is in the filtered texture, and its slot
        let mut filtered: Vec<([u32; 4], [i32; 4])> = Vec::new();
        let tile = |list: &mut Vec<[u32; 4]>, index: usize, w: u32, h: u32| {
            for ty in 0..h.div_ceil(16) {
                for tx in 0..w.div_ceil(16) {
                    list.push([index as u32, tx, ty, 0]);
                }
            }
        };
        for job in jobs {
            let blurs = job.effect.blurs();
            let glass = matches!(job.effect, Effect::Glass(_));
            // Up close glass bends from many times the view, which through
            // the work textures took 16 more bytes a pixel and most of the
            // time, only to be copied
            let direct = glass && job.reach == (0.0, 0.0);
            let level = |reach: (f32, f32)| match (blurs, glass) {
                (false, _) => 0,
                (true, false) => level(reach.0.max(reach.1)),
                (true, true) => glass_level(reach.0.max(reach.1)),
            };
            // What's blurred for it: its slot, and for glass its shape as
            // far as it bends in from its edge, and as its bevel
            let own = if direct { job.shown() } else { job.slot };
            let mut parts = vec![(own, job.reach, level(job.reach))];
            if let Effect::Glass(Glass { shape: Some(shapes), .. }) = &job.effect {
                for (slot, _, reach) in shapes {
                    parts.push((*slot, (*reach, *reach), level((*reach, *reach))));
                }
            }
            let size = |slot: &[i32; 4], level: u32| ((slot[2] as u32).div_ceil(1 << level), (slot[3] as u32).div_ceil(1 << level));
            if parts.iter().any(|(slot, _, level)| size(slot, *level).0 > width) {
                return Err("blur wider than its texture".into());
            }
            let [shelf, aside] = &mut shelves;
            let place = |(x, y, row): &mut (u32, u32, u32), (slot, _, level): &([i32; 4], (f32, f32), u32)| {
                let (w, h) = size(slot, *level);
                if *x + w > width {
                    (*x, *y, *row) = (0, *y + *row, 0);
                }
                let at = [*x, *y, w, h];
                *x += w;
                *row = (*row).max(h);
                at
            };
            let first = usize::from(!blurs || direct);
            let mut works: Vec<[u32; 4]> = parts[..first].iter().map(|part| place(aside, part)).collect();
            let was = *shelf;
            works.extend(parts[first..].iter().map(|part| place(shelf, part)));
            if shelf.1 + shelf.2 > WORK_ROWS && was != (0, 0, 0) {
                batches.push(Batch::default());
                *shelf = (0, 0, 0);
                works.truncate(first);
                works.extend(parts[first..].iter().map(|part| place(shelf, part)));
            }
            let wide = |works: &[[u32; 4]]| works.iter().map(|work| work[0] + work[2]).max().unwrap_or(0);
            work_size = (work_size.0.max(wide(&works[first..])), work_size.1.max(shelf.1 + shelf.2));
            filtered_width = filtered_width.max(wide(&works[..first]));
            let index = infos.len() / INFO_BYTES;
            for (part, ((slot, reach, level), work)) in parts.iter().zip(&works).enumerate() {
                let scale = (1u32 << level) as f32;
                let own = index == infos.len() / INFO_BYTES;
                let slot = if own { &job.slot } else { slot };
                for v in slot.iter().copied().chain(work.iter().map(|&v| v as i32)) {
                    infos.extend(v.to_le_bytes());
                }
                let clamp = job.clamp.filter(|_| own);
                let at_level = |reach: f32| if *level > 0 && !glass { within_level(reach / scale) } else { reach / scale };
                for v in [at_level(reach.0), at_level(reach.1), reach.0, reach.1].into_iter().chain(clamp.unwrap_or([0.0; 4])) {
                    infos.extend(v.to_le_bytes());
                }
                let octaves = match &job.effect {
                    Effect::Noise { octaves, .. } | Effect::Grain { octaves, .. } => Some(octaves),
                    _ => None,
                };
                let set = octaves.map_or(0, |octaves| sets.iter().position(|set| set == octaves).unwrap_or_else(|| {
                    sets.push(*octaves);
                    sets.len() - 1
                }));
                infos.extend((set as u32).to_le_bytes());
                // Glass's first part past its own is how high its shape is
                infos.extend(((glass && part == 1) as u32).to_le_bytes());
                infos.extend(level.to_le_bytes());
                let clamped = clamp.map_or(0u32, |[x0, y0, x1, y1]| if x1 > x0 && y1 > y0 { 1 } else { 2 });
                infos.extend(clamped.to_le_bytes());
                let none = ([0.0; 6], [0.0; 2], [0.0; 2]);
                let (kind, noise, density, clipped, (to_effect, frequency, center), color, secondary, push) = match &job.effect {
                    Effect::Blur { page } => (0u32, 0u32, 0.0f32, 0u32, none, *page, [0.0; 4], [0.0; 4]),
                    Effect::Glass(glass) => (0, (own && glass.exact) as u32, 0.0, 0, none, [0.0; 4], [0.0; 4], [0.0; 4]),
                    Effect::Noise { to_effect, frequency, center, kind, density, color, secondary, .. } => (1, *kind, *density, 0, (*to_effect, *frequency, *center), *color, *secondary, [0.0; 4]),
                    Effect::Grain { to_effect, frequency, center, push, clipped, blurred, .. } => (2, 0, 0.0, if *clipped { 1 + *blurred as u32 } else { 0 }, (*to_effect, *frequency, *center), [0.0; 4], [0.0; 4], *push),
                };
                infos.extend(kind.to_le_bytes());
                infos.extend(noise.to_le_bytes());
                infos.extend(density.to_le_bytes());
                infos.extend(clipped.to_le_bytes());
                for v in to_effect.into_iter().chain(frequency).chain(center) {
                    infos.extend(v.to_le_bytes());
                }
                infos.extend(((glasses.len() / GLASS_BYTES) as u32).to_le_bytes());
                infos.extend(0u32.to_le_bytes());
                for v in color.into_iter().chain(secondary).chain(push) {
                    infos.extend(v.to_le_bytes());
                }
            }
            if let Effect::Glass(Glass { to_layer, to_slot, page, look, shape, nested, past, layer, out, under, exact }) = &job.effect {
                let numbers = to_layer.iter().chain(&look.half_size).chain(to_slot).chain(&look.radii).chain(&look.smoothings).chain(&look.light);
                for v in numbers.chain(&[look.strength, look.splay, look.distance, look.intensity, look.bevel, look.dispersion]) {
                    glasses.extend(v.to_le_bytes());
                }
                let kind = if shape.is_some() { 2 } else { !look.even() as u32 };
                let part = |i: usize| parts.get(i).zip(works.get(i)).map_or((0, [0; 4]), |((_, _, level), work)| (*level, *work));
                let ((height_level, height), (edge_level, edge)) = (part(1), part(2));
                for v in [kind, height_level, edge_level, *nested as u32 + 2 * *past as u32 + 4 * *exact as u32 + 8 * *layer as u32].into_iter().chain(height).chain(edge) {
                    glasses.extend(v.to_le_bytes());
                }
                for v in page {
                    glasses.extend(v.to_le_bytes());
                }
                for v in out {
                    glasses.extend(v.to_le_bytes());
                }
                let from = |at: &[f32; 3]| [at[0], at[1], at[2], 0.0];
                let shaped = |i: usize| from(&shape.as_ref().map_or([0.0; 3], |shapes| shapes[i].1));
                for v in from(under).into_iter().chain(shaped(0)).chain(shaped(1)) {
                    glasses.extend(v.to_le_bytes());
                }
            }
            let [_, _, w, h] = job.shown().map(|v| v as u32);
            if let (true, Some(batch)) = (blurs, batches.last_mut()) {
                for (i, work) in works.iter().enumerate().skip(first) {
                    tile(&mut batch.small, index + i, work[2], work[3]);
                }
                let list = match (direct, glass) {
                    (true, _) => &mut batch.direct,
                    (_, true) => &mut batch.glass,
                    _ => &mut batch.big,
                };
                tile(list, index, w, h);
                filtered.extend(works[..first].first().map(|work| (*work, job.shown())));
            } else {
                tile(&mut filters, index, w, h);
                filtered.extend(works.first().map(|work| (*work, job.slot)));
            }
        }
        let filtered_size = (filtered_width, shelves[1].1 + shelves[1].2);
        if work_size.1.max(filtered_size.1) > 8192 {
            return Err("blurs past their textures".into());
        }
        let make = |label: &str, w: u32, h: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            on_card(device, label, w, h, format, usage)
        };
        let [work_needed, filtered_needed] = &mut self.needed;
        let blurs = batches.iter().any(|batch| !batch.small.is_empty());
        if let Some((w, h)) = blurs.then(|| remade(self.work.as_ref().map(|(_, _, w, h)| (*w, *h)), work_size, work_needed)).flatten() {
            let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
            drop_from_card(device, self.work.take().map(|(a, b, ..)| [a, b]), (w, h));
            self.work = Some((make("ligma blur work", w, h, wgpu::TextureFormat::Rgba16Float, usage), make("ligma blur work", w, h, wgpu::TextureFormat::Rgba16Float, usage), w, h));
        }
        if let Some((w, h)) = (!filtered.is_empty()).then(|| remade(self.filtered.as_ref().map(|(_, w, h)| (*w, *h)), filtered_size, filtered_needed)).flatten() {
            drop_from_card(device, self.filtered.take().map(|(texture, ..)| [texture]), (w, h));
            self.filtered = Some((make("ligma filtered", w, h, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC), w, h));
        }
        // All it reads in one buffer, as making each took longer than writing
        // them does
        let align = device.limits().min_storage_buffer_offset_alignment.max(1) as usize;
        let mut read: Vec<u8> = Vec::new();
        let mut put = |bytes: &mut dyn Iterator<Item = u8>| {
            read.resize(read.len().next_multiple_of(align), 0);
            let from = read.len();
            read.extend(bytes);
            (from as u64, (read.len() - from) as u64)
        };
        let infos = put(&mut infos.into_iter());
        // Each octave a vec4
        if sets.is_empty() {
            sets.push([0.0; 36]);
        }
        let octaves = put(&mut sets.iter().flat_map(|set| (0..12).flat_map(move |i| (0..4).map(move |j| if j < 3 { set[i * 3 + j] } else { 0.0 }))).flat_map(f32::to_le_bytes));
        let glasses = if glasses.is_empty() { vec![0; GLASS_BYTES] } else { glasses };
        let glasses = put(&mut glasses.into_iter());
        let mut list = |tiles: &[[u32; 4]]| (tiles.len() as u32, put(&mut tiles.iter().flatten().flat_map(|v| v.to_le_bytes())));
        let lists: Vec<_> = batches.iter().map(|Batch { small, big, glass, direct }| [small, big, glass, direct].map(|tiles| list(tiles))).collect();
        let filters = list(&filters);
        let read = {
            // `create_buffer_init` panics where there's no memory for it or the
            // GPU was removed
            let size = (read.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ligma blurs"), size, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: true });
            buffer.get_mapped_range_mut(..).map_err(|error| format!("blurs: {error}"))?.slice(..read.len()).copy_from_slice(&read);
            buffer.unmap();
            buffer
        };
        let part = |(offset, size): (u64, u64)| wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &read, offset, size: std::num::NonZeroU64::new(size) });
        let texture_view = texture.create_view(&Default::default());
        // All in one pass, wgpu putting the barriers each needs between them,
        // as each pass takes two command lists. Timed, each has its own
        let mut shared = match &self.timer {
            Some(_) => None,
            None => Some(encoder.begin_compute_pass(&Default::default()).forget_lifetime()),
        };
        let mut pass = |label: &'static str, pipeline: &wgpu::ComputePipeline, (count, tiles): (u32, (u64, u64)), src: &wgpu::TextureView, under: &wgpu::TextureView, out: &wgpu::TextureView, slot: bool| {
            if count == 0 {
                return;
            }
            let out_binding = if slot { 4 } else { 3 };
            let mut entries = vec![
                wgpu::BindGroupEntry { binding: 0, resource: part(infos) },
                wgpu::BindGroupEntry { binding: 1, resource: part(tiles) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: out_binding, resource: wgpu::BindingResource::TextureView(out) },
            ];
            if std::ptr::eq(pipeline, &self.filter) {
                entries.push(wgpu::BindGroupEntry { binding: 5, resource: part(octaves) });
            }
            if [&self.glass, &self.clear_glass].into_iter().any(|with| std::ptr::eq(pipeline, with)) {
                entries.push(wgpu::BindGroupEntry { binding: 6, resource: part(glasses) });
                entries.push(wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(under) });
            }
            if [&self.glass, &self.clear_glass, &self.horizontal, &self.vertical].into_iter().any(|with| std::ptr::eq(pipeline, with)) {
                entries.push(wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&self.between) });
            }
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipeline.get_bind_group_layout(0), entries: &entries });
            let mut timed;
            let compute = match (&mut self.timer, &mut shared) {
                (Some(timer), _) => {
                    timed = encoder.begin_compute_pass(&timer.pass(label)).forget_lifetime();
                    &mut timed
                }
                (None, Some(shared)) => shared,
                (None, None) => return,
            };
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &group, &[]);
            let x = count.min(65535);
            compute.dispatch_workgroups(x, count.div_ceil(x), 1);
        };
        let work = self.work.as_ref().map(|(a, b, _, _)| [a, b].map(|work| work.create_view(&Default::default())));
        let aside = self.filtered.as_ref().map(|(filtered, _, _)| filtered.create_view(&Default::default()));
        for [small, big, glass, direct] in lists {
            if let Some([a, b]) = &work {
                pass("blur.down", &self.down, small, &texture_view, a, a, false);
                pass("blur.horizontal", &self.horizontal, small, a, a, b, false);
                pass("blur.vertical", &self.vertical, small, b, b, a, false);
                pass("blur.up", &self.up, big, a, a, &texture_view, true);
                pass("blur.glass", &self.glass, glass, a, a, &texture_view, true);
            }
            if let Some(aside) = &aside {
                pass("blur.direct", &self.clear_glass, direct, work.as_ref().map_or(&texture_view, |[a, _]| a), &texture_view, aside, true);
            }
        }
        // Those go from their slots to the filtered texture, then back to the
        // slots
        if let (false, Some((out, _, _)), Some(aside)) = (filtered.is_empty(), &self.filtered, &aside) {
            pass("blur.noise", &self.filter, filters, &texture_view, &texture_view, aside, true);
            drop(pass);
            drop(shared.take());
            for (work, slot) in &filtered {
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo { texture: out, mip_level: 0, origin: wgpu::Origin3d { x: work[0], y: work[1], z: 0 }, aspect: wgpu::TextureAspect::All },
                    wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x: slot[0] as u32, y: slot[1] as u32, z: 0 }, aspect: wgpu::TextureAspect::All },
                    wgpu::Extent3d { width: work[2], height: work[3], depth_or_array_layers: 1 },
                );
            }
        }
        if let Some(timer) = &mut self.timer {
            timer.resolve(device, encoder);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use vello::wgpu::naga;

    #[test]
    fn blurs_as_wide_at_a_level_as_without() {
        // A line blurred as the shader does: averaged to the level, weighted
        // by a tent, and taken from between
        let spread = |reach: f32| {
            let level = super::level(reach);
            let size = 1usize << level;
            let r = if level > 0 { super::within_level(reach / size as f32) } else { reach };
            let tent = |far: usize| (1.0 - far as f32 / r).max(0.0);
            let weights: f32 = 1.0 + 2.0 * (1..64).map(tent).sum::<f32>();
            let (mut sum, mut far) = (0.0, 0.0);
            // Wherever in a pixel of the level it is
            for at in 0..size {
                let line = 64 * size + at;
                let work: Vec<f32> = (0..128).map(|x: usize| tent(x.abs_diff(64)) / weights / size as f32).collect();
                for x in 0..127 * size {
                    let p = ((x as f32 + 0.5) / size as f32 - 0.5).max(0.0);
                    let (low, toward) = (p.floor() as usize, p.fract());
                    let here = work[low] * (1.0 - toward) + work[low + 1] * toward;
                    sum += here;
                    far += here * (x as f32 - line as f32).powi(2);
                }
            }
            // And the pixel's own width
            (6.0 * (far / sum + 1.0 / 12.0)).sqrt()
        };
        for reach in [8.0, 10.5, 12.0, 14.0, 18.5, 20.5, 24.0, 28.0, 35.0, 50.0, 100.0, 173.0] {
            let is = spread(reach);
            assert!((is / reach - 1.0).abs() < 0.01, "blurred by {reach} it's as wide as by {is}");
        }
    }

    #[test]
    fn shader_is_valid() {
        let module = naga::front::wgsl::parse_str(super::SHADER).unwrap_or_else(|error| panic!("{}", error.emit_to_string(super::SHADER)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap();
    }
}
