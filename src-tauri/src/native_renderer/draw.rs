//! What `tree.rs` draws with where Skia draws: Figma's blend modes, blurs,
//! noise, glass, and how images and patterns are sampled. What Skia has
//! nothing built in for are small SkSL programs

use std::cell::OnceCell;
use crate::native_renderer::fast::HashMap;

use skia_safe::image_filters::CropRect;
use skia_safe::{
    color_filters, image_filters, BlendMode, Blender, Canvas, ClipOp, Color4f, Data, FilterMode, Image, ImageFilter, Matrix, MipmapMode, Paint, Rect,
    RuntimeEffect, SamplingOptions, Shader, TileMode,
};

#[derive(Clone, Copy)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// Figma's blend modes Skia has built in
pub fn blend(mode: &str) -> Option<BlendMode> {
    Some(match mode {
        "PASS_THROUGH" | "NORMAL" => BlendMode::SrcOver,
        "DARKEN" => BlendMode::Darken,
        "MULTIPLY" => BlendMode::Multiply,
        "COLOR_BURN" => BlendMode::ColorBurn,
        "LIGHTEN" => BlendMode::Lighten,
        "SCREEN" => BlendMode::Screen,
        "COLOR_DODGE" => BlendMode::ColorDodge,
        "OVERLAY" => BlendMode::Overlay,
        "SOFT_LIGHT" => BlendMode::SoftLight,
        "HARD_LIGHT" => BlendMode::HardLight,
        "DIFFERENCE" => BlendMode::Difference,
        "EXCLUSION" => BlendMode::Exclusion,
        "HUE" => BlendMode::Hue,
        "SATURATION" => BlendMode::Saturation,
        "COLOR" => BlendMode::Color,
        "LUMINOSITY" => BlendMode::Luminosity,
        "LINEAR_DODGE" => BlendMode::Plus,
        _ => return None,
    })
}

/// Blend modes drawn with Figma's own formulas, on premultiplied colors,
/// where Skia's differ from them. Color burn and dodge differ only in how
/// they guard against dividing by nearly nothing, and Skia's built-in ones
/// match Figma's canvas better under a layer's opacity
const BLENDERS: [(&str, &str); 3] = [
    ("LINEAR_BURN", LINEAR_BURN),
    ("SOFT_LIGHT", SOFT_LIGHT),
    ("LINEAR_DODGE", LINEAR_DODGE),
];

/// LINEAR_DODGE: the sum, clamped, with alpha as in source over. Skia's
/// plus adds alpha up as well
const LINEAR_DODGE: &str = r#"
half4 main(half4 src, half4 dst) {
    return half4(min(half3(1), src.rgb + dst.rgb), src.a + dst.a - src.a * dst.a);
}
"#;

/// A diamond gradient: the ramp, along x, by the distance from the middle
/// summed across both axes
const DIAMOND: &str = r#"
uniform shader ramp;
half4 main(float2 p) {
    float2 d = abs(p - 0.5);
    return ramp.eval(float2(2.0 * (d.x + d.y), 0.5));
}
"#;

/// Figma's luminance mask: the root of the weighted squares of the color as
/// kept, premultiplied, times its alpha
const LUMINANCE: &str = r#"
half4 main(half4 color) {
    float3 c = float3(color.rgb);
    return half4(0, 0, 0, half(sqrt(dot(c * c, float3(0.299, 0.587, 0.114))) * float(color.a)));
}
"#;

pub(super) fn color(rgba: Rgba, alpha: f32) -> Color4f {
    Color4f::new(rgba.r, rgba.g, rgba.b, (rgba.a * alpha).clamp(0.0, 1.0))
}

/// `color` as Figma draws it all over a shape: premultiplied, to one of 256
/// levels each. Halfway between two, as 10%, 30%, 50%, 70% and 90% are, it's
/// the lower
pub(super) fn solid_color(rgba: Rgba, alpha: f32) -> Color4f {
    let Color4f { r, g, b, a } = color(rgba, alpha);
    let level = |channel: f32| (channel * 255.0 + 0.499).floor().clamp(0.0, 255.0);
    let shown = level(a);
    if shown == 0.0 {
        return Color4f::new(0.0, 0.0, 0.0, 0.0);
    }
    let [r, g, b] = [r, g, b].map(|channel| level(channel * a) / shown);
    Color4f::new(r, g, b, shown / 255.0)
}

/// LINEAR_BURN on premultiplied colors: the separable blend formula with
/// B(s, d) = max(0, s + d - 1)
const LINEAR_BURN: &str = r#"
half4 main(half4 src, half4 dst) {
    half3 rgb = max(half3(0), src.rgb + dst.rgb - src.a * dst.a);
    return half4(rgb, src.a + dst.a - src.a * dst.a);
}
"#;

/// Figma's soft light, which differs from the W3C's: a light source
/// brightens by `cb (1 - cb)`, as in Pegtop's, and a dark one darkens by the
/// W3C's `D(cb) - cb`, so it isn't Skia's
const SOFT_LIGHT: &str = r#"
half4 main(half4 src, half4 dst) {
    float4 s = float4(src);
    float4 d = float4(dst);
    if (s.a == 0.0) {
        return dst;
    }
    float3 cs = s.rgb / s.a;
    float3 cb = d.a > 0.0 ? d.rgb / d.a : float3(0);
    float3 dark = mix((16.0 * cb - 12.0) * cb + 3.0, inversesqrt(cb + 1e-6) - 1.0, step(0.25, cb));
    float3 e = mix(dark, 1.0 - cb, step(0.5, cs));
    float3 mixed = cb * (1.0 + e * (2.0 * cs - 1.0));
    float3 rgb = s.rgb * (1.0 - d.a) + d.rgb * (1.0 - s.a) + s.a * d.a * mixed;
    return half4(half3(rgb), half(s.a + d.a - s.a * d.a));
}
"#;

/// The source over the destination's alpha, which undoes a blur's fading at
/// the edge of what it blurred
const DIVIDE: &str = r#"
half4 main(half4 src, half4 dst) {
    return dst.a > 0.0 ? half4(float4(src) / float(dst.a)) : half4(0);
}
"#;

/// Pixels wide `TENT` blurs at most, each side: wider is blurred that much
/// smaller, as nothing as fine as a pixel's left in it
const TENT_MOST: f32 = 16.0;

/// The average of every other one of 4 by 4 around it
const EVERY_OTHER: &str = r#"
uniform shader content;

half4 main(float2 p) {
    return 0.25 * (content.eval(p + float2(-1, -1)) + content.eval(p + float2(1, -1)) + content.eval(p + float2(-1, 1)) + content.eval(p + float2(1, 1)));
}
"#;

/// Figma's blur along `way`: a triangle as wide as `radius` each side, in
/// pixels, of what's `inside` alone. Bars about as wide show through it a
/// fifth fainter than through the Gaussian of the same spread
const TENT: &str = r#"
uniform shader content;
uniform float2 way;
uniform float radius;
uniform float4 inside;

half4 main(float2 p) {
    float here = dot(p, way);
    float from = dot(inside.xy, way);
    float to = dot(inside.zw, way);
    float4 sum = float4(0.0);
    float weight = 0.0;
    for (int i = -16; i <= 16; i++) {
        float t = float(i);
        float w = max(radius - abs(t), 0.0) * clamp(min(here + t - from, to - here - t) + 0.5, 0.0, 1.0);
        if (w > 0.0) {
            sum += w * float4(content.eval(p + way * t));
            weight += w;
        }
    }
    return weight > 0.0 ? half4(sum / weight) : half4(0.0);
}
"#;

/// The least alpha, of 255, an image fill's texels cast a silhouette from,
/// seen through its `opacity`. Figma's do where over 9/16 of a step is left
/// of it, its canvas between 0.56 and 0.565. Past 255 none do
pub(super) fn casts_from(opacity: f32) -> u32 {
    (0.5625 / opacity.max(1e-6)).floor() as u32 + 1
}

/// Every pixel of `least` alpha, of 255, and up made opaque and the rest
/// clear. Made once each: its table is a texture, and each new one uploads its
/// own
fn cut_out(least: u32) -> skia_safe::ColorFilter {
    static FILTERS: [std::sync::OnceLock<skia_safe::ColorFilter>; 256] = [const { std::sync::OnceLock::new() }; 256];
    let least = least.clamp(1, 256) as usize;
    FILTERS[least - 1]
        .get_or_init(|| {
            let alpha: [u8; 256] = std::array::from_fn(|a| if a >= least { 255 } else { 0 });
            color_filters::table_argb(Some(&alpha), None, None, None).expect("table color filter")
        })
        .clone()
}

/// Every pixel with any coverage made opaque, as Figma's silhouettes are
pub(super) fn silhouette() -> skia_safe::ColorFilter {
    cut_out(1)
}

/// The standard deviation of Figma's blur of `radius`. It blurs with a
/// triangle as wide as the radius each side, which a Gaussian of the same
/// spread matches to within a level or two
pub fn tent_sigma(radius: f64) -> f32 {
    (radius / 6f64.sqrt()) as f32
}

/// Skia blurs no more than this many pixels wide, however wide it's asked
pub(super) const MAX_SIGMA: f32 = 500.0;

/// `wide_blur` of a white box over `area`, the weight a blur clamped to it
/// divides by. Wider than Skia blurs, the box is made at the lower
/// resolution it's blurred at: made at full resolution first, zoomed in on
/// something big, it'd be a texture as big as the GPU allows, a gigabyte,
/// only to be scaled down
pub(super) fn wide_blur_box(area: Rect, sigma: f32, device: f32) -> Option<ImageFilter> {
    let white = skia_safe::shaders::color(skia_safe::Color::WHITE);
    let k = sigma * device / MAX_SIGMA;
    if k <= 1.0 {
        return wide_blur(sigma, device, image_filters::shader(white, CropRect::from(area)), None);
    }
    let small = Rect::from_ltrb(area.left / k, area.top / k, area.right / k, area.bottom / k);
    let boxed = image_filters::shader(white, CropRect::from(small));
    let blurred = image_filters::blur((sigma / k, sigma / k), TileMode::Decal, boxed, None);
    let linear = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
    let up = image_filters::matrix_transform(&Matrix::scale((k, k)), linear, blurred);
    image_filters::offset((0.0, 0.0), up, CropRect::default())
}

/// A blur of `sigma` in the canvas's units, where one is `device` pixels.
/// Wider than Skia goes, it's blurred at a lower resolution instead, as
/// Figma's big blurs show zoomed in
pub(super) fn wide_blur(sigma: f32, device: f32, input: Option<ImageFilter>, crop: Option<Rect>) -> Option<ImageFilter> {
    let crop = crop.map(CropRect::from).unwrap_or_default();
    let k = sigma * device / MAX_SIGMA;
    if k <= 1.0 {
        return image_filters::blur((sigma, sigma), TileMode::Decal, input, crop);
    }
    let linear = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
    let down = image_filters::matrix_transform(&Matrix::scale((1.0 / k, 1.0 / k)), linear, input);
    let blurred = image_filters::blur((sigma / k, sigma / k), TileMode::Decal, down, None);
    let up = image_filters::matrix_transform(&Matrix::scale((k, k)), linear, blurred);
    image_filters::offset((0.0, 0.0), up, crop)
}

/// Starts a layer of `canvas` that's blurred as Figma blurs by `radius`, in the
/// canvas's units, where one is about `device` pixels, of what's in `inside`
/// alone where there's one. What's in it shows within `bounds`. None where
/// the blur's too little to differ from `wide_blur`, or can't be. Two are
/// restored after it
pub(super) fn tent_layer(canvas: &Canvas, kit: &Kit, radius: f32, device: f32, bounds: &Rect, inside: Option<Rect>) -> Option<()> {
    let scale = device.min(TENT_MOST / radius);
    let tent = kit.tent.as_ref().filter(|_| radius * device >= 3.0 && scale > 0.0 && scale.is_finite())?;
    let scaled = |rect: &Rect| Rect::new(rect.left * scale, rect.top * scale, rect.right * scale, rect.bottom * scale);
    let far = 1e9;
    let inside = inside.map_or(Rect::new(-far, -far, far, far), |inside| scaled(&inside));
    let along = |way: [f32; 2], input: Option<ImageFilter>| {
        let mut builder = skia_safe::runtime_effect::RuntimeShaderBuilder::new(tent.clone());
        builder.set_uniform_float("way", &way).ok()?;
        builder.set_uniform_float("radius", &[radius * scale]).ok()?;
        builder.set_uniform_float("inside", &[inside.left, inside.top, inside.right, inside.bottom]).ok()?;
        image_filters::runtime_shader_with_options(&builder, TENT_MOST + 1.0, "content", input, false)
    };
    let within = scaled(bounds).with_outset((2.0, 2.0));
    // Skia can't tell where a shader stops, and would run each over all of the
    // picture, however little is blurred
    let cut = |area: Rect, filter| image_filters::crop(area, TileMode::Decal, filter);
    let across = cut(within.with_outset((0.0, TENT_MOST + 1.0)), along([1.0, 0.0], None)?)?;
    let filter = along([0.0, 1.0], Some(across))?;
    // With the last one cropped, Skia's index of where a picture's calls draw
    // has what's in a node of its own in the layer elsewhere, and tiles leave
    // it out. A clip does as well, but not in perspective, where it's a shape
    // to cut out, and where there's no index
    let seen = canvas.local_to_device_as_3x3().has_perspective();
    let mut paint = Paint::default();
    paint.set_image_filter(if seen { cut(within, filter)? } else { filter });
    canvas.save();
    // A unit's a pixel of it, as shaders in filters have them
    canvas.scale((1.0 / scale, 1.0 / scale));
    if !seen {
        canvas.clip_rect(within, ClipOp::Intersect, false);
    }
    canvas.save_layer(&skia_safe::canvas::SaveLayerRec::default().bounds(&within).paint(&paint));
    super::emit::layer(canvas, Some(&within));
    canvas.scale((scale, scale));
    Some(())
}

/// Figma's fractal noise, which its noise and texture effects are made of:
/// three octaves of gradient noise on a grid hashed the way Figma does. Its
/// first uniform is `LEAST`
const FBM: &str = r#"
uniform float least;

float cellHash(float2 cell) {
    float t = dot(cell, float2(12.9898, 78.233));
    // Rounded before it's taken away, as Figma's is: the hash is down to the
    // last bit, which as one step the GPU keeps more of
    float turns = max(floor(t / 3.14159) * 3.14159, least);
    t = t - turns;
    return fract(sin(t * 2.71828) * 438.5453 + 1.73205);
}

float component(float2 cell, float2 k, float s) {
    return 2.0 * (fract(sin(dot(k, cell) * 0.0625) * (s + 312.0)) - 0.5);
}

float2 slope(float2 cell, float3 octave) {
    float a = cellHash(cell);
    float s1 = octave.x * a * 1.61803 + 18.345;
    float s2 = octave.x * a * 0.61803 + 21.543;
    float gx = component(cell, float2(12.42, 78.23) * octave.y, s1);
    float gy = component(cell, float2(-19.98, 31.21) * octave.z, s2);
    return float2(gx, gy) / length(float2(gx, gy));
}

float fade(float t) {
    return t * t * (3.0 - 2.0 * t);
}

float gradientNoise(float3 octave, float2 p) {
    float2 c = floor(p);
    float2 f = fract(p);
    float2 u = float2(fade(f.x), fade(f.y));
    float a = dot(f, slope(c, octave));
    float b = dot(f - float2(1, 0), slope(c + float2(1, 0), octave));
    float d = dot(f - float2(0, 1), slope(c + float2(0, 1), octave));
    float e = dot(f - float2(1, 1), slope(c + float2(1, 1), octave));
    return mix(mix(a, b, u.x), mix(d, e, u.x), u.y);
}

// Three octaves at `q`, from -1.75 to 1.75
float fbm(float3 a, float3 b, float3 c, float2 q) {
    return gradientNoise(a, q) + gradientNoise(b, q * 2.0) / 2.0 + gradientNoise(c, q * 4.0) / 4.0;
}
"#;

/// Less than anything `FBM` works out, which the GPU's compiler isn't to know
pub(super) const LEAST: f32 = -1e30;

/// `FBM` for what Skia draws without a GPU, where its sines are too far off
/// for the hashes made of them to come out as a GPU's
fn fbm_by_hand() -> String {
    const SINE: &str = r#"
float sine(float x) {
    float turns = floor(x / 3.14159265 + 0.5);
    float r = ((x - turns * 3.140625) - turns * 0.0009670257568359375) - turns * 6.2771141529083252e-7;
    float q = r * r;
    float s = r + r * q * (-0.16666667 + q * (0.0083333310 + q * (-0.00019840874 + q * (0.0000027525562 - q * 0.000000023889859))));
    return s * (1.0 - 2.0 * (turns - 2.0 * floor(turns / 2.0)));
}
"#;
    format!("{SINE}{}", FBM.replace("sin(", "sine("))
}

const NOISE_OCTAVES: usize = 36;

/// Noise octaves as Figma hashes them for noise and grain of `seed`, where
/// the tab couldn't say how its GPU rounds them. Any GPU's grain differs from
/// another's, this is a likely one, and the larger the seed the more it does
pub(super) fn noise_octaves(seed: i32) -> [f32; NOISE_OCTAVES] {
    let hash = |x: f32| (((x * 91.3458 + 12.345).sin() * 43758.547) as f32).rem_euclid(1.0);
    let mut out = [0.0; NOISE_OCTAVES];
    for field in 0..4 {
        for octave in 0..3 {
            let seed = ((seed.wrapping_add(field) as f32 * 91.3458 + octave as f32 * 57.123 + 12.345).sin() * 43758.547).rem_euclid(1.0);
            let at = (field as usize * 3 + octave) * 3;
            out[at] = seed;
            out[at + 1] = hash(seed + 2.6457);
            out[at + 2] = hash(seed + 3.6055);
        }
    }
    out
}

/// Figma's noise effect: three octaves of hashed gradient noise in node
/// space, one field a channel, of which values in a band as wide as the
/// density show. Monotone shows `color` where the fields' luma is in the low
/// band, duotone `secondary` there and `color` in the high band, multitone
/// the fields as they are where the fourth one is in the low band. The
/// hashes are Figma's, so the grain lands where Figma's does
const NOISE: &str = r#"
uniform float2 frequency;
uniform float2 center;
uniform float kind;
uniform float density;
uniform half4 color;
uniform half4 secondary;
// Each field's octaves: the octave's seed and its two gradient scales
uniform float3 octaves[12];

float band(float v, bool upper) {
    float low = 10.0 * ((upper ? 0.75 : 0.25) - density / 4.0);
    float high = low + 10.0 * (density / 2.0);
    float x = v * 10.0;
    return step(low, x) * (1.0 - step(high, x));
}

// From 0 to 1
float field(float3 a, float3 b, float3 c, float2 q) {
    return (fbm(a, b, c, q) + 1.0) / 2.0;
}

half4 grain(float2 p) {
    float2 at = (p - center) * frequency;
    float r = field(octaves[0], octaves[1], octaves[2], at);
    float g = field(octaves[3], octaves[4], octaves[5], at);
    float b = field(octaves[6], octaves[7], octaves[8], at);
    if (kind == 0.0) {
        float a = band(field(octaves[9], octaves[10], octaves[11], at), false) * color.a;
        return half4(half3(float3(2.0 * r - 0.5, 2.0 * g - 0.5, 2.0 * b - 0.5) * a), half(a));
    }
    float luma = 0.213 * r + 0.715 * g + 0.072 * b;
    float low = band(luma, false);
    if (kind == 1.0) {
        float a = low * color.a;
        return half4(color.rgb * half(a), half(a));
    }
    if (low == 1.0) {
        return half4(secondary.rgb * secondary.a, secondary.a);
    }
    float a = band(luma, true) * color.a;
    return half4(color.rgb * half(a), half(a));
}
"#;

/// Its grain where a pixel's middle is
const NOISE_AT: &str = "half4 main(float2 p) { return grain(p); }";

/// Its grain at 16 places in a pixel on average, as `IN_A_PIXEL` has them,
/// where it's on a layer turned in three dimensions. Figma draws those flat
/// first, at more texels than show, then averages what's in each pixel
const NOISE_IN_A_PIXEL: &str = r#"
half4 main(float2 p) {
    float2x2 footprint = seen(p);
    half4 sum = half4(0);
    for (int i = 0; i < 4; i++) {
        for (int j = 0; j < 4; j++) {
            float2 o = float2(mod(float(i), 2.0), floor(float(i) / 2.0)) * 0.5 - 0.25;
            o += float2(mod(float(j) * 2.0 + 1.0, 5.0), float(j)) * 0.125 - 0.1875;
            sum += grain(p + footprint * o);
        }
    }
    return sum / 16.0;
}
"#;

/// Figma's texture effect moves what a node drew by two noise fields, as
/// far as its radius. This is where to, a quarter of it in red and green
/// about the middle, for a displacement map
const TEXTURE: &str = r#"
uniform float2 frequency;
uniform float2 center;
uniform float2 right;
uniform float2 down;
uniform float3 octaves[6];

half4 main(float2 p) {
    float2 at = (p - center) * frequency;
    float x = fbm(octaves[0], octaves[1], octaves[2], at);
    float y = fbm(octaves[3], octaves[4], octaves[5], at);
    float2 by = (x * right + y * down) / 4.0 + 0.5;
    return half4(half(by.x), half(by.y), 0.0, 1.0);
}
"#;

/// Figma's glass, over what's under it blurred, in the space of the plane
/// it's in: vello_blur.rs's for what Skia draws, see there for what's what.
/// `alone` is whether there's no page under it to be lit. How far a pixel's
/// bent and how it's lit, `seen`, is `GLASS_BOX`'s or `GLASS_SHAPE`'s
const GLASS: &str = r#"
uniform shader under;
uniform float4 to_layer;
uniform float2 to_layer_at;
uniform float2 light;
uniform float strength;
uniform float splay;
uniform float far;
uniform float intensity;
uniform float dispersion;
uniform float alone;

float2 unit(float2 v) {
    float square = dot(v, v);
    return square > 1e-10 ? v / sqrt(square) : float2(0.0);
}

float2x2 linear() {
    return float2x2(to_layer.xy, to_layer.zw);
}

float3 seen(float2 here);
// Where `here` of what it's drawn in is in the plane, and back
float2 to_plane(float2 here);
float2 from_plane(float2 here);

half4 main(float2 at) {
    float2 here = to_plane(at);
    float3 bent = seen(here);
    float2 by = inverse(linear()) * bent.xy;
    float4 c = float4(0.0);
    float weights = 0.0;
    for (int i = 0; i < 6; i++) {
        float t = (float(i) + 1.0) / 7.0 - 0.5;
        float w = 1.0 - abs(2.0 * t);
        float4 red = under.eval(from_plane(here + by * (1.0 + (t + 0.5) * dispersion)));
        float4 green = under.eval(from_plane(here + by * (1.0 + t * dispersion)));
        float4 blue = under.eval(from_plane(here + by * (1.0 + (t - 0.5) * dispersion)));
        c += float4(red.r, green.g, blue.b, max(max(red.a, green.a), blue.a)) * w;
        weights += w;
    }
    c = clamp(float4(c.rgb / weights + strength * bent.z, c.a / weights), 0.0, 1.0);
    return half4(float4(c.rgb, alone > 0.0 ? max(c.a, max(c.r, max(c.g, c.b))) : c.a));
}
"#;

/// Of a box. A pixel along its edge is taken in 16 places, and what's under
/// it in one, as a loop of those takes seconds to compile. `to_screen` takes
/// the plane's space to the screen's pixels, `PLAIN` is whether its corners
/// are alike and aren't smoothed, and `ON_SCREEN` whether it's drawn, and
/// what's under it is, as it's on the screen rather than in the plane
const GLASS_BOX: &str = r#"
uniform float2 half_size;
uniform float4 radii;
uniform float4 smoothings;
uniform float bevel;
uniform float even;
uniform float3x3 to_screen;
uniform float3x3 from_screen;

float2 to_plane(float2 here) {
    if (!ON_SCREEN) {
        return here;
    }
    float3 at = from_screen * float3(here, 1.0);
    return at.xy / at.z;
}

float2 from_plane(float2 here) {
    if (!ON_SCREEN) {
        return here;
    }
    float3 at = to_screen * float3(here, 1.0);
    return at.xy / at.z;
}

float to_box(float2 p, float2 h) {
    float2 d = abs(p) - h;
    return length(max(d, float2(0.0))) + min(max(d.x, d.y), 0.0);
}

float to_smoothed(float2 p, float2 h, float radius, float smoothing) {
    float least = min(h.x, h.y);
    if (radius <= 0.0) {
        return to_box(p, h);
    }
    float s = max(smoothing - max(radius * (1.0 + smoothing) - least, 0.0) / radius, 0.0);
    float r = min(radius, least);
    if (PLAIN || s <= 0.00001) {
        return to_box(p, h - r) - r;
    }
    float2 inward = h - abs(p);
    float2 c = float2(max(inward.x, inward.y), min(inward.x, inward.y));
    float reach = (1.0 + s) * r;
    if (c.x >= reach) {
        return -c.y;
    }
    float quarter = 1.5707963;
    float turn = 0.5 * quarter * s;
    float2 away = c - r;
    if (dot(-away, float2(0.70710678)) >= length(away) * cos(0.5 * quarter * (1.0 - s))) {
        return length(away) - r;
    }
    float x = r * tan(0.5 * turn) * cos(turn);
    float y = x * tan(turn);
    float third = (reach - sin(0.5 * quarter * (1.0 - s)) * r * 1.41421356 - x - y) / 3.0;
    float2 p0 = float2(reach, 0.0);
    float2 p1 = float2(reach - 2.0 * third, 0.0);
    float2 p2 = float2(reach - 3.0 * third, 0.0);
    float2 p3 = float2(reach - 3.0 * third - x, y);
    float2 k3 = p3 - 3.0 * p2 + 3.0 * p1 - p0;
    float2 k2 = 3.0 * (p2 - 2.0 * p1 + p0);
    float2 k1 = 3.0 * (p1 - p0);
    float nearest = 1e9;
    for (int start = 0; start < 3; start++) {
        float t = 0.5 * float(start);
        for (int i = 0; i < 3; i++) {
            float2 to = ((k3 * t + k2) * t + k1) * t + p0 - c;
            float2 way = (3.0 * k3 * t + 2.0 * k2) * t + k1;
            t = clamp(t - dot(to, way) / max(dot(way, way), 1e-9), 0.0, 1.0);
        }
        nearest = min(nearest, length(((k3 * t + k2) * t + k1) * t + p0 - c));
    }
    return -nearest;
}

// The corner of the box `nth` is of, at `p` from its middle
float2 from_corner(float2 p, int nth) {
    return half_size + p * float2(nth == 0 || nth == 3 ? 1.0 : -1.0, nth < 2 ? 1.0 : -1.0);
}

float to_edge(float2 p) {
    if (PLAIN) {
        return to_smoothed(p, half_size, radii.x, smoothings.x);
    }
    bool alike = even > 0.0;
    float d = alike ? -1e9 : to_box(p, half_size);
    for (int i = 0; i < 4; i++) {
        d = max(d, to_smoothed(alike ? p : from_corner(p, i), alike ? half_size : 2.0 * half_size, radii[i], smoothings[i]));
        if (alike) {
            break;
        }
    }
    return d;
}

float to_rounded(float2 p, float4 r) {
    float d = to_box(p, half_size);
    for (int i = 0; i < 4; i++) {
        float radius = max(min(r[i], 2.0 * min(half_size.x, half_size.y)), 0.0);
        d = max(d, to_box(from_corner(p, i), 2.0 * half_size - radius) - radius);
    }
    return d;
}

float2 outward(float2 p, float4 r) {
    if (PLAIN || even > 0.0) {
        float least = min(min(half_size.x, half_size.y), r.x);
        float2 d = abs(p) - (half_size - least);
        if (max(d.x, d.y) <= (bevel >= r.x ? -bevel : 0.0)) {
            return float2(0.0);
        }
        return unit(d - min(min(d.x, d.y), 0.0)) * sign(p);
    }
    float at = to_rounded(p, r);
    return (float2(to_rounded(p + float2(0.1, 0.0), r), to_rounded(p + float2(0.0, 0.1), r)) - at) / 0.1;
}

float along(float low, float high, float x) {
    return clamp((x - low) / max(high - low, 0.00001), 0.0, 1.0);
}

// How far it bends what's under it at `p`, in the layer's space, and how
// much light's on it there
float3 bend(float2 p, float d) {
    if (d <= -far - bevel) {
        return float3(0.0);
    }
    float most = 0.999 * far;
    float deep = pow(along(-far - bevel, -bevel, d), 3.5) * far * intensity;
    float rim = along(-bevel - 0.0001, -0.3 * bevel, d);
    float2 way = mix(outward(p, max(radii, float4(max(bevel, far)))), unit(p), splay);
    float2 push = -way * mix(clamp(deep, -most, most), 0.2 * intensity * most, rim);
    float facing = dot(outward(p, radii), light);
    float lit = smoothstep(-bevel - 0.001, -0.2 * bevel, d) * (smoothstep(0.35, 1.0, -facing) + 0.6 * smoothstep(0.35, 1.0, facing));
    return float3(push, lit + 0.05 * pow(along(-far, -bevel + 0.0001, d), 2.0) * dot(way, light));
}

// A pixel of the screen across and one down at `here`, in the layer's space
float2x2 pixel(float2 here) {
    float3 on = to_screen * float3(here, 1.0);
    float3 at = from_screen * (on / on.z);
    float3 x = from_screen[0];
    float3 y = from_screen[1];
    return linear() * float2x2((x.xy * at.z - at.xy * x.z) / (at.z * at.z), (y.xy * at.z - at.xy * y.z) / (at.z * at.z));
}

float3 seen(float2 here) {
    float2 p = linear() * here + to_layer_at;
    float2x2 one_pixel = pixel(here);
    float d = to_edge(p);
    // All in one loop, and each corner in one, as the compiler has all they
    // do in the program again wherever they're called from, and took over a
    // minute for it
    bool far_in = d <= -bevel - 0.71 * max(length(one_pixel[0]), length(one_pixel[1]));
    // Bent and lit as the middle of what's inside the edge
    float4 all = float4(0.0);
    float4 inside = float4(0.0);
    for (int i = 0; i < 16; i++) {
        float row = floor(float(i) / 4.0);
        float2 q = far_in ? p : p + one_pixel * (float2(float(i) - 4.0 * row, row) / 4.0 - 0.375);
        float e = to_edge(q);
        float4 one = float4(bend(q, e), 1.0);
        all += one;
        inside += one * step(e, 0.0);
        if (far_in) {
            break;
        }
    }
    return inside.w > 0.0 ? inside.xyz / inside.w : all.xyz / 16.0;
}
"#;

/// Of any other shape, bent up its slope where `high` is it blurred, as if
/// that's how high it is, and lit where `edge`, it blurred less, ends
const GLASS_SHAPE: &str = r#"
uniform shader high;
uniform shader edge;

float2 to_plane(float2 here) {
    return here;
}

float2 from_plane(float2 here) {
    return here;
}

float3 seen(float2 here) {
    float2 p = linear() * here + to_layer_at;
    float most = 0.999 * far;
    float off = clamp(far, 1.0, 6.0);
    float2x2 back = inverse(linear());
    float2 x = back * float2(off, 0.0);
    float2 y = back * float2(0.0, off);
    float2 slope = float2(high.eval(here + x).a - high.eval(here - x).a, high.eval(here + y).a - high.eval(here - y).a) / (2.0 * off);
    float2 way = mix(unit(slope), -unit(p), splay);
    float2 lean = way * length(slope) * (far - 1.0) * 0.5;
    float2 curved = sign(lean) * pow(abs(lean), float2(1.4)) * intensity;
    float lit = smoothstep(0.0, 0.5, 2.0 - 2.0 * edge.eval(here).a);
    float facing = dot(unit(way), light);
    float2 push = mix(clamp(curved * far, float2(-most), float2(most)), curved * 0.2 * most, lit);
    return float3(push, lit * (smoothstep(0.35, 1.0, -facing) + 0.6 * smoothstep(0.35, 1.0, facing)));
}
"#;

/// Puts the noise over what the node drew, only where it drew, by how much
const NOISE_OVER: &str = r#"
half4 main(half4 src, half4 dst) {
    half4 s = src * dst.a;
    return s + dst * (1.0 - s.a);
}
"#;

/// An image fill, decoded at about the size it shows
#[derive(Clone)]
pub struct Img {
    pub image: Image,
    /// The original's size in pixels, which image fills are laid out by
    pub original: (u32, u32),
    /// For a node as Figma renders it, the absolute area it covers
    pub area: Option<Rect>,
    /// Whether none of it's see-through
    pub opaque: bool,
    /// Out of date, shown until the new one comes
    pub stale: bool,
    /// On the GPU already, for `image` to be drawn from there
    pub uploaded: Option<super::uploads::Uploaded>,
    /// The id it's still known by, once moved to where `image` is, that one's
    /// id with it, see `Img::moved`
    pub known: Option<(u32, u32)>,
    /// Where it is with others in a texture, `image` having none of its
    /// pixels, which only Vello draws from, see `sheets.rs`
    pub cell: Option<std::sync::Arc<super::sheets::Cell>>,
}

impl Img {
    /// What tells it from another, in what was drawn with it
    pub fn id(&self) -> u32 {
        let id = self.image.unique_id();
        self.known.filter(|(at, _)| *at == id).map_or(id, |(_, known)| known)
    }

    /// The same, now in the texture of `image`, which has all the same pixels
    pub fn moved(&mut self, image: Image) {
        self.known = Some((image.unique_id(), self.id()));
        self.image = image;
    }

    /// On the GPU, with its mipmaps
    pub fn bytes(&self) -> usize {
        (self.image.width() * self.image.height() * 4) as usize * 4 / 3
    }
}

/// What `NEAREST` or `SMOOTHED`, which comes before it, has at 16 places in a
/// pixel on average, which is how Figma's canvas shows images and patterns: at
/// a turned square of 4 in each quarter of the pixel. `footprint` takes a
/// pixel's offsets to the image's texels
pub(super) const IN_A_PIXEL: &str = r#"
half4 main(float2 p) {
    half4 sum = half4(0);
    for (int i = 0; i < 4; i++) {
        for (int j = 0; j < 4; j++) {
            float2 o = float2(mod(float(i), 2.0), floor(float(i) / 2.0)) * 0.5 - 0.25;
            o += float2(mod(float(j) * 2.0 + 1.0, 5.0), float(j)) * 0.125 - 0.1875;
            sum += at(p + footprint * o);
        }
    }
    return sum / 16.0;
}
"#;

/// As `IN_A_PIXEL` where each pixel's drawn 4 times 4 times over: at 2 places
/// each, which have it in as many columns and rows, 8, as Figma's 16 are in
const IN_A_SAMPLE: &str = r#"
half4 main(float2 p) {
    return (at(p + footprint * float2(0.0625)) + at(p - footprint * float2(0.0625))) / 2.0;
}
"#;

/// How many times over each way a pixel's drawn where edges aren't smoothed
pub(super) const SAMPLES: f32 = 4.0;

/// As `IN_A_PIXEL` where each pixel's drawn 4 times 4 times over: at the one
/// of its 16 places that's in each. `shown` is from texels to samples
const IN_ITS_PLACE: &str = r#"
uniform float3x3 shown;
half4 main(float2 p) {
    float2 odd = mod(floor((shown * float3(p, 1.0)).xy), 2.0);
    return at(p + footprint * float2(0.25 - 0.5 * odd.y, 0.5 * odd.x - 0.25));
}
"#;

/// Where an image is seen in perspective, each pixel has a footprint of its
/// own, worked out from where in the image it's of. `shown` is from texels to
/// pixels
const SEEN: &str = r#"
uniform float3x3 shown;
float2x2 seen(float2 p) {
    float3 d = shown * float3(p, 1.0);
    float2 x = (shown[0].xy - d.xy / d.z * shown[0].z) / d.z;
    float2 y = (shown[1].xy - d.xy / d.z * shown[1].z) / d.z;
    return float2x2(y.y, -x.y, -y.x, x.x) * (1.0 / (x.x * y.y - x.y * y.x));
}
"#;

/// An image's texels as they are
pub(super) const NEAREST: &str = r#"
uniform shader image;
uniform float2x2 footprint;
half4 at(float2 t) {
    return image.eval(t);
}
"#;

/// Those of an image's copy half as big, each the average of 4 of its own, as
/// where they meet has them smoothed. `image` is twice its size, see `SMOOTHED`
const HALVED: &str = r#"
uniform shader image;
uniform float2x2 footprint;
half4 at(float2 t) {
    return image.eval((floor(t * 0.5) * 2.0 + 1.0) * 2.0);
}
"#;

/// Texels smoothed into each other, which is how Figma's canvas shows a
/// pattern's tile, none of it into the next one's. `image` is twice its size,
/// as Skia takes a child's linear sampling for nearest at its own. Smoothing it
/// here takes 64 of its texels, which took the driver 0.2 s to compile for each
/// kind of shape filled
pub(super) const SMOOTHED: &str = r#"
uniform shader image;
uniform float2x2 footprint;
uniform float2 size;
uniform float2 gap;
uniform float2 moved;
uniform float tiled;
half4 at(float2 t) {
    t += fract(floor(t / size).yx * 0.5) * size * moved;
    if (tiled > 0.0) {
        t = clamp(fract(t / size) * (size - gap), float2(0.5), size - gap - 1.0);
    }
    return image.eval(t * 2.0);
}
"#;

/// What drawing shares across nodes and frames: compiled SkSL and pattern
/// tiles
pub struct Kit {
    pub(super) blenders: HashMap<&'static str, Blender>,
    pub(super) diamond: Option<RuntimeEffect>,
    pub(super) luminance: Option<skia_safe::ColorFilter>,
    /// Divides the source by the destination's alpha
    pub(super) divide: Option<Blender>,
    tent: Option<RuntimeEffect>,
    pub(super) every_other: Option<RuntimeEffect>,
    pub(super) noise: Option<RuntimeEffect>,
    pub(super) noise_over: Option<Blender>,
    pub(super) texture: Option<RuntimeEffect>,
    glass: [OnceCell<Option<RuntimeEffect>>; 5],
    noise_seen: OnceCell<Option<RuntimeEffect>>,
    noise_by_hand: OnceCell<Option<RuntimeEffect>>,
    texture_by_hand: OnceCell<Option<RuntimeEffect>>,
    /// An image's texels as they are, in a pixel and in a sample of one, and
    /// smoothed into each other
    pub(super) nearest: [Option<RuntimeEffect>; 2],
    /// As they are, and those of its copy half as big, at the one place in
    /// each sample Figma takes
    placed: [Option<RuntimeEffect>; 2],
    pub(super) smoothed: [Option<RuntimeEffect>; 2],
    /// The same where they're seen in perspective
    seen: [[OnceCell<Option<RuntimeEffect>>; 2]; 2],
}

impl Kit {
    pub fn new() -> Self {
        let blenders = BLENDERS
            .iter()
            .filter_map(|&(name, sksl)| {
                let effect = RuntimeEffect::make_for_blender(sksl, None).map_err(|error| log::warn!("native renderer: {name}: {error}")).ok()?;
                Some((name, effect.make_blender(Data::new_copy(&[]), None)?))
            })
            .collect();
        let diamond = RuntimeEffect::make_for_shader(DIAMOND, None).map_err(|error| log::warn!("native renderer: diamond: {error}")).ok();
        let luminance = RuntimeEffect::make_for_color_filter(LUMINANCE, None)
            .map_err(|error| log::warn!("native renderer: luminance: {error}"))
            .ok()
            .and_then(|effect| effect.make_color_filter(Data::new_copy(&[]), None));
        let divide = RuntimeEffect::make_for_blender(DIVIDE, None)
            .map_err(|error| log::warn!("native renderer: divide: {error}"))
            .ok()
            .and_then(|effect| effect.make_blender(Data::new_copy(&[]), None));
        let tent = RuntimeEffect::make_for_shader(TENT, None).map_err(|error| log::warn!("native renderer: tent: {error}")).ok();
        let every_other = RuntimeEffect::make_for_shader(EVERY_OTHER, None).map_err(|error| log::warn!("native renderer: every other: {error}")).ok();
        let noise = RuntimeEffect::make_for_shader(format!("{FBM}{NOISE}{NOISE_AT}"), None).map_err(|error| log::warn!("native renderer: noise: {error}")).ok();
        let texture = RuntimeEffect::make_for_shader(format!("{FBM}{TEXTURE}"), None).map_err(|error| log::warn!("native renderer: texture: {error}")).ok();
        let noise_over = RuntimeEffect::make_for_blender(NOISE_OVER, None)
            .map_err(|error| log::warn!("native renderer: noise over: {error}"))
            .ok()
            .and_then(|effect| effect.make_blender(Data::new_copy(&[]), None));
        let sampled = |at: &str| [IN_A_PIXEL, IN_A_SAMPLE].map(|main| RuntimeEffect::make_for_shader(format!("{at}{main}"), None).map_err(|error| log::warn!("native renderer: sampling: {error}")).ok());
        let (nearest, smoothed) = (sampled(NEAREST), sampled(SMOOTHED));
        let placed = [NEAREST, HALVED].map(|at| RuntimeEffect::make_for_shader(format!("{at}{IN_ITS_PLACE}"), None).map_err(|error| log::warn!("native renderer: sampling: {error}")).ok());
        Self { blenders, diamond, luminance, divide, tent, every_other, noise, noise_over, texture, glass: Default::default(), noise_seen: OnceCell::new(), noise_by_hand: OnceCell::new(), texture_by_hand: OnceCell::new(), nearest, placed, smoothed, seen: Default::default() }
    }

    /// `GLASS`, made once something's drawn with it, as few pages have any.
    /// Of a box, `plain` or not, in its plane or `on_screen`, or of a shape
    pub(super) fn glass(&self, plain: Option<bool>, on_screen: bool) -> Option<&RuntimeEffect> {
        let make = || {
            let seen = plain.map_or(GLASS_SHAPE.to_string(), |plain| format!("const bool PLAIN = {plain};const bool ON_SCREEN = {on_screen};{GLASS_BOX}"));
            RuntimeEffect::make_for_shader(format!("{GLASS}{seen}"), None).map_err(|error| log::warn!("native renderer: glass: {error}")).ok()
        };
        self.glass[plain.map_or(4, |plain| plain as usize + 2 * on_screen as usize)].get_or_init(make).as_ref()
    }

    /// `NOISE` as it is on a layer turned in three dimensions, made once
    /// there's one
    pub(super) fn noise_seen(&self) -> Option<&RuntimeEffect> {
        let make = || RuntimeEffect::make_for_shader(format!("{FBM}{NOISE}{SEEN}{NOISE_IN_A_PIXEL}"), None).map_err(|error| log::warn!("native renderer: noise: {error}")).ok();
        self.noise_seen.get_or_init(make).as_ref()
    }

    /// `noise` drawn without a GPU, as pattern tiles are
    pub(super) fn noise_by_hand(&self) -> Option<&RuntimeEffect> {
        let make = || RuntimeEffect::make_for_shader(format!("{}{NOISE}{NOISE_AT}", fbm_by_hand()), None).map_err(|error| log::warn!("native renderer: noise: {error}")).ok();
        self.noise_by_hand.get_or_init(make).as_ref()
    }

    /// `texture` drawn without a GPU, as pattern tiles are
    pub(super) fn texture_by_hand(&self) -> Option<&RuntimeEffect> {
        let make = || RuntimeEffect::make_for_shader(format!("{}{TEXTURE}", fbm_by_hand()), None).map_err(|error| log::warn!("native renderer: texture: {error}")).ok();
        self.texture_by_hand.get_or_init(make).as_ref()
    }

    /// `NEAREST` or `SMOOTHED` seen in perspective, for a whole pixel or for
    /// one of 16 places in it, made once there's need of it
    fn seen(&self, smooth: bool, aa: bool) -> Option<&RuntimeEffect> {
        let within = !aa as usize;
        let make = || {
            let main = [IN_A_PIXEL, IN_A_SAMPLE][within].replace("main(float2 p) {", "main(float2 p) {\n    float2x2 footprint = seen(p);");
            RuntimeEffect::make_for_shader(format!("{}{SEEN}{main}", [NEAREST, SMOOTHED][smooth as usize]), None).map_err(|error| log::warn!("native renderer: sampling in perspective: {error}")).ok()
        };
        self.seen[smooth as usize][within].get_or_init(make).as_ref()
    }

    /// Every shader drawn with on the GPU, by name
    #[cfg(test)]
    pub fn every(&self) -> Vec<(&'static str, RuntimeEffect)> {
        let all = [
            ("a diamond", self.diamond.as_ref()), ("a blur along", self.tent.as_ref()), ("half of a blur", self.every_other.as_ref()), ("noise", self.noise.as_ref()), ("noise in 3D", self.noise_seen()), ("texture", self.texture.as_ref()),
            ("glass, a box", self.glass(Some(true), false)), ("glass, a box of any corners", self.glass(Some(false), false)), ("glass, a shape", self.glass(None, false)),
            ("glass on the screen, a box", self.glass(Some(true), true)), ("glass on the screen, a box of any corners", self.glass(Some(false), true)),
            ("an image", self.nearest[0].as_ref()), ("an image in a sample", self.nearest[1].as_ref()), ("an image in its place", self.placed[0].as_ref()), ("an image, halved, in its place", self.placed[1].as_ref()),
            ("a pattern", self.smoothed[0].as_ref()), ("a pattern in a sample", self.smoothed[1].as_ref()),
            ("an image in 3D", self.seen(false, true)), ("an image in a sample in 3D", self.seen(false, false)), ("a pattern in 3D", self.seen(true, true)), ("a pattern in a sample in 3D", self.seen(true, false)),
        ];
        all.into_iter().map(|(name, effect)| (name, effect.unwrap_or_else(|| panic!("no {name}")).clone())).collect()
    }

    /// Every blend of its own, by name
    #[cfg(test)]
    pub fn every_blend(&self) -> Vec<(&'static str, Blender)> {
        self.blenders.iter().map(|(name, blender)| (*name, blender.clone())).chain([("divide", self.divide.clone().unwrap()), ("noise over", self.noise_over.clone().unwrap())]).collect()
    }
}

#[derive(Clone, Copy, Default)]
pub struct Counts {
    pub native: u32,
    /// Of those, drawn only close to Figma's look
    pub approximate: u32,
}

impl std::ops::AddAssign for Counts {
    fn add_assign(&mut self, other: Self) {
        self.native += other.native;
        self.approximate += other.approximate;
    }
}

/// Key of a node with its custom effects run on it, in its own space
pub const EFFECT: &str = "fx:";

/// Largest side custom effects run at, in pixels
pub const RENDER_LIMIT: u32 = 4096;

/// Sampling `image` with mipmaps only where it has them or Skia makes them
/// on the CPU. Those Skia makes on the GPU, for an image there without
/// them, leave a texture whose state it records wrongly, so whatever next
/// takes that texture from its cache is written in a state it isn't in
pub fn sampled(image: &Image, filter: FilterMode, mipmap: MipmapMode) -> SamplingOptions {
    let mipmap = if image.is_texture_backed() && !image.has_mipmaps() { MipmapMode::None } else { mipmap };
    SamplingOptions::new(filter, mipmap)
}

/// How many of a node's units a pixel of an image placed by `to_node` takes
/// along the axis it's squeezed the least on, which Figma has it sharp enough
/// for, however few pixels it shows across the other
pub(super) fn image_scale(to_node: &Matrix) -> f32 {
    to_node.scale_x().hypot(to_node.skew_y()).max(to_node.skew_x().hypot(to_node.scale_y()))
}

/// An image fill's shader: `img` placed by `to_node`, which maps the
/// original's pixels to the node's own coordinates, in a node `transform`
/// maps to the canvas, drawn at `px` pixels a unit where the whole image
/// shows `shown` pixels wide, or isn't to be smoothed where that's None.
/// `cast`, a fill's opacity, draws the silhouette it casts. `placed` if `px`
/// is just what it's drawn at, `SAMPLES` times over each way: how far into a
/// pixel it's drawn from
#[allow(clippy::too_many_arguments)]
pub(super) fn image_shader(kit: &Kit, img: &Img, to_node: Matrix, tile: TileMode, transform: &Matrix, px: f32, shown: Option<f32>, aa: bool, placed: Option<(f32, f32)>, cast: Option<f32>) -> Option<Shader> {
    let cast = cast.map(|opacity| cut_out(casts_from(opacity)));
    let (iw, ih) = (img.original.0 as f32, img.original.1 as f32);
    let kept = img.image.width() as f32;
    let mut local = to_node;
    local.pre_scale((iw / kept, ih / img.image.height() as f32), None);
    // Figma's canvas shows each pixel as the average of the image's texels
    // under it. Exact tiles take 16 samples a pixel, so nearest ones
    // average the same way, unless there are more texels under a pixel
    // than samples, where mipmaps keep it from shimmering. Quick tiles
    // take one sample and smooth it
    let texels = shown.map_or(0.0, |shown| kept / shown.max(1e-3));
    // It never takes a smaller copy of a small one
    let whole = shown.is_some_and(|shown| shown > 0.0) && super::run::always_whole(img.original);
    let sampling = if aa && shown.is_some() {
        // One sample a pixel: the 16 nearest ones exact tiles take are
        // averaged here instead, over where the pixel falls on the image
        if texels <= 4.0 || whole {
            let mut to_device = *transform;
            to_device.post_scale((px, px), None);
            to_device.pre_concat(&local);
            if let (Some(effect), Some(back)) = (&kit.nearest[0], to_device.invert()) {
                return averaged(effect, &img.image, tile, cast, &local, &back, None);
            }
        }
        sampled(&img.image, FilterMode::Linear, MipmapMode::Linear)
    } else if texels > 4.0 && !whole && !(placed.is_some() && texels <= 8.0) {
        sampled(&img.image, FilterMode::Linear, MipmapMode::Linear)
    } else {
        // Each of the 16 samples Skia takes has one of the places Figma's
        // are at in it, but not in its middle. With 4 to 8 texels a pixel
        // Figma takes those of the copy half as big
        if let (Some(phase), true) = (placed, shown.is_some()) {
            let mut to_samples = *transform;
            to_samples.post_scale((px * SAMPLES, px * SAMPLES), None);
            to_samples.post_translate((-phase.0 * SAMPLES, -phase.1 * SAMPLES));
            to_samples.pre_concat(&local);
            let halved = texels > 4.0 && !whole;
            if let (Some(effect), Some(back)) = (&kit.placed[halved as usize], to_samples.invert()) {
                if !halved {
                    return averaged(effect, &img.image, tile, cast, &local, &back, Some(&to_samples));
                }
                // Twice its size, see `SMOOTHED`
                let child = img.image.to_shader((tile, tile), SamplingOptions::new(FilterMode::Linear, MipmapMode::None), &Matrix::scale((2.0, 2.0)))?;
                return averaged_of(effect, child, cast, &local, &back, Some(&to_samples));
            }
        }
        SamplingOptions::new(FilterMode::Nearest, MipmapMode::None)
    };
    let shader = img.image.to_shader((tile, tile), sampling, &local)?;
    Some(match cast {
        Some(cast) => shader.with_color_filter(cast),
        None => shader,
    })
}

/// `image`, placed by `local`, its texels as they are, taken by `effect` at 16
/// places in each pixel or 2 in each sample. `back` is from pixels to its texels
fn averaged(effect: &RuntimeEffect, image: &Image, tile: TileMode, cast: Option<skia_safe::ColorFilter>, local: &Matrix, back: &Matrix, shown: Option<&Matrix>) -> Option<Shader> {
    let child = image.to_shader((tile, tile), SamplingOptions::new(FilterMode::Nearest, MipmapMode::None), None)?;
    averaged_of(effect, child, cast, local, back, shown)
}

/// `averaged` of what `child` has of it
fn averaged_of(effect: &RuntimeEffect, mut child: Shader, cast: Option<skia_safe::ColorFilter>, local: &Matrix, back: &Matrix, shown: Option<&Matrix>) -> Option<Shader> {
    if let Some(cast) = cast {
        child = child.with_color_filter(cast);
    }
    // Column major
    let footprint = [back.scale_x(), back.skew_y(), back.skew_x(), back.scale_y()];
    let uniforms: Vec<u8> = footprint.iter().chain(&columns(shown)).flat_map(|v| v.to_le_bytes()).collect();
    effect.make_shader(Data::new_copy(&uniforms), &[child.into()], Some(local))
}

/// Texels a unit a pattern's `tile` is drawn into an image at, `scale` or
/// half of it, or None where that's too big
pub(super) fn tile_scale(tile: Rect, scale: f32) -> Option<f32> {
    const MOST: f32 = (1 << 20) as f32;
    [scale, scale / 2.0].into_iter().find(|s| (tile.width() * s).ceil() * (tile.height() * s).ceil() <= MOST)
}

/// A pattern's tile drawn into an image at `scale` texels a unit, and how
/// much wider and higher in texels it is than what repeats, which needn't be
/// whole texels. One with `images` in it is drawn where it's used, as they're
/// on the GPU, and one that's `slow` a band at a time on a few threads
pub(super) fn tile_image(picture: &skia_safe::Picture, tile: Rect, scale: f32, images: bool, slow: bool) -> Option<(Image, [f32; 2])> {
    let (across, down) = (tile.width() * scale, tile.height() * scale);
    // To the nearest, so there's none whose middle's past the tile, clear
    let (w, h) = (across.round().max(1.0), down.round().max(1.0));
    let gap = [w - across, h - down];
    if images {
        let image = skia_safe::images::deferred_from_picture(picture.clone(), (w as i32, h as i32), Some(&Matrix::scale((scale, scale))), None, skia_safe::images::BitDepth::U8, skia_safe::ColorSpace::new_srgb(), None)?;
        return Some((image, gap));
    }
    // As Vello's atlas takes them
    let info = skia_safe::ImageInfo::new((w as i32, h as i32), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let row = 4 * w as usize;
    // As many whatever it runs on, as where a band starts is in how what's
    // worked out in it rounds
    let bands = if slow { ((w * h / 2048.0) as usize).clamp(1, 8) } else { 1 };
    let mut texels = vec![0u8; row * h as usize];
    let high = (h as usize).div_ceil(bands);
    let draw = |(band, texels): (usize, &mut [u8])| {
        let info = info.with_dimensions((w as i32, (texels.len() / row) as i32));
        let mut surface = skia_safe::surfaces::wrap_pixels(&info, texels, row, None)?;
        let canvas = surface.canvas();
        canvas.translate((0.0, -((band * high) as f32)));
        canvas.scale((scale, scale));
        canvas.draw_picture(picture, None, None);
        Some(())
    };
    let mut parts = texels.chunks_mut(row * high).enumerate();
    std::thread::scope(|scope| {
        let first = parts.next();
        let others: Vec<_> = parts.map(|part| scope.spawn(|| draw(part))).collect();
        draw(first?)?;
        others.into_iter().try_for_each(|other| other.join().ok()?)
    })?;
    Some((skia_safe::images::raster_from_data(&info, Data::new_copy(&texels), row)?, gap))
}

/// A pattern's tile drawn into `image`, which `local` repeats over a node
/// drawn by `ctm` at `px` pixels a unit, `gap` as `tile_image` has it: each
/// pixel the average of the texels under it, smoothed into each other if
/// `smooth`. Every other row or column is `moved` by half of it, only then.
/// Without `aa` each pixel's drawn 4 times 4 times over. Seen through the
/// opacity in `cast`, it's its silhouette, each place in or not as Figma's are
#[allow(clippy::too_many_arguments)]
pub(super) fn pattern_shader(kit: &Kit, image: &Image, gap: [f32; 2], moved: [bool; 2], smooth: bool, local: &Matrix, ctm: &Matrix, px: f32, aa: bool, cast: Option<f32>) -> Option<Shader> {
    let mut to_device = *ctm;
    to_device.post_scale((px, px), None);
    to_device.pre_concat(local);
    let back = to_device.invert()?;
    let within = !aa as usize;
    let cast = cast.map(|opacity| cut_out(casts_from(opacity)));
    if to_device.has_perspective() {
        let effect = kit.seen(smooth, aa)?;
        let shown = Some(&to_device);
        return if smooth { smoothed(effect, image, TileMode::Repeat, cast, gap, moved, local, &back, shown) } else { averaged(effect, image, TileMode::Repeat, cast, local, &back, shown) };
    }
    if !smooth {
        return averaged(kit.nearest[within].as_ref()?, image, TileMode::Repeat, cast, local, &back, None);
    }
    smoothed(kit.smoothed[within].as_ref()?, image, TileMode::Repeat, cast, gap, moved, local, &back, None)
}

/// `image`, which `local` places, seen in perspective by `to_device`: each
/// pixel the average of the texels under it, smoothed into each other
pub(super) fn seen_shader(kit: &Kit, image: &Image, local: &Matrix, to_device: &Matrix) -> Option<Shader> {
    let shown = Matrix::concat(to_device, local);
    let effect = kit.seen(true, true)?;
    smoothed(effect, image, TileMode::Decal, None, [0.0; 2], [false; 2], local, &shown.invert()?, Some(&shown))
}

/// `shown` column by column, as shaders have it, or none of it
pub(super) fn columns(shown: Option<&Matrix>) -> Vec<f32> {
    let mut v = [0.0f32; 9];
    shown.map(|shown| shown.get_9(&mut v)).map_or(Vec::new(), |_| vec![v[0], v[3], v[6], v[1], v[4], v[7], v[2], v[5], v[8]])
}

/// `averaged` with each smoothed between its texels
#[allow(clippy::too_many_arguments)]
fn smoothed(effect: &RuntimeEffect, image: &Image, tile: TileMode, cast: Option<skia_safe::ColorFilter>, gap: [f32; 2], moved: [bool; 2], local: &Matrix, back: &Matrix, shown: Option<&Matrix>) -> Option<Shader> {
    // Column major
    let footprint = [back.scale_x(), back.skew_y(), back.skew_x(), back.scale_y()];
    let moved = moved.map(|moved| moved as u32 as f32);
    let tiled = [(tile == TileMode::Repeat) as u32 as f32];
    let linear = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
    let mut child = image.to_shader((tile, tile), linear, &Matrix::scale((2.0, 2.0)))?;
    if let Some(cast) = cast {
        child = child.with_color_filter(cast);
    }
    let uniforms: Vec<u8> = footprint.iter().chain(&[image.width() as f32, image.height() as f32]).chain(&gap).chain(&moved).chain(&tiled).chain(&columns(shown)).flat_map(|v| v.to_le_bytes()).collect();
    effect.make_shader(Data::new_copy(&uniforms), &[child.into()], Some(local))
}

/// What a node's custom effects drew, `image` covering `at`, drawn by `ctm`
/// at `px` pixels a unit. Figma's canvas averages 16 smoothed samples
/// over each pixel of it, with no mipmaps, so the pixel-wide patterns
/// effects draw blend rather than beat into coarser ones. Exact tiles
/// already take that many samples a pixel
pub(super) fn effect_shader(kit: &Kit, image: &Image, at: Rect, ctm: &Matrix, px: f32, aa: bool) -> Option<Shader> {
    let (iw, ih) = (image.width() as f32, image.height() as f32);
    let mut local = Matrix::translate((at.left, at.top));
    local.pre_scale((at.width() / iw, at.height() / ih), None);
    let mut to_device = *ctm;
    to_device.post_scale((px, px), None);
    to_device.pre_concat(&local);
    let device = to_device.scale_x().hypot(to_device.skew_y()).max(to_device.skew_x().hypot(to_device.scale_y()));
    let linear = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
    // Past 4 texels a pixel, 16 samples would shimmer, as they do in Figma
    if device < 0.25 {
        return image.to_shader((TileMode::Clamp, TileMode::Clamp), sampled(image, FilterMode::Linear, MipmapMode::Linear), &local);
    }
    if aa {
        if let (Some(effect), Some(back)) = (&kit.smoothed[0], to_device.invert()) {
            return smoothed(effect, image, TileMode::Clamp, None, [0.0; 2], [false; 2], &local, &back, None);
        }
    }
    image.to_shader((TileMode::Clamp, TileMode::Clamp), linear, &local)
}
