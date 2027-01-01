//! Where Figma's glass takes what it shows from: how far it bends what's
//! under it all over where it shows, worked out as vello_blur.rs's shader
//! does, so that only what's seen through it is drawn. Bent as far as it can
//! be every way, it'd be from far more than the view up close, as glass
//! bends by its own size, not the view's

use skia_safe::{AlphaType, Canvas, ColorType, ImageInfo};
use vello::kurbo::{Affine, Point, Rect, Vec2};

use super::vello_blur::GlassLook;

/// Pixels between the places it's worked out at, and the most of them each
/// way, across which what's between two is as much further as they're apart
const STEP: f64 = 12.0;
const STEPS: usize = 48;

/// Pixels a shape's height is blurred over here, whatever that is of the
/// view's, and how far off that leaves how far it bends, of the furthest
const REACH: f64 = 32.0;
const ROUGH: f64 = 0.03;

/// Most pixels each way a shape's height is worked out over
const MOST: f64 = 1024.0;

type V = [f32; 2];

fn length(v: V) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

fn unit(v: V) -> V {
    let square = v[0] * v[0] + v[1] * v[1];
    if square > 1e-10 { v.map(|c| c / square.sqrt()) } else { [0.0; 2] }
}

fn sign(v: f32) -> f32 {
    if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn to_box(p: V, half: V) -> f32 {
    let d = [p[0].abs() - half[0], p[1].abs() - half[1]];
    length(d.map(|d| d.max(0.0))) + d[0].max(d[1]).min(0.0)
}

/// See the shader's, the same with more words
fn to_smoothed(p: V, half: V, radius: f32, smoothing: f32) -> f32 {
    let least = half[0].min(half[1]);
    if radius <= 0.0 {
        return to_box(p, half);
    }
    let s = (smoothing - (radius * (1.0 + smoothing) - least).max(0.0) / radius).max(0.0);
    let r = radius.min(least);
    if s <= 0.00001 {
        return to_box(p, half.map(|half| half - r)) - r;
    }
    let inward = [half[0] - p[0].abs(), half[1] - p[1].abs()];
    let c = [inward[0].max(inward[1]), inward[0].min(inward[1])];
    let reach = (1.0 + s) * r;
    if c[0] >= reach {
        return -c[1];
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    let turn = 0.5 * quarter * s;
    let out = c.map(|c| c - r);
    if -(out[0] + out[1]) * std::f32::consts::FRAC_1_SQRT_2 >= length(out) * (0.5 * quarter * (1.0 - s)).cos() {
        return length(out) - r;
    }
    let x = r * (0.5 * turn).tan() * turn.cos();
    let y = x * turn.tan();
    let third = (reach - (0.5 * quarter * (1.0 - s)).sin() * r * std::f32::consts::SQRT_2 - x - y) / 3.0;
    let points = [[reach, 0.0], [reach - 2.0 * third, 0.0], [reach - 3.0 * third, 0.0], [reach - 3.0 * third - x, y]];
    let k = |i: usize| {
        let [p0, p1, p2, p3] = points.map(|p| p[i]);
        [p3 - 3.0 * p2 + 3.0 * p1 - p0, 3.0 * (p2 - 2.0 * p1 + p0), 3.0 * (p1 - p0), p0 - c[i]]
    };
    let k = [k(0), k(1)];
    let mut nearest = f32::MAX;
    for start in [0.0, 0.5, 1.0] {
        let mut t: f32 = start;
        let to = |t: f32| k.map(|[a, b, c, d]| ((a * t + b) * t + c) * t + d);
        for _ in 0..3 {
            let (to, along) = (to(t), k.map(|[a, b, c, _]| (3.0 * a * t + 2.0 * b) * t + c));
            t = (t - (to[0] * along[0] + to[1] * along[1]) / (along[0] * along[0] + along[1] * along[1]).max(1e-9)).clamp(0.0, 1.0);
        }
        nearest = nearest.min(length(to(t)));
    }
    -nearest
}

fn to_uneven(p: V, half: V, radii: [f32; 4], smoothings: [f32; 4]) -> f32 {
    let all = half.map(|half| 2.0 * half);
    let corners = [[half[0] + p[0], half[1] + p[1]], [half[0] - p[0], half[1] + p[1]], [half[0] - p[0], half[1] - p[1]], [half[0] + p[0], half[1] - p[1]]];
    (0..4).fold(to_box(p, half), |d, i| d.max(to_smoothed(corners[i], all, radii[i], smoothings[i])))
}

/// How high a shape of glass is around where it shows
pub struct High {
    heights: Vec<f32>,
    width: usize,
    height: usize,
    /// From the layer to its pixels
    to: Affine,
}

impl High {
    /// That of the shape `draw` draws, in the space `to_shown` takes to the
    /// view's pixels, around `shown` of them. `to_layer` takes those to the
    /// layer's space. None where it's too much to work out
    pub fn of(look: &GlassLook, shown: Rect, to_layer: Affine, to_shown: Affine, draw: impl FnOnce(&Canvas)) -> Option<High> {
        High::blurred(look, shown, to_layer, to_shown, REACH, draw)
    }

    /// `of`, blurred over `over` of its pixels
    fn blurred(look: &GlassLook, shown: Rect, to_layer: Affine, to_shown: Affine, over: f64, draw: impl FnOnce(&Canvas)) -> Option<High> {
        let stretch = to_layer.inverse().determinant().abs().sqrt();
        let reach = look.distance as f64 * 0.5 * stretch;
        let scale = over / reach.max(1e-6);
        let around = shown.inflate(1.25 * reach + 2.0 * look.slope_step() as f64 * stretch, 1.25 * reach + 2.0 * look.slope_step() as f64 * stretch);
        let (width, height) = ((around.width() * scale).ceil(), (around.height() * scale).ceil());
        if !(scale.is_finite() && width >= 1.0 && height >= 1.0 && width <= MOST * (over / REACH) && height <= MOST * (over / REACH)) {
            return None;
        }
        let (width, height) = (width as usize, height as usize);
        let from_shown = Affine::scale(scale) * Affine::translate((-around.x0, -around.y0));
        let info = ImageInfo::new((width as i32, height as i32), ColorType::Alpha8, AlphaType::Premul, None);
        let mut surface = skia_safe::surfaces::raster(&info, None, None)?;
        let canvas = surface.canvas();
        let c = (from_shown * to_shown).as_coeffs().map(|c| c as f32);
        canvas.concat(&skia_safe::Matrix::new_all(c[0], c[2], c[4], c[1], c[3], c[5], 0.0, 0.0, 1.0));
        draw(canvas);
        let mut alphas = vec![0u8; width * height];
        if !surface.read_pixels(&info, &mut alphas, width, (0, 0)) {
            return None;
        }
        let across: Vec<f32> = alphas.iter().map(|alpha| *alpha as f32 / 255.0).collect();
        let down = tent(&across, width, height, over as usize);
        Some(High { heights: tent(&down, height, width, over as usize), width, height, to: from_shown * to_layer.inverse() })
    }

    fn at(&self, p: Point) -> f32 {
        let p = self.to * p;
        let (x, y) = (p.x - 0.5, p.y - 0.5);
        let load = |x: f64, y: f64| if x < 0.0 || y < 0.0 || x >= self.width as f64 || y >= self.height as f64 { 0.0 } else { self.heights[y as usize * self.width + x as usize] };
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = ((x - x0) as f32, (y - y0) as f32);
        mix(mix(load(x0, y0), load(x0 + 1.0, y0), fx), mix(load(x0, y0 + 1.0), load(x0 + 1.0, y0 + 1.0), fx), fy)
    }
}

/// Rows of `width` blurred over `reach`, turned so they're columns
fn tent(from: &[f32], width: usize, height: usize, reach: usize) -> Vec<f32> {
    let mut out = vec![0.0; width * height];
    // A tent is two boxes as wide, one after the other, each a sum running
    // along the row, here with nothing around it
    let mut row = vec![0.0f32; width + 3 * reach];
    let mut once = vec![0.0f32; width + 3 * reach];
    let share = 1.0 / (reach * reach) as f32;
    for (y, from) in from.chunks_exact(width).enumerate() {
        row[reach..][..width].copy_from_slice(from);
        let mut sum = 0.0;
        for ((once, come), gone) in once[reach..].iter_mut().zip(&row[reach..]).zip(&row) {
            sum += come - gone;
            *once = sum;
        }
        let mut sum: f32 = once[reach..2 * reach - 1].iter().sum();
        for (x, (come, gone)) in once[2 * reach - 1..].iter().zip(&once[reach - 1..]).take(width).enumerate() {
            sum += come - gone;
            out[x * height + y] = sum * share;
        }
    }
    out
}

/// How far glass bends what's under it at `p` from its layer's middle, in
/// its units, as the shader's `bend`
fn push(look: &GlassLook, p: V, high: Option<&High>) -> V {
    let most = 0.999 * look.distance;
    if let Some(high) = high {
        let step = look.slope_step();
        let at = |x: f32, y: f32| high.at(Point::new((p[0] + look.half_size[0] + x) as f64, (p[1] + look.half_size[1] + y) as f64));
        let slope = [at(step, 0.0) - at(-step, 0.0), at(0.0, step) - at(0.0, -step)].map(|rise| rise / (2.0 * step));
        let (up, middle) = (unit(slope), unit(p));
        let lean = std::array::from_fn::<f32, 2, _>(|i| mix(up[i], -middle[i], look.splay) * length(slope) * (look.distance - 1.0) * 0.5);
        return lean.map(|lean| (sign(lean) * lean.abs().powf(1.4) * look.intensity * look.distance).clamp(-most, most));
    }
    let even = look.even();
    let d = if even { to_smoothed(p, look.half_size, look.radii[0], look.smoothings[0]) } else { to_uneven(p, look.half_size, look.radii, look.smoothings) };
    if d <= -look.distance - look.bevel {
        return [0.0; 2];
    }
    let along = |low: f32, high: f32| ((d - low) / (high - low).max(0.00001)).clamp(0.0, 1.0);
    let deep = along(-look.distance - look.bevel, -look.bevel).powf(3.5) * look.distance * look.intensity;
    let rim = along(-look.bevel - 0.0001, -0.3 * look.bevel);
    let radii = look.radii.map(|radius| radius.max(look.bevel).max(look.distance));
    let wide = if even {
        let r = look.half_size[0].min(look.half_size[1]).min(radii[0]);
        let d = [0, 1].map(|i| p[i].abs() - (look.half_size[i] - r));
        if d[0].max(d[1]) <= if look.bevel >= radii[0] { -look.bevel } else { 0.0 } {
            [0.0; 2]
        } else {
            let least = d[0].min(d[1]).min(0.0);
            let way = unit(d.map(|d| d - least));
            [way[0] * sign(p[0]), way[1] * sign(p[1])]
        }
    } else {
        let to = |x: f32, y: f32| to_uneven([p[0] + x, p[1] + y], look.half_size, radii, [0.0; 4]);
        let at = to(0.0, 0.0);
        [to(0.1, 0.0) - at, to(0.0, 0.1) - at].map(|rise| rise / 0.1)
    };
    let (middle, by) = (unit(p), mix(deep.clamp(-most, most), 0.2 * look.intensity * most, rim));
    std::array::from_fn(|i| -mix(wide[i], middle[i], look.splay) * by)
}

/// How far past both `a` and `b` one no longer gets, turning from either to
/// the other
fn around(a: Vec2, b: Vec2) -> f64 {
    let (long, most) = (a.hypot() * b.hypot(), a.hypot().max(b.hypot()));
    if long <= 0.0 {
        return 0.0;
    }
    let turn = (a.dot(b) / long).clamp(-1.0, 1.0);
    if turn <= 0.0 { most } else { most * (1.0 - ((1.0 + turn) / 2.0).sqrt()) }
}

/// What's seen through glass where it shows in `shown`, in the view's
/// pixels, which `to_layer` takes to the layer's space
pub fn seen(look: &GlassLook, shown: Rect, to_layer: Affine, high: Option<&High>) -> Rect {
    let steps = |size: f64| ((size / STEP).ceil() as usize).clamp(1, STEPS);
    let (across, down) = (steps(shown.width()), steps(shown.height()));
    let step = Vec2::new(shown.width() / across as f64, shown.height() / down as f64);
    let c = to_layer.inverse().as_coeffs();
    // Its colors are apart by as much as it's bent, the shader's six steps
    // each way, and a shape's edge is bent a fifth as far
    let apart = look.dispersion as f64 * (6.0 / 7.0);
    let (least, most) = ((1.0 - apart) * if high.is_some() { 0.2 } else { 1.0 }, 1.0 + apart);
    let mut seen: Option<Rect> = None;
    let mut before: Vec<Vec2> = vec![Vec2::ZERO; across + 1];
    let (mut off, mut furthest) = (0.0f64, 0.0f64);
    for y in 0..=down {
        let mut last = Vec2::ZERO;
        for x in 0..=across {
            let here = shown.origin() + Vec2::new(step.x * x as f64, step.y * y as f64);
            let p = to_layer * here;
            let by = push(look, [p.x as f32 - look.half_size[0], p.y as f32 - look.half_size[1]], high).map(|v| v as f64);
            let by = Vec2::new(c[0] * by[0] + c[2] * by[1], c[1] * by[0] + c[3] * by[1]);
            for (other, there) in [(last, x > 0), (before[x], y > 0)] {
                if there {
                    off = off.max(around(by, other));
                }
            }
            (last, before[x]) = (by, by);
            furthest = furthest.max(by.hypot());
            for by in [by * least, by * most] {
                let there = Rect::from_points(here + by, here + by);
                seen = Some(seen.map_or(there, |seen| seen.union(there)));
            }
        }
    }
    let stretch = c[0].hypot(c[1]).max(c[2].hypot(c[3]));
    // Between those places it's bent further only as steeply as a shape's
    // height is, or a box's edge by the shader's power of 3.5, the less the
    // less it's bent, from the nearest of them further in
    let steep = match high {
        Some(_) => 5.6 / 2.0,
        None => {
            let distance = look.distance as f64 * stretch;
            let bent = (furthest / (distance * look.intensity.abs() as f64).max(1e-6)).min(1.0);
            3.5 * (bent.powf(1.0 / 3.5) + step.hypot() / distance.max(1e-6)).min(1.0).powf(2.5)
        }
    };
    let between = off + steep * look.intensity.abs() as f64 * step.hypot();
    let rough = if high.is_some() { ROUGH * look.distance as f64 * stretch } else { 0.0 };
    let past = ((between + rough) * most).ceil() + 1.0;
    seen.unwrap_or(shown).inflate(past, past)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> GlassLook {
        GlassLook { half_size: [300.0, 200.0], radii: [40.0; 4], smoothings: [0.6; 4], light: [1.0, 0.0], strength: 1.0, splay: 0.0, distance: 100.0, intensity: 1.0, bevel: 2.0, dispersion: 1.0 }
    }

    #[test]
    fn sees_a_little_more_than_shows_up_close() {
        // The left edge's middle, up close, where it's bent straight in
        let zoom = 32.0;
        let to_layer = Affine::translate((2.0, 190.0)) * Affine::scale(1.0 / zoom);
        let shown = Rect::new(0.0, 0.0, 640.0, 480.0);
        let seen = seen(&look(), shown, to_layer, None);
        assert!(seen.y0 > -200.0 && seen.y1 < 680.0, "{seen:?}");
        assert!(seen.x1 > 100.0 * zoom && seen.width() < 220.0 * zoom, "{seen:?}");
    }

    #[test]
    fn its_middle_shows_whats_under_it() {
        let to_layer = Affine::translate((290.0, 190.0)) * Affine::scale(1.0 / 32.0);
        let shown = Rect::new(0.0, 0.0, 640.0, 480.0);
        let seen = seen(&look(), shown, to_layer, None);
        assert!(seen.contains_rect(shown) && seen.width() < 1000.0 && seen.height() < 800.0, "{seen:?}");
    }

    /// Whether all of `shown` samples within `seen`, at `most` places
    fn holds(look: &GlassLook, shown: Rect, to_layer: Affine, high: Option<&High>, seen: Rect, what: &str) {
        let c = to_layer.inverse().as_coeffs();
        let apart = look.dispersion as f64 * (6.0 / 7.0);
        for i in 0..2000 {
            let at = |step: f64| (i as f64 * step + 0.5).fract();
            let here = shown.origin() + Vec2::new(at(0.7548776662466927) * shown.width(), at(0.5698402909980532) * shown.height());
            let p = to_layer * here;
            let by = push(look, [p.x as f32 - look.half_size[0], p.y as f32 - look.half_size[1]], high).map(|v| v as f64);
            for by in [1.0 - apart, 1.0 + apart].map(|times| Vec2::new(c[0] * by[0] + c[2] * by[1], c[1] * by[0] + c[3] * by[1]) * times) {
                assert!(seen.contains(here + by), "{what}: {here:?} shows {:?}, past {seen:?}", here + by);
            }
        }
    }

    /// Glass of every kind, zoomed in on all over
    fn looks() -> impl Iterator<Item = (GlassLook, Rect, Affine, String)> {
        (0..700).map(|i| {
            let at = |step: f64| (i as f64 * step + 0.5).fract();
            let half_size = [20.0 + 280.0 * at(0.618034) as f32, 10.0 + 200.0 * at(0.414214) as f32];
            let least = half_size[0].min(half_size[1]);
            let radius = [0.0, 0.2, 0.6, 1.0][i % 4] * least;
            let radii = if i % 3 == 0 { [radius, 0.0, least * 0.5, radius] } else { [radius; 4] };
            let look = GlassLook {
                half_size,
                radii,
                smoothings: [[0.0, 0.6, 1.0][i / 4 % 3]; 4],
                splay: [0.0, 0.5, 1.0][i / 2 % 3],
                distance: [8.0, 30.0, 100.0][i / 5 % 3],
                intensity: [0.3, 1.0, -0.6][i / 7 % 3],
                bevel: [1.0, 2.0][i / 3 % 2],
                dispersion: [0.0, 0.4, 1.0][i / 11 % 3],
                ..look()
            };
            let zoom = [2.0, 9.3, 41.0, 200.0][i / 13 % 4];
            // Mostly where it bends most
            let edge = |at: f64| if i % 5 < 3 { if at > 0.5 { 1.0 - 2.0 * (1.0 - at).powi(2) } else { 2.0 * at * at } } else { at };
            let middle = Vec2::new(edge(at(0.7548777)) * 2.0 * half_size[0] as f64, at(0.5698403) * 2.0 * half_size[1] as f64);
            let to_layer = Affine::translate(middle) * Affine::rotate([0.0, 0.3][i / 17 % 2]) * Affine::scale(1.0 / zoom) * Affine::translate((-256.0, -256.0));
            let shown = to_layer.inverse().transform_rect_bbox(Rect::new(0.0, 0.0, 2.0 * half_size[0] as f64, 2.0 * half_size[1] as f64)).intersect(Rect::new(0.0, 0.0, 512.0, 512.0));
            (look, shown, to_layer, format!("{i} at {middle:?} zoomed {zoom}"))
        }).filter(|(_, shown, ..)| shown.width() > 0.0 && shown.height() > 0.0)
    }

    #[test]
    fn a_box_shows_nothing_past_whats_seen() {
        for (look, shown, to_layer, what) in looks() {
            holds(&look, shown, to_layer, None, seen(&look, shown, to_layer, None), &what);
        }
    }

    /// Bent as its height worked out finer bends it, a letter's outline
    #[test]
    fn a_shape_shows_nothing_past_whats_seen() {
        let mut tested = 0;
        for (look, shown, to_layer, what) in looks() {
            let [w, h] = look.half_size.map(|half| 2.0 * half);
            let letter = |canvas: &Canvas| {
                let mut path = skia_safe::PathBuilder::new();
                path.move_to((0.0, h)).line_to((0.4 * w, 0.0)).line_to((0.6 * w, 0.0)).line_to((w, h)).line_to((0.75 * w, h)).cubic_to((0.7 * w, 0.6 * h), (0.3 * w, 0.6 * h), (0.25 * w, h)).close();
                canvas.draw_path(&path.detach(), skia_safe::Paint::default().set_anti_alias(true));
            };
            let to_shown = to_layer.inverse();
            let of = |reach: f64| High::blurred(&look, shown, to_layer, to_shown, reach, letter);
            if let (Some(high), Some(finer)) = (of(REACH), of(3.0 * REACH)) {
                holds(&look, shown, to_layer, Some(&finer), seen(&look, shown, to_layer, Some(&high)), &what);
                tested += 1;
            }
        }
        assert!(tested > 350, "only {tested}");
    }

    #[test]
    fn a_shape_is_as_high_as_its_drawn_blurred() {
        let look = look();
        // Half of it covered, level a reach in from the edge and halfway up
        // on it
        let shown = Rect::new(0.0, 0.0, 400.0, 400.0);
        let high = High::of(&look, shown, Affine::IDENTITY, Affine::IDENTITY, |canvas| {
            canvas.draw_rect(skia_safe::Rect::from_ltrb(200.0, -1e4, 1e4, 1e4), &skia_safe::Paint::default());
        })
        .unwrap();
        for (x, at) in [(120.0, 0.0), (200.0, 0.5), (225.0, 0.875), (280.0, 1.0)] {
            assert!((high.at(Point::new(x, 200.0)) - at).abs() < 0.02, "{} at {x}", high.at(Point::new(x, 200.0)));
        }
        // Bent up its slope, furthest at the edge
        let push = push(&look, [200.0 - 300.0, 0.0], Some(&high));
        assert!(push[0] > 80.0 && push[1].abs() < 1.0, "{push:?}");
    }
}
