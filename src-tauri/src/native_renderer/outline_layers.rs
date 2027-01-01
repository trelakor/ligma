//! What outline mode draws: a page's layers, as `outlines.js` reads them from
//! Figma's own list of them
//!
//! A tab's are kept from when they first come, each with where it is in its
//! parent, so that one that moves or is hidden is all that comes again, with
//! whatever's in it following here. What's drawn of them is worked out anew
//! as they change, in parts of some thousand points. Those with nothing
//! changed in them stay as they are, on the GPU too
//!
//! Strokes' outlines are made here too, as the page would take longer to give
//! Figma's than all else, and only once they'd show. Only those that aren't
//! the same all along, with dashes or brushes, are Figma's own

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use skia_safe::{Matrix, Paint, PaintCap, PaintJoin, PaintStyle, Path, PathBuilder, PathFillType, PathOp, PathVerb};

use super::outlines::{narrowest, Chunk, Line, Shown, CURVE, LINE};
use super::render::View;

/// What a layer's row says of it, as in outlines.js
const BOX: u32 = 1;
const NETWORK: u32 = 2;
const PATH: u32 = 3;
const KIND: u32 = 15;
pub const HIDDEN: u32 = 1 << 4;
/// A component, a set of those or an instance
pub const COMPONENT: u32 = 1 << 5;
pub const MASK: u32 = 1 << 6;
pub const BOOLEAN: u32 = 1 << 7;
pub const GROUP: u32 = 1 << 8;
/// Has a stroke, whose outline may be yet to come
const STROKE: u32 = 1 << 9;
/// Has what another layer has in it, as big as itself. Figma doesn't make
/// what's in hidden instances, but draws the outlines
const LIKE: u32 = 1 << 10;
const GONE: u32 = 1 << 11;
/// Of how a stroke goes, with its ends in the two bits between them and its
/// corners in the two after: whether it's outside the layer or inside, and
/// whether it comes as Figma has it
const OUTSIDE: u32 = 1;
const INSIDE: u32 = 1 << 8;
const FIGMAS: u32 = 1 << 5;
/// What a vector fills comes with it, as its points may not go around that
const FILL: u32 = 1 << 6;
/// Its stroke goes around that, as its corners are rounded
const ROUNDED: u32 = 1 << 7;

/// The colors of outlines, by where they are in `COLORS`
const PLAIN: u32 = 0;
const PURPLE: u32 = 1;
const GREEN: u32 = 2;
const GREY: u32 = 3;
/// Red in the lowest byte
pub const COLORS: [u32; 4] = [0xe5ff_ffff, 0xfff5_388a, 0xff97_d77c, 0xff45_3f4f];

/// As many points as a part has before it ends with the next layer that may
/// end one, and at most. 12 bytes each, and memory on the GPU comes in 64 KB
const LEAST: usize = 3800;
const MOST: usize = 5400;
/// One in so many layers may end a part, and always the same ones, so that
/// one that's new or gone only changes the part it's in
const ENDS: u32 = 8;
/// How deep layers can be in each other
const DEEPEST: usize = 512;
/// How long strokes' outlines are made for at once
const STROKES: Duration = Duration::from_millis(15);

/// Some layers' rows as the page sends them at once, by their numbers, none
/// for those that are gone
pub struct Rows {
    begun: u32,
    nth: u32,
    layers: Vec<(usize, Option<Layer>)>,
}

#[derive(Default)]
struct Layer {
    bits: u32,
    /// From its own units to its parent's, by rows
    to: [f32; 6],
    size: [f32; 2],
    line: Option<Arc<Line>>,
    stroke: Option<Stroke>,
    inside: Box<[u32]>,
    like: u32,
    /// Another each time its outlines are
    stamp: u64,
}

/// A layer's own stroke
struct Stroke {
    /// How far from the layer's outline
    reach: f32,
    /// Its outline, once it's been had
    line: Option<Arc<Line>>,
    /// What to make that with, or Figma's asked for it
    pen: Option<Pen>,
    /// What a vector fills, and whether the stroke goes around that
    inside: Option<Arc<Line>>,
    rounded: bool,
}

impl Stroke {
    fn outline(&self, line: Option<&Line>, size: [f32; 2]) -> Option<Line> {
        let pen = self.pen.as_ref()?;
        match (line, self.inside.as_deref()) {
            (_, Some(inside)) if self.rounded && inside.points().next().is_some() => stroked(inside, pen, None),
            (Some(line), inside) => stroked(line, pen, inside),
            (None, _) => stroked(&boxed(size), pen, None),
        }
    }
}

/// Where a layer's drawn from and how, by those it's in
#[derive(Clone, Copy)]
struct Above {
    to: [f64; 6],
    hidden: bool,
    component: bool,
    masked: bool,
    boolean: bool,
}

/// An outline to draw
struct Item<'a> {
    id: u32,
    line: Drawn<'a>,
    to: [f64; 6],
    color: u32,
    /// The reach of the stroke it's of, or 0
    width: f32,
    stamp: u64,
}

enum Drawn<'a> {
    Box([f32; 2]),
    Line(&'a Line),
}

impl Drawn<'_> {
    fn points(&self) -> usize {
        match self {
            Drawn::Box(_) => 5,
            Drawn::Line(line) => line.len(),
        }
    }
}

/// A page's layers, and what's drawn of them
#[derive(Default)]
pub struct Layers {
    layers: Vec<Option<Layer>>,
    /// When the page began to send them, and which comes next. It begins over
    /// for another of the file's pages
    begun: Option<u32>,
    next: u32,
    /// Those that came before ones they go after
    early: BTreeMap<u32, Rows>,
    stamps: u64,
    changed: bool,
    shown: Option<Shown>,
    /// When that was last worked out, and how long it took
    made: Option<(Instant, Duration)>,
    chunks: HashMap<u64, Arc<Chunk>>,
    /// Layers with strokes whose outlines haven't come: which, where they are
    /// on the canvas, and how far they reach, and those asked for
    bare: Vec<Bare>,
    asked: HashSet<u32>,
    /// Those to ask for next, and the view they're for
    asks: Vec<u32>,
    view: Option<View>,
}

type Bare = (u32, [f32; 4], f32);

/// Reads what the page sends, numbers of 4 bytes
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> Result<u32, String> {
        let (word, rest) = self.0.split_first_chunk().ok_or("they end too soon")?;
        self.0 = rest;
        Ok(u32::from_le_bytes(*word))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// So many bytes, and up to three more to the next number
    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let len = self.u32()? as usize;
        let (bytes, rest) = self.0.split_at_checked(len.next_multiple_of(4)).ok_or("they end too soon")?;
        self.0 = rest;
        Ok(&bytes[..len])
    }
}

/// A vector's outline, from its points and what's between them as Figma keeps
/// them, `by` as big
fn network(bytes: &[u8], by: [f32; 2]) -> Result<Line, String> {
    let mut read = Reader(bytes);
    let (vertices, segments, _) = (read.u32()? as usize, read.u32()? as usize, read.u32()?);
    let left = read.0.len();
    if vertices.checked_mul(12).zip(segments.checked_mul(28)).and_then(|(a, b)| a.checked_add(b)).is_none_or(|all| all > left) {
        return Err("a vector has less than it says".into());
    }
    let mut at = Vec::with_capacity(vertices);
    for _ in 0..vertices {
        read.u32()?;
        at.push([read.f32()?, read.f32()?]);
    }
    let mut line = Line::default();
    let mut last = None;
    for _ in 0..segments {
        read.u32()?;
        let (from, leaving) = (read.u32()?, [read.f32()?, read.f32()?]);
        let (to, coming) = (read.u32()?, [read.f32()?, read.f32()?]);
        let Some((a, b)) = at.get(from as usize).zip(at.get(to as usize)) else { continue };
        let scaled = |[x, y]: [f32; 2], [dx, dy]: [f32; 2]| [(x + dx) * by[0], (y + dy) * by[1]];
        if last != Some(from) {
            line.start(scaled(*a, [0.0; 2]));
        }
        last = Some(to);
        let end = scaled(*b, [0.0; 2]);
        if (leaving, coming) == ([0.0; 2], [0.0; 2]) {
            line.line(end);
        } else {
            line.curve(scaled(*a, leaving), scaled(*b, coming), end);
        }
    }
    line.fit();
    Ok(line)
}

/// The next letter or number of a path, which texts' have with nothing between
/// them
fn word<'a>(left: &mut &'a [u8]) -> Option<&'a [u8]> {
    let start = left.iter().position(|byte| !matches!(byte, b' ' | b',' | b'\n'))?;
    let bytes = &left[start..];
    let part = |at: usize| match bytes[at] {
        b'0'..=b'9' | b'.' | b'e' | b'E' => true,
        b'-' | b'+' => at == 0 || matches!(bytes[at - 1], b'e' | b'E'),
        _ => false,
    };
    let end = (0..bytes.len()).find(|&at| !part(at)).unwrap_or(bytes.len()).max(1);
    let (word, rest) = bytes.split_at(end);
    *left = rest;
    Some(word)
}

/// An outline from paths as SVG has them, with what Figma writes of it: M, L,
/// C, Q and Z, all from the corner
fn path(bytes: &[u8]) -> Result<Line, String> {
    let mut line = Line::default();
    let mut left = bytes;
    let mut from = [0f32; 2];
    let mut at = [0f32; 2];
    while let Some(letter) = word(&mut left) {
        let mut point = || -> Result<[f32; 2], String> {
            let mut number = || word(&mut left).and_then(|word| std::str::from_utf8(word).ok()?.parse::<f32>().ok()).filter(|n| n.is_finite()).ok_or("a path isn't all numbers");
            Ok([number()?, number()?])
        };
        match letter {
            b"M" => {
                at = point()?;
                from = at;
                line.start(at);
            }
            b"L" => {
                at = point()?;
                line.line(at);
            }
            b"C" => {
                let (a, b) = (point()?, point()?);
                at = point()?;
                line.curve(a, b, at);
            }
            b"Q" => {
                let (by, to) = (point()?, point()?);
                quad(&mut line, at, by, to);
                at = to;
            }
            b"Z" => {
                if at != from {
                    line.line(from);
                }
                at = from;
            }
            _ => return Err("a path has more than lines and curves".into()),
        }
    }
    line.fit();
    Ok(line)
}

/// A stroke's outline, of what Figma has it as: pieces over each other for its
/// sides and corners, without what it has none of. None where Skia can't
fn merged(pieces: &Line, side: Side, fill: &Line) -> Option<Line> {
    sided(filled(pieces), side, &filled(fill)).map(|path| outline(&path))
}

/// What of a stroke is on its side of what its layer fills. One that fills
/// nothing has it on both
fn sided(stroke: Path, side: Side, fill: &Path) -> Option<Path> {
    match side {
        Side::Outside if !fill.is_empty() => stroke.simplify()?.op(fill, PathOp::Difference),
        Side::Inside if !fill.is_empty() => stroke.simplify()?.op(fill, PathOp::Intersect),
        _ => stroke.simplify(),
    }
}

/// Where a stroke goes of its layer's outline
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Both,
    Outside,
    Inside,
}

impl Side {
    fn of(how: u32) -> Self {
        match how {
            _ if how & OUTSIDE != 0 => Side::Outside,
            _ if how & INSIDE != 0 => Side::Inside,
            _ => Side::Both,
        }
    }
}

/// How a layer's stroke is drawn, where it's as wide all along. One on one
/// side is as wide on the other, which doesn't show
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pen {
    width: f32,
    miter: f32,
    cap: PaintCap,
    join: PaintJoin,
    side: Side,
}

impl Pen {
    /// One that goes `reach` from the outline
    fn new(reach: f32, how: u32, miter: f32) -> Self {
        Pen {
            width: reach * 2.0,
            miter,
            cap: [PaintCap::Butt, PaintCap::Round, PaintCap::Square][(how >> 1 & 3).min(2) as usize],
            join: [PaintJoin::Miter, PaintJoin::Round, PaintJoin::Bevel][(how >> 3 & 3).min(2) as usize],
            side: Side::of(how),
        }
    }
}

fn boxed([w, h]: [f32; 2]) -> Line {
    let mut line = Line::default();
    line.start([0.0; 2]);
    for to in [[w, 0.0], [w, h], [0.0, h], [0.0; 2]] {
        line.line(to);
    }
    line
}

/// The outline of `line`'s stroke, as Figma makes it, of a layer that fills
/// `inside`, or what the line goes around. None where Skia can't
fn stroked(line: &Line, pen: &Pen, inside: Option<&Line>) -> Option<Line> {
    let along = joined(line);
    let fill = inside.map(filled);
    let fill = fill.as_ref().unwrap_or(&along);
    // An open line has no sides, so it's half as far on both
    let width = if pen.side != Side::Both && fill.is_empty() { pen.width / 2.0 } else { pen.width };
    let mut paint = Paint::default();
    paint.set_style(PaintStyle::Stroke).set_stroke_cap(pen.cap).set_stroke_join(pen.join).set_stroke_miter(pen.miter);
    paint.set_stroke_width(width);
    // Curves as near as they'd be for one a hundred pixels big
    let size = along.bounds().width().max(along.bounds().height()).max(width);
    let scale = (400.0 / size.max(1e-3)).clamp(1.0, 64.0);
    let mut wide = PathBuilder::new();
    if !skia_safe::path_utils::fill_path_with_paint(&along, &paint, &mut wide, None, Matrix::scale((scale, scale))) {
        return None;
    }
    sided(wide.detach(), pen.side, fill).map(|path| outline(&path))
}

/// `line` with its parts that meet end to end as one, closed where that ends
/// where it began. A vector's come in any order and either way around
fn joined(line: &Line) -> Path {
    type End = [u32; 2];
    let end = |[x, y]: [f32; 2]| -> End { [(x + 0.0).to_bits(), (y + 0.0).to_bits()] };
    // Each part's points, and how each goes on. A curve takes the three after
    let mut parts: Vec<Vec<([f32; 2], u32)>> = Vec::new();
    let mut taken = 0;
    for (at, goes) in line.points() {
        match parts.last_mut().filter(|part| taken > 0 || part.last().is_some_and(|(_, goes)| *goes != 0)) {
            Some(part) => part.push((at, goes)),
            None => parts.push(vec![(at, goes)]),
        }
        taken = if goes == CURVE { 3 } else { i32::max(taken - 1, 0) };
    }
    let mut ends: HashMap<End, Vec<usize>> = HashMap::new();
    for (i, part) in parts.iter().enumerate() {
        let (a, b) = (end(part[0].0), end(part[part.len() - 1].0));
        if a != b {
            ends.entry(a).or_default().push(i);
            ends.entry(b).or_default().push(i);
        }
    }
    let turned = |part: &[([f32; 2], u32)]| -> Vec<([f32; 2], u32)> {
        // How each point goes on is how the one after it came
        let mut out = Vec::with_capacity(part.len());
        let mut i = part.len() - 1;
        while i > 0 {
            if i >= 3 && part[i - 3].1 == CURVE {
                out.extend([(part[i].0, CURVE), (part[i - 1].0, 0), (part[i - 2].0, 0)]);
                i -= 3;
            } else {
                out.push((part[i].0, LINE));
                i -= 1;
            }
        }
        out.push((part[0].0, 0));
        out
    };
    let mut path = PathBuilder::new();
    let mut done = vec![false; parts.len()];
    for first in 0..parts.len() {
        if std::mem::replace(&mut done[first], true) {
            continue;
        }
        let mut all = parts[first].clone();
        // On from its end, then from its start, where just one other goes on
        for _ in 0..2 {
            while end(all[0].0) != end(all[all.len() - 1].0) {
                let at = end(all[all.len() - 1].0);
                let Some(&next) = ends.get(&at).filter(|meet| meet.len() == 2).and_then(|meet| meet.iter().find(|&&part| !done[part])) else { break };
                done[next] = true;
                let more = if end(parts[next][0].0) == at { parts[next].clone() } else { turned(&parts[next]) };
                all.pop();
                all.extend(more);
            }
            if end(all[0].0) == end(all[all.len() - 1].0) {
                break;
            }
            all = turned(&all);
        }
        let point = |i: usize| skia_safe::Point::from((all[i].0[0], all[i].0[1]));
        path.move_to(point(0));
        let mut i = 0;
        while i + 1 < all.len() {
            if all[i].1 == CURVE && i + 3 < all.len() {
                path.cubic_to(point(i + 1), point(i + 2), point(i + 3));
                i += 3;
            } else {
                path.line_to(point(i + 1));
                i += 1;
            }
        }
        if all.len() > 2 && end(all[0].0) == end(all[all.len() - 1].0) {
            path.close();
        }
    }
    path.set_fill_type(PathFillType::Winding);
    path.detach()
}

fn filled(line: &Line) -> Path {
    let mut path = PathBuilder::new();
    let mut points = line.points();
    let mut begun = false;
    while let Some((at, goes)) = points.next() {
        if !begun {
            path.move_to((at[0], at[1]));
        }
        begun = goes != 0;
        // The next is where this goes to, and how it goes on from there
        let mut ahead = points.clone().map(|(at, _)| skia_safe::Point::from((at[0], at[1])));
        match goes {
            LINE => {
                let Some(to) = ahead.next() else { break };
                path.line_to(to);
            }
            CURVE => {
                let (Some(a), Some(b), Some(to)) = (ahead.next(), ahead.next(), ahead.next()) else { break };
                path.cubic_to(a, b, to);
                points.nth(1);
            }
            _ => {}
        }
    }
    path.set_fill_type(PathFillType::Winding);
    path.detach()
}

fn outline(path: &Path) -> Line {
    let mut line = Line::default();
    let (mut from, mut at) = ([0f32; 2], [0f32; 2]);
    for part in path.iter() {
        let p: Vec<[f32; 2]> = part.points().iter().map(|p| [p.x, p.y]).collect();
        match part.verb() {
            PathVerb::Move => {
                from = p[0];
                line.start(from);
            }
            PathVerb::Line => line.line(p[1]),
            PathVerb::Quad => quad(&mut line, p[0], p[1], p[2]),
            // Parts of circles, a quarter of one at most
            PathVerb::Conic => {
                let weight = part.conic_weight();
                let by = 4.0 * weight / (3.0 * (1.0 + weight));
                let handle = |end: [f32; 2]| [0, 1].map(|i| end[i] + (p[1][i] - end[i]) * by);
                line.curve(handle(p[0]), handle(p[2]), p[2]);
            }
            PathVerb::Cubic => line.curve(p[1], p[2], p[3]),
            PathVerb::Close => {
                if at != from {
                    line.line(from);
                }
            }
        }
        at = p.last().copied().unwrap_or(from);
    }
    line.fit();
    line
}

fn quad(line: &mut Line, from: [f32; 2], by: [f32; 2], to: [f32; 2]) {
    let handle = |end: [f32; 2]| [0, 1].map(|i| end[i] + (by[i] - end[i]) * 2.0 / 3.0);
    line.curve(handle(from), handle(to), to);
}

fn through(a: &[f64; 6], b: &[f32; 6]) -> [f64; 6] {
    let b = b.map(f64::from);
    [a[0] * b[0] + a[1] * b[3], a[0] * b[1] + a[1] * b[4], a[0] * b[2] + a[1] * b[5] + a[2], a[3] * b[0] + a[4] * b[3], a[3] * b[1] + a[4] * b[4], a[3] * b[2] + a[4] * b[5] + a[5]]
}

/// A hash of what's come before with one more
fn with(hash: u64, more: u64) -> u64 {
    (hash.rotate_left(5) ^ more).wrapping_mul(0x517c_c1b7_2722_0a95)
}

/// Reads what the page sent
pub fn read(body: &[u8]) -> Result<Rows, String> {
    let mut read = Reader(body);
    let (begun, nth) = (read.u32()?, read.u32()?);
    let mut layers = Vec::new();
    while !read.0.is_empty() {
        let (id, bits) = (read.u32()? as usize, read.u32()?);
        // Numbered from 0 on, and a file has a few million at most
        if id > 1 << 24 {
            return Err("a layer's number is out of bounds".into());
        }
        if bits & GONE != 0 {
            layers.push((id, None));
            continue;
        }
        let mut layer = Layer { bits, ..Default::default() };
        for n in &mut layer.to {
            *n = read.f32()?;
        }
        layer.size = [read.f32()?, read.f32()?];
        match bits & KIND {
            NETWORK => {
                let by = [read.f32()?, read.f32()?];
                layer.line = Some(Arc::new(network(read.bytes()?, by)?));
            }
            PATH => layer.line = Some(Arc::new(path(read.bytes()?)?)),
            _ => {}
        }
        if bits & STROKE != 0 {
            let (reach, how) = (read.f32()?, read.u32()?);
            let mut stroke = Stroke { reach, line: None, pen: None, inside: None, rounded: how & ROUNDED != 0 };
            if how & FIGMAS != 0 {
                let (bytes, without) = (read.bytes()?, read.bytes()?);
                let (pieces, without) = (path(bytes)?, path(without)?);
                stroke.line = (!bytes.is_empty()).then(|| Arc::new(merged(&pieces, Side::of(how), &without).unwrap_or(pieces)));
            } else {
                stroke.pen = Some(Pen::new(reach, how, read.f32()?));
                if how & FILL != 0 {
                    stroke.inside = Some(Arc::new(path(read.bytes()?)?));
                }
            }
            layer.stroke = Some(stroke);
        }
        if bits & LIKE != 0 {
            layer.like = read.u32()?;
        }
        layer.inside = (0..read.u32()?).map(|_| read.u32()).collect::<Result<_, _>>()?;
        if !layer.to.iter().chain(&layer.size).all(|n| n.is_finite()) {
            layer.bits &= !(KIND | STROKE | GROUP);
            layer.to = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        }
        layers.push((id, Some(layer)));
    }
    Ok(Rows { begun, nth, layers })
}

impl Layers {
    /// Takes what the page sent, once all that goes before it has come
    pub fn take(&mut self, rows: Rows) -> Result<(), String> {
        let Rows { begun, nth, .. } = rows;
        if self.begun != Some(begun) {
            if self.begun.is_some_and(|had| (begun.wrapping_sub(had) as i32) < 0) {
                return Ok(());
            }
            *self = Layers { begun: Some(begun), stamps: self.stamps, changed: true, ..Default::default() };
        }
        if nth != self.next {
            if nth > self.next {
                self.early.insert(nth, rows);
            }
            return Ok(());
        }
        let mut next = Some(rows);
        while let Some(rows) = next {
            for (id, mut layer) in rows.layers {
                if self.layers.len() <= id {
                    self.layers.resize_with(id + 1, || None);
                }
                self.changed = true;
                if let Some(layer) = &mut layer {
                    self.stamps += 1;
                    layer.stamp = self.stamps;
                }
                self.layers[id] = layer;
            }
            self.next += 1;
            next = self.early.remove(&self.next);
        }
        Ok(())
    }

    /// The outlines of `id` and what's in it, in the order Figma draws them,
    /// and apart from those the boxes of groups and the strokes to come
    fn walk<'a>(&'a self, id: u32, above: Above, deep: usize, (items, boxes, bare): (&mut Vec<Item<'a>>, &mut Vec<Item<'a>>, &mut Vec<Bare>)) {
        let Some(layer) = self.layers.get(id as usize).and_then(Option::as_ref) else { return };
        if deep > DEEPEST {
            return;
        }
        let bits = layer.bits;
        let here = Above {
            to: through(&above.to, &layer.to),
            hidden: above.hidden || bits & HIDDEN != 0,
            component: above.component || bits & COMPONENT != 0,
            masked: above.masked || bits & MASK != 0,
            boolean: above.boolean || bits & BOOLEAN != 0,
        };
        let color = if here.hidden || above.boolean { GREY } else if here.component { PURPLE } else if here.masked { GREEN } else { PLAIN };
        let item = |line, color, width| Item { id, line, to: here.to, color, width, stamp: layer.stamp };
        // What's made of others goes over them
        let over = bits & BOOLEAN != 0;
        let own = |items: &mut Vec<Item<'a>>, boxes: &mut Vec<Item<'a>>| {
            // Under its own line, which an edge of it's right at where it's on
            // one side
            if let Some(Stroke { reach, line: Some(line), .. }) = &layer.stroke {
                items.push(item(Drawn::Line(line), GREY, *reach));
            }
            if bits & GROUP != 0 {
                if above.boolean {
                    return;
                }
                boxes.push(item(Drawn::Box(layer.size), color, 0.0));
            } else if bits & KIND == BOX {
                items.push(item(Drawn::Box(layer.size), color, 0.0));
            } else if let Some(line) = &layer.line {
                items.push(item(Drawn::Line(line), color, 0.0));
            }
        };
        if let Some(Stroke { reach, line: None, .. }) = layer.stroke {
            if !self.asked.contains(&id) {
                let (to, [w, h]) = (here.to, layer.size.map(f64::from));
                let side = |i: usize| {
                    let all = [to[i + 2], to[i + 2] + to[i] * w, to[i + 2] + to[i + 1] * h, to[i + 2] + to[i] * w + to[i + 1] * h].map(|at| at as f32);
                    (all.iter().copied().fold(f32::MAX, f32::min) - reach, all.iter().copied().fold(f32::MIN, f32::max) + reach)
                };
                let ((left, right), (top, bottom)) = (side(0), side(3));
                bare.push((id, [left, top, right, bottom], reach));
            }
        }
        if !over {
            own(items, boxes);
        }
        for &inside in &layer.inside {
            self.walk(inside, here, deep + 1, (items, boxes, bare));
        }
        if let Some(like) = self.layers.get(layer.like as usize).and_then(Option::as_ref).filter(|_| bits & LIKE != 0) {
            let by = [0, 1].map(|i| if like.size[i] > 0.0 { layer.size[i] / like.size[i] } else { 1.0 });
            let there = Above { to: through(&here.to, &[by[0], 0.0, 0.0, 0.0, by[1], 0.0]), ..here };
            for &inside in &like.inside {
                self.walk(inside, there, deep + 1, (items, boxes, bare));
            }
        }
        if over {
            own(items, boxes);
        }
    }

    /// Whether they've changed since they were last shown
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Whether they have, and it's been long enough since for it to take no
    /// more than a fourth of the time as they come one after another
    pub fn due(&self) -> bool {
        self.changed && self.made.is_none_or(|(at, took)| at.elapsed() > took * 4)
    }

    /// What was last drawn of them
    pub fn last(&self) -> Option<Shown> {
        self.shown.clone()
    }

    /// What's drawn of them as they are, or nothing where none have come
    pub fn shown(&mut self) -> Option<Shown> {
        if !std::mem::take(&mut self.changed) && self.shown.is_some() {
            return self.shown.clone();
        }
        let start = Instant::now();
        self.work_out();
        // Which there are to make only comes out of that
        if self.strokes() {
            self.work_out();
        }
        self.made = Some((Instant::now(), start.elapsed()));
        self.shown.clone()
    }

    fn work_out(&mut self) {
        let start = Instant::now();
        let mut had = std::mem::take(&mut self.chunks);
        let (mut items, mut boxes, mut bare) = (Vec::new(), Vec::new(), Vec::new());
        let page = Above { to: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0], hidden: false, component: false, masked: false, boolean: false };
        self.walk(0, page, 0, (&mut items, &mut boxes, &mut bare));
        // Each part's hash and outlines
        let mut parts: Vec<(u64, &[Item], bool)> = Vec::new();
        // Dashed ones go over all others
        for (items, dashed) in [(&items, false), (&boxes, true)] {
            let (mut first, mut points, mut hash) = (0, 0, with(0, dashed as u64));
            for (i, item) in items.iter().enumerate() {
                points += item.line.points();
                hash = with(with(hash, item.stamp), (item.color as u64) << 32 | item.width.to_bits() as u64);
                hash = item.to.iter().fold(hash, |hash, n| with(hash, n.to_bits()));
                let next = items.get(i + 1).map_or(MOST, |next| next.line.points());
                let may_end = points >= LEAST && item.id.wrapping_mul(0x9e37_79b9) >> 16 & (ENDS - 1) == 0;
                if i + 1 < items.len() && !may_end && points + next <= MOST {
                    continue;
                }
                parts.push((hash, &items[first..=i], dashed));
                (first, points, hash) = (i + 1, 0, with(0, dashed as u64));
            }
        }
        let mut keep: HashMap<u64, Arc<Chunk>> = HashMap::new();
        let mut new = Vec::new();
        for part in &parts {
            match had.remove(&part.0) {
                Some(chunk) => drop(keep.insert(part.0, chunk)),
                None if !keep.contains_key(&part.0) => new.push(part),
                None => {}
            }
        }
        // All of a big page's are new as outline mode goes on
        let next = AtomicUsize::new(0);
        let threads = new.len().div_ceil(4).min(super::cores()).min(super::pool::MOST);
        for made in super::pool::run(threads, &|| {
            let more = || new.get(next.fetch_add(1, Ordering::Relaxed)).map(|(hash, part, dashed)| (*hash, Arc::new(drawn(part, *dashed))));
            std::iter::from_fn(more).collect::<Vec<_>>()
        }) {
            keep.extend(made);
        }
        // None's left out but where making it panicked
        let all: Vec<_> = parts.iter().filter_map(|(hash, ..)| keep.get(hash).cloned()).collect();
        let (drew, new) = (items.len() + boxes.len(), new.len());
        self.chunks = keep;
        self.bare = bare;
        super::render::trace(|| format!("  outlines: {drew} of {} layers in {} parts, {new} of them new, worked out in {:.1?}", self.layers.len(), self.chunks.len(), start.elapsed()));
        self.shown = (!all.is_empty()).then(|| Shown::new(all));
    }

    /// Has the strokes that show at `view` outlined
    pub fn look(&mut self, view: &View) {
        self.view = Some(view.clone());
        self.changed |= self.strokes();
    }

    /// The layers whose strokes' outlines Figma's to be asked for, once each
    pub fn asks(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.asks)
    }

    /// Makes the outlines of strokes that show and have none, as most of a
    /// page's never do and take longer than all else of it. Whether there
    /// were any. What takes too long is left for the next time
    fn strokes(&mut self) -> bool {
        let Some(view) = &self.view else { return false };
        let (seen, rest): (Vec<Bare>, Vec<Bare>) = std::mem::take(&mut self.bare).into_iter().partition(shows(view));
        self.bare = rest;
        // One that's in hidden instances too is there more than once
        let mut had = HashSet::new();
        let mut jobs = Vec::new();
        for (id, ..) in &seen {
            let Some((layer, stroke)) = self.layers[*id as usize].as_ref().and_then(|layer| Some((layer, layer.stroke.as_ref()?))) else { continue };
            if stroke.pen.is_none() {
                if self.asked.insert(*id) {
                    self.asks.push(*id);
                }
            } else if stroke.line.is_none() && had.insert(*id) {
                jobs.push((*id, layer, stroke));
            }
        }
        if jobs.is_empty() {
            return false;
        }
        let (next, start) = (AtomicUsize::new(0), Instant::now());
        let threads = jobs.len().div_ceil(8).min(super::cores()).min(super::pool::MOST);
        let made = super::pool::run(threads, &|| {
            let more = || {
                let at = next.fetch_add(1, Ordering::Relaxed);
                let (id, layer, stroke) = jobs.get(at).filter(|_| at == 0 || start.elapsed() < STROKES)?;
                Some((*id, stroke.outline(layer.line.as_deref(), layer.size)))
            };
            std::iter::from_fn(more).collect::<Vec<_>>()
        });
        let all = jobs.len();
        let mut done = HashSet::new();
        for (id, line) in made.into_iter().flatten() {
            done.insert(id);
            let Some(stroke) = self.layers[id as usize].as_mut().and_then(|layer| layer.stroke.as_mut()) else { continue };
            match line {
                Some(line) => stroke.line = Some(Arc::new(line)),
                // Figma's is asked for instead
                None => {
                    stroke.pen = None;
                    if self.asked.insert(id) {
                        self.asks.push(id);
                    }
                }
            }
            self.stamps += 1;
            self.layers[id as usize].as_mut().unwrap().stamp = self.stamps;
        }
        super::render::trace(|| format!("  outlines: {} of {all} strokes made in {:.1?}", done.len(), start.elapsed()));
        self.changed |= done.len() < all;
        self.bare.extend(seen.into_iter().filter(|(id, ..)| had.contains(id) && !done.contains(id)));
        true
    }

    /// Lets go of what's drawn, as outline mode's off
    pub fn rest(&mut self) {
        if self.shown.take().is_some() {
            self.chunks = HashMap::new();
            self.changed = true;
        }
    }
}

/// Whether a stroke shows at `view`, or would from a little further in or
/// beside it
fn shows(view: &View) -> impl Fn(&Bare) -> bool {
    let least = narrowest(view.zoom) * 0.7;
    let [left, top, right, bottom] = [view.x - view.w * 0.25, view.y - view.h * 0.25, view.x + view.w * 1.25, view.y + view.h * 1.25].map(|at| at as f32);
    move |&(_, at, reach)| reach >= least && at[0] <= right && at[2] >= left && at[1] <= bottom && at[3] >= top
}

fn drawn(items: &[Item], dashed: bool) -> Chunk {
    let from = items.first().map_or((0.0, 0.0), |item| (item.to[2].floor(), item.to[5].floor()));
    let mut chunk = Chunk::new(from, items.iter().map(|item| item.line.points()).sum());
    for item in items {
        // So that its points are as near as numbers of 4 bytes need them
        let to = item.to;
        let at = |[x, y]: [f32; 2]| {
            let (x, y) = (x as f64, y as f64);
            [(to[0] * x + to[1] * y + (to[2] - from.0)) as f32, (to[3] * x + to[4] * y + (to[5] - from.1)) as f32]
        };
        match item.line {
            Drawn::Box([w, h]) => chunk.add([[0.0, 0.0], [w, 0.0], [w, h], [0.0, h], [0.0, 0.0]].into_iter().zip([LINE, LINE, LINE, LINE, 0]).map(|(p, kind)| (at(p), kind)), item.color, item.width, dashed),
            Drawn::Line(line) => chunk.add(line.points().map(|(p, kind)| (at(p), kind)), item.color, item.width, dashed),
        }
    }
    chunk
}

/// Each tab's, by its label
static TABS: LazyLock<Mutex<HashMap<String, Arc<Mutex<Layers>>>>> = LazyLock::new(Default::default);

pub fn of(tab: &str) -> Arc<Mutex<Layers>> {
    TABS.lock().unwrap().entry(tab.to_string()).or_default().clone()
}

/// Lets go of those of `tab`, which is closed, or another page
pub fn page_gone(tab: &str) {
    TABS.lock().unwrap().remove(tab);
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A layer's row as outlines.js writes it
    #[derive(Clone)]
    pub struct Row {
        pub id: u32,
        pub bits: u32,
        pub to: [f32; 6],
        pub size: [f32; 2],
        pub path: Option<&'static str>,
        pub stroke: Option<(f32, &'static str)>,
        pub like: u32,
        pub inside: Vec<u32>,
    }

    impl Row {
        pub fn new(id: u32, at: [f32; 2], size: [f32; 2], inside: &[u32]) -> Self {
            Row { id, bits: if id == 0 { 0 } else { BOX }, to: [1.0, 0.0, at[0], 0.0, 1.0, at[1]], size, path: None, stroke: None, like: 0, inside: inside.to_vec() }
        }

        pub fn with(mut self, bits: u32) -> Self {
            self.bits |= bits;
            self
        }

        fn write(&self, out: &mut Vec<u8>) {
            let mut bits = self.bits;
            if self.path.is_some() {
                bits = bits & !KIND | PATH;
            }
            if self.stroke.is_some() {
                bits |= STROKE;
            }
            out.extend([self.id, bits].into_iter().flat_map(u32::to_le_bytes));
            if bits & GONE != 0 {
                return;
            }
            out.extend(self.to.iter().chain(&self.size).flat_map(|n| n.to_le_bytes()));
            let text = |text: &str, out: &mut Vec<u8>| {
                out.extend((text.len() as u32).to_le_bytes());
                out.extend(text.as_bytes());
                out.resize(out.len().next_multiple_of(4), 0);
            };
            if let Some(path) = self.path {
                text(path, out);
            }
            if let Some((reach, path)) = self.stroke {
                out.extend(reach.to_le_bytes());
                out.extend(FIGMAS.to_le_bytes());
                text(path, out);
                text("", out);
            }
            if bits & LIKE != 0 {
                out.extend(self.like.to_le_bytes());
            }
            out.extend(std::iter::once(self.inside.len() as u32).chain(self.inside.iter().copied()).flat_map(u32::to_le_bytes));
        }
    }

    pub fn body(begun: u32, nth: u32, rows: &[Row]) -> Vec<u8> {
        let mut out: Vec<u8> = [begun, nth].into_iter().flat_map(u32::to_le_bytes).collect();
        rows.iter().for_each(|row| row.write(&mut out));
        out
    }

    fn rows(begun: u32, nth: u32, rows: &[Row]) -> Rows {
        read(&body(begun, nth, rows)).unwrap()
    }

    pub fn of(all: &[Row]) -> Layers {
        let mut layers = Layers::default();
        layers.take(rows(1, 0, all)).unwrap();
        layers
    }

    /// What's drawn of them in order: whose, where its first point is, and
    /// its color
    fn order(layers: &Layers) -> Vec<(u32, [f32; 2], u32)> {
        let (mut items, mut boxes) = (Vec::new(), Vec::new());
        layers.walk(0, Above { to: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0], hidden: false, component: false, masked: false, boolean: false }, 0, (&mut items, &mut boxes, &mut Vec::new()));
        items.iter().chain(&boxes).map(|item| (item.id, [item.to[2] as f32, item.to[5] as f32], item.color)).collect()
    }

    fn colors(rows: &[Row]) -> Vec<(u32, u32)> {
        order(&of(rows)).into_iter().map(|(id, _, color)| (id, color)).collect()
    }

    const SIZE: [f32; 2] = [10.0, 10.0];

    fn layer(id: u32, inside: &[u32]) -> Row {
        // The page is where it is
        Row::new(id, if id == 0 { [0.0; 2] } else { [5.0; 2] }, SIZE, inside)
    }

    #[test]
    fn colors_go_by_what_layers_are_and_are_in() {
        assert_eq!(colors(&[layer(0, &[1]), layer(1, &[2]), layer(2, &[])]), [(1, PLAIN), (2, PLAIN)]);
        assert_eq!(colors(&[layer(0, &[1, 3]), layer(1, &[2]).with(COMPONENT), layer(2, &[]), layer(3, &[])]), [(1, PURPLE), (2, PURPLE), (3, PLAIN)]);
        assert_eq!(colors(&[layer(0, &[1]), layer(1, &[2]).with(HIDDEN), layer(2, &[]).with(COMPONENT)]), [(1, GREY), (2, GREY)], "hidden first");
        assert_eq!(colors(&[layer(0, &[1]), layer(1, &[2]).with(MASK), layer(2, &[3]), layer(3, &[]).with(COMPONENT)]), [(1, GREEN), (2, GREEN), (3, PURPLE)], "components over masks");
    }

    #[test]
    fn a_boolean_goes_over_what_its_made_of() {
        let rows = [layer(0, &[1]), layer(1, &[2, 3]).with(BOOLEAN), layer(2, &[]), layer(3, &[4]).with(GROUP), layer(4, &[])];
        // With no box round a group in it
        assert_eq!(colors(&rows), [(2, GREY), (4, GREY), (1, PLAIN)]);
    }

    #[test]
    fn groups_have_a_box_over_the_rest() {
        assert_eq!(colors(&[layer(0, &[1, 3]), layer(1, &[2]).with(GROUP), layer(2, &[]), layer(3, &[])]), [(2, PLAIN), (3, PLAIN), (1, PLAIN)]);
    }

    #[test]
    fn a_hidden_instance_has_what_its_component_has() {
        let mut instance = Row::new(2, [100.0, 0.0], [20.0, 30.0], &[]).with(COMPONENT | HIDDEN | LIKE);
        instance.like = 1;
        let all = order(&of(&[layer(0, &[2]), layer(1, &[3]).with(COMPONENT), instance, layer(3, &[])]));
        assert_eq!(all, [(2, [100.0, 0.0], GREY), (3, [110.0, 15.0], GREY)], "as big as it is");
    }

    #[test]
    fn strokes_go_under_their_layers_outline() {
        let mut stroked = layer(1, &[2]);
        stroked.stroke = Some((6.0, "M -6 -6 L 16 -6 L 16 16 L -6 16 Z"));
        assert_eq!(colors(&[layer(0, &[1]), stroked, layer(2, &[])]), [(1, GREY), (1, PLAIN), (2, PLAIN)]);
    }

    #[test]
    fn whats_in_a_layer_moves_with_it() {
        let mut layers = of(&[layer(0, &[1]), layer(1, &[2]), layer(2, &[])]);
        assert_eq!(order(&layers)[1].1, [10.0, 10.0]);
        // A quarter turn
        let mut turned = layer(1, &[2]);
        turned.to = [0.0, -1.0, 50.0, 1.0, 0.0, 20.0];
        layers.take(rows(1, 1, &[turned])).unwrap();
        assert_eq!(order(&layers)[1].1, [45.0, 25.0]);
        layers.take(rows(1, 2, &[layer(2, &[]).with(GONE)])).unwrap();
        assert_eq!(order(&layers).len(), 1);
    }

    #[test]
    fn bodies_are_taken_in_order_and_a_new_page_starts_over() {
        let ids = |layers: &Layers| order(layers).iter().map(|(id, ..)| *id).collect::<Vec<_>>();
        let mut layers = Layers::default();
        layers.take(rows(7, 1, &[layer(1, &[2]), layer(2, &[])])).unwrap();
        assert!(layers.shown().is_none());
        layers.take(rows(7, 2, &[layer(1, &[])])).unwrap();
        layers.take(rows(7, 0, &[layer(0, &[1])])).unwrap();
        assert_eq!(ids(&layers), [1]);
        layers.take(rows(8, 1, &[layer(5, &[])])).unwrap();
        assert_eq!(ids(&layers), [0; 0]);
        // Late, of the page before
        layers.take(rows(7, 3, &[layer(1, &[])])).unwrap();
        layers.take(rows(8, 0, &[layer(0, &[5])])).unwrap();
        assert_eq!(ids(&layers), [5]);
    }

    #[test]
    fn whats_cut_short_is_an_error() {
        let whole = body(1, 0, &[layer(0, &[1]), Row { path: Some("M 0 0 L 4 0 C 4 1 3 2 0 2 Z"), ..layer(1, &[]) }]);
        for end in (12..whole.len()).step_by(4) {
            // At the end of a row there's one less
            let taken = read(&whole[..end]);
            assert!(taken.is_err() || end == 8 + 48, "{end} of {}", whole.len());
        }
        assert!(read(&body(1, 0, &[Row { path: Some("M 0 0 A 1 1"), ..layer(1, &[]) }])).is_err());
    }

    #[test]
    fn vectors_and_paths_are_read() {
        let mut bytes: Vec<u8> = [3u32, 2, 0].into_iter().flat_map(u32::to_le_bytes).collect();
        let float = |bytes: &mut Vec<u8>, all: &[f32]| all.iter().for_each(|n| bytes.extend(n.to_le_bytes()));
        for at in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]] {
            bytes.extend(0u32.to_le_bytes());
            float(&mut bytes, &at);
        }
        for (from, leaving, to, coming) in [(0u32, [0.0, 0.0], 1u32, [0.0, 0.0]), (1, [0.5, 0.0], 2, [0.0, -0.5])] {
            bytes.extend([0, from].into_iter().flat_map(u32::to_le_bytes));
            float(&mut bytes, &leaving);
            bytes.extend(to.to_le_bytes());
            float(&mut bytes, &coming);
        }
        let all: Vec<_> = network(&bytes, [10.0, 20.0]).unwrap().points().collect();
        assert_eq!(all, [([0.0, 0.0], LINE), ([10.0, 0.0], CURVE), ([15.0, 0.0], 0), ([10.0, 10.0], 0), ([10.0, 20.0], 0)]);
        assert!(network(&bytes[..40], [1.0; 2]).is_err());
        let all: Vec<_> = path(b"M0").map(|_| ()).err().into_iter().chain(path(b"M0 0L2-1e-1 L 2,2Z M 5 5 Q 6 5 6 6").map(|line| assert_eq!(line.len(), 8)).err()).collect();
        assert_eq!(all.len(), 1, "{all:?}");
    }

    #[test]
    fn a_strokes_pieces_are_one_outline() {
        // A square's sides, as far in it as out, and its corners
        let sides = "M 0 2 L 10 2 L 10 -2 L 0 -2 Z M 8 0 L 8 10 L 12 10 L 12 0 Z M 0 8 L 0 12 L 10 12 L 10 8 Z M -2 0 L -2 10 L 2 10 L 2 0 Z";
        let corners = "M 0 0 L 0 -2 L -2 -2 L -2 0 Z M 10 0 L 12 0 L 12 -2 L 10 -2 Z M 10 10 L 10 12 L 12 12 L 12 10 Z M 0 10 L -2 10 L -2 12 L 0 12 Z";
        let pieces = path(format!("{sides} {corners}").as_bytes()).unwrap();
        let fill = "M0 0 L10 0 L10 10 L0 10 L0 0 Z";
        // The squares it goes between
        for (side, without, squares) in [(Side::Both, "", [[-2, 12], [2, 8]]), (Side::Outside, fill, [[-2, 12], [0, 10]]), (Side::Inside, fill, [[0, 10], [2, 8]]), (Side::Inside, "", [[-2, 12], [2, 8]])] {
            let line = merged(&pieces, side, &path(without.as_bytes()).unwrap()).unwrap();
            let all: Vec<_> = line.points().map(|(at, _)| at.map(|n| n.round() as i32)).collect();
            for [low, high] in squares {
                for corner in [[low, low], [low, high], [high, low], [high, high]] {
                    assert!(all.contains(&corner), "no {corner:?} without {without:?}");
                }
            }
            // With nothing of the seams between them
            let on = |at: &[i32; 2], [low, high]: [i32; 2]| at.iter().all(|n| (low..=high).contains(n)) && at.iter().any(|n| [low, high].contains(n));
            assert!(all.iter().all(|at| squares.iter().any(|square| on(at, *square))), "{all:?} without {without:?}");
        }
        let round = merged(&path(b"M 0 0 C 0 4 4 8 8 8 L 0 8 Z").unwrap(), Side::Both, &Line::default()).unwrap();
        assert!(round.points().any(|(_, goes)| goes == CURVE));
    }

    fn pen(width: f32, join: PaintJoin, side: Side) -> Pen {
        Pen { width, miter: 4.0, cap: PaintCap::Butt, join, side }
    }

    /// The left, top, right and bottom of a line's points, and how many parts
    /// it's in
    fn reach(line: &Line) -> ([i32; 4], usize) {
        let all: Vec<_> = line.points().map(|(at, _)| at.map(|n| n.round() as i32)).collect();
        let (x, y) = (|| all.iter().map(|at| at[0]), || all.iter().map(|at| at[1]));
        ([x().min().unwrap(), y().min().unwrap(), x().max().unwrap(), y().max().unwrap()], line.points().filter(|(_, goes)| *goes == 0).count() - 2 * line.points().filter(|(_, goes)| *goes == CURVE).count())
    }

    #[test]
    fn a_strokes_outline_goes_around_its_line() {
        let square = boxed([100.0; 2]);
        // On both sides, and outside, where its inner edge is the square's
        let between = stroked(&square, &pen(10.0, PaintJoin::Miter, Side::Both), None).unwrap();
        assert_eq!(reach(&between), ([-5, -5, 105, 105], 2));
        assert!(between.points().any(|(at, _)| at == [5.0, 5.0]));
        let outside = stroked(&square, &pen(20.0, PaintJoin::Miter, Side::Outside), None).unwrap();
        assert_eq!(reach(&outside), ([-10, -10, 110, 110], 2));
        assert!(!outside.points().any(|(at, _)| at == [10.0, 10.0]), "none of it's inside");
        let within = stroked(&square, &pen(20.0, PaintJoin::Miter, Side::Inside), None).unwrap();
        assert_eq!(reach(&within), ([0, 0, 100, 100], 2));
        assert!(within.points().any(|(at, _)| at == [10.0, 10.0]));
        // One that fills nothing is half as far on both sides
        let mut open = Line::default();
        open.start([0.0, 0.0]);
        open.line([100.0, 0.0]);
        assert_eq!(reach(&stroked(&open, &pen(20.0, PaintJoin::Miter, Side::Inside), Some(&Line::default())).unwrap()).0, [0, -5, 100, 5]);
        // A round corner's a quarter of a circle
        let round = stroked(&square, &pen(20.0, PaintJoin::Round, Side::Outside), None).unwrap();
        let points: Vec<_> = round.points().collect();
        for at in (0..points.len()).filter(|&at| points[at].1 == CURVE) {
            let middle = [0, 1].map(|i| (points[at].0[i] + 3.0 * (points[at + 1].0[i] + points[at + 2].0[i]) + points[at + 3].0[i]) / 8.0);
            let corner = middle.map(|n| n.clamp(0.0, 100.0));
            assert!(((middle[0] - corner[0]).hypot(middle[1] - corner[1]) - 10.0).abs() < 0.05, "{middle:?}");
        }
        assert!(points.iter().any(|(_, goes)| *goes == CURVE));
        // What a curve goes to is where it ends
        let circle = path(b"M100 50 C100 77.6 77.6 100 50 100 C22.4 100 0 77.6 0 50 C0 22.4 22.4 0 50 0 C77.6 0 100 22.4 100 50 Z").unwrap();
        assert_eq!(reach(&stroked(&circle, &pen(10.0, PaintJoin::Miter, Side::Both), None).unwrap()).0, [-5, -5, 105, 105]);
    }

    /// Or each of them has ends of its own, and none a corner
    #[test]
    fn a_vectors_lines_are_joined_however_they_come() {
        let corners = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        for lines in [[(0, 1), (1, 2), (2, 3), (3, 0)], [(2, 1), (0, 3), (1, 0), (3, 2)], [(0, 1), (3, 2), (0, 3), (2, 1)]] {
            let mut line = Line::default();
            for (from, to) in lines {
                line.start(corners[from]);
                line.line(corners[to]);
            }
            let outline = stroked(&line, &pen(10.0, PaintJoin::Miter, Side::Both), None).unwrap();
            assert_eq!(reach(&outline), ([-5, -5, 105, 105], 2), "{lines:?}");
        }
        // A curve the other way around
        let mut line = Line::default();
        line.start([0.0, 0.0]);
        line.line([50.0, 0.0]);
        line.start([100.0, 50.0]);
        line.curve([100.0, 20.0], [80.0, 0.0], [50.0, 0.0]);
        let along = joined(&line);
        let verbs: Vec<_> = along.iter().map(|part| part.verb()).collect();
        assert_eq!(verbs, [PathVerb::Move, PathVerb::Line, PathVerb::Cubic]);
        assert_eq!(along.iter().last().unwrap().points().iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(), [(50.0, 0.0), (80.0, 0.0), (100.0, 20.0), (100.0, 50.0)]);
    }

    /// And what takes the most is never made where nobody looks
    #[test]
    fn strokes_are_made_once_they_show() {
        let view = |x: f64, zoom: f64| View { x, y: 0.0, w: 800.0 / zoom, h: 600.0 / zoom, zoom, cx: 0.0, cy: 0.0, cw: 800.0, ch: 600.0, dpr: 1.0, page: String::new(), visible: true, preview: 0.0, grid: false, outline: 0.0 };
        let row = |id, x| Row::new(id, [x, 10.0], [50.0, 50.0], &[]);
        let mut layers = of(&[layer(0, &[1, 2, 3]), row(1, 10.0), row(2, 5000.0), row(3, 100.0)]);
        for id in 1..=3 {
            let pen = (id != 3).then(|| pen(8.0, PaintJoin::Miter, Side::Both));
            layers.layers[id].as_mut().unwrap().stroke = Some(Stroke { reach: 4.0, line: None, pen, inside: None, rounded: false });
        }
        let made = |layers: &Layers| [1, 2].map(|id: usize| layers.layers[id].as_ref().unwrap().stroke.as_ref().unwrap().line.is_some());
        // Too narrow to draw from this far
        layers.look(&view(0.0, 0.01));
        layers.shown();
        assert_eq!((made(&layers), layers.asks()), ([false, false], vec![]));
        layers.look(&view(0.0, 1.0));
        assert!(layers.changed());
        layers.shown();
        assert_eq!(made(&layers), [true, false]);
        assert_eq!(order(&layers).iter().filter(|(id, ..)| *id == 1).count(), 2);
        // Figma's own is asked for where it has to be, once
        assert_eq!((layers.asks(), layers.changed()), (vec![3], false));
        layers.look(&view(20.0, 1.0));
        assert_eq!((layers.asks(), layers.changed()), (vec![], false));
        layers.look(&view(4900.0, 1.0));
        layers.shown();
        assert_eq!(made(&layers), [true, true]);
    }

    /// The parts that stay as they are, as their memory's the same
    fn kept(before: &[usize], layers: &Layers) -> usize {
        layers.chunks.values().filter(|chunk| before.contains(&(Arc::as_ptr(chunk) as usize))).count()
    }

    #[test]
    fn a_change_makes_few_parts_anew() {
        let many = 20000;
        let frames: Vec<u32> = (1..=100).collect();
        let mut all_rows = vec![layer(0, &frames)];
        for frame in &frames {
            let inside: Vec<u32> = (0..many / 100).map(|n| 100 + (frame - 1) * (many / 100) + n + 1).collect();
            all_rows.push(Row::new(*frame, [*frame as f32 * 500.0, 0.0], [400.0, 400.0], &inside));
            all_rows.extend(inside.iter().map(|id| Row::new(*id, [(id % 20) as f32 * 20.0, (id / 20 % 10) as f32 * 40.0], SIZE, &[])));
        }
        let mut layers = of(&all_rows);
        let first = layers.shown().unwrap();
        assert_eq!(layers.shown().unwrap().id(), first.id(), "as nothing's changed");
        let all: Vec<usize> = layers.chunks.values().map(|chunk| Arc::as_ptr(chunk) as usize).collect();
        assert!((15..40).contains(&all.len()), "{} parts", all.len());
        // One moves, then one's gone from a frame in the middle, and one's new
        layers.take(rows(1, 1, &[Row::new(5000, [1.0, 1.0], SIZE, &[])])).unwrap();
        assert!(layers.changed());
        assert_ne!(layers.shown().unwrap().id(), first.id());
        assert!(all.len() - kept(&all, &layers) <= 1, "{} of {} kept as one moved", kept(&all, &layers), all.len());
        let mut frame = all_rows.iter().find(|row| row.id == 50).unwrap().clone();
        frame.inside.remove(40);
        frame.inside.push(30000);
        layers.take(rows(1, 2, &[frame, Row::new(30000, [0.0, 0.0], SIZE, &[])])).unwrap();
        layers.shown();
        assert!(all.len() - kept(&all, &layers) <= 6, "{} of {} kept as one's gone", kept(&all, &layers), all.len());
        layers.rest();
        assert!(layers.last().is_none() && layers.chunks.is_empty());
        assert!(layers.shown().is_some());
    }
}
