//! Outline mode, as Ligma draws it
//!
//! Figma draws an outline round every layer in view, and makes all of them
//! again for each frame it draws: 20 MB of them for a page of 34,000 layers,
//! 0.3 s a frame, which took as long again to draw as strokes here. They only
//! change as the page does, so `outlines.js` takes them from Figma once, in
//! frames that aren't shown, and has Figma draw its frames without them. Here
//! they're kept on the GPU and drawn at whatever view a frame's at. Figma
//! also outlines layers' own strokes, where those are 4 pixels wide or more,
//! so these are told from the others, as they only come zoomed in, and kept
//! with how wide they are. The dashed boxes round groups come as lines of
//! their own after the rest, and are kept too. A frame has Figma's own as layers are changed,
//! which take the place of those kept, and zoomed far in, where few are in
//! view. They're drawn the same way

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{s, Interface, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::overlay::Place;
use super::render::View;
use super::rt::{Raw, Type};
use super::tree::Whole;

const SHADER: &str = include_str!("outlines.hlsl");

/// They couldn't be drawn, so Figma's own are from now on
static FAILED: AtomicBool = AtomicBool::new(false);

pub fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

pub fn fail(error: &str) {
    if !FAILED.swap(true, Ordering::Relaxed) {
        log::warn!("native renderer: Figma's outlines are drawn as they come: {error}");
    }
}

/// Of so many points each, more where an outline has more, those out of view
/// aren't drawn
const RUN: u32 = 256;
/// Sets up to this big are drawn from where they're written, as one of a
/// frame's own is drawn once
const SMALL: usize = 1 << 20;
/// How wide a layer's stroke is for Figma to outline it, in CSS pixels
const SHOWS: f32 = 4.0;

/// The narrowest a layer's stroke is that's outlined at `zoom`, in units of
/// the canvas. A little less than it should be, as one's width may come from
/// the zoom it's first seen at, which isn't the same to the last digit again
fn narrowest(zoom: f64) -> f32 {
    SHOWS / zoom as f32 * 0.999
}
/// As many colors as a set can have, as the shader has them at hand. Figma
/// has four
const COLORS: usize = 16;

/// A point of an outline in the units of its set, and how it goes on from it
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    at: [f32; 2],
    /// How wide the layer's stroke is that it's the outline of in the lowest
    /// 16 bits, see `width_bits`, then which color it is, and `LINE` or
    /// `CURVE`
    style: u32,
}

/// A line to the next point
const LINE: u32 = 1 << 24;
/// A curve to the third point from it, with its handles between them
const CURVE: u32 = 2 << 24;
/// A dashed line to the next point
const DASHED: u32 = 4 << 24;

/// A stroke's width in units of the canvas, in 2048ths of a power of two.
/// 0 for an outline that always shows
fn width_bits(width: f32) -> u32 {
    if width > 0.0 { ((width.log2() + 16.0) * 2048.0).round().clamp(1.0, 65535.0) as u32 } else { 0 }
}

/// Outlines next to each other, and where they are
#[derive(Clone, Copy, Debug)]
struct Run {
    first: u32,
    count: u32,
    /// The left, top, right and bottom of them on the canvas, their ends and
    /// handles
    bounds: [f32; 4],
    /// The longest curve's length
    curved: f32,
    /// The widest stroke one's of, infinite where one always shows
    width: f32,
}

/// As far off as an outline's points are in a frame of a page far out, in
/// units of the canvas
const OFF: f32 = 0.25;

impl Run {
    /// Whether any of it can be seen
    fn seen(&self, view: &View, size: (u32, u32)) -> bool {
        // As far as a line's reach past its points
        let past = 4.0 / view.px(size.0) as f64;
        let [left, top, right, bottom] = self.bounds.map(f64::from);
        self.width >= narrowest(view.zoom) && left <= view.x + view.w + past && right >= view.x - past && top <= view.y + view.h + past && bottom >= view.y - past
    }

    /// How many parts to draw its curves in, as far from one as a tenth of a
    /// pixel at most, for a quarter of a circle that long, in a power of two,
    /// so more's drawn in one go. `scale` is pixels a unit of the canvas
    fn parts(&self, scale: f64) -> u32 {
        (((self.curved as f64 * scale).sqrt() * 1.37).ceil().max(1.0) as u32).next_power_of_two().min(128)
    }
}

/// An outline: its points, where it is on the canvas, and its color
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    first: u32,
    count: u32,
    pub bounds: [f32; 4],
    curved: f32,
    /// As `Run::width`
    pub width: f32,
    pub color: u32,
    pub dashed: bool,
    /// Where it goes among all of the page's: over those with less
    rank: f64,
}

impl Shape {
    fn meets(&self, [left, top, right, bottom]: [f32; 4]) -> bool {
        self.bounds[0] <= right && self.bounds[2] >= left && self.bounds[1] <= bottom && self.bounds[3] >= top
    }

    /// Whether its middle is in there, as it is in only one of boxes side by
    /// side
    fn within(&self, [left, top, right, bottom]: [f64; 4]) -> bool {
        let middle = |a: usize, b: usize| (self.bounds[a] as f64 + self.bounds[b] as f64) / 2.0;
        let (x, y) = (middle(0, 2), middle(1, 3));
        x >= left && x < right && y >= top && y < bottom
    }

    /// Whether they're one layer's, seen at two zooms
    fn same(&self, other: &Shape) -> bool {
        self.color == other.color && self.dashed == other.dashed && self.bounds.iter().zip(other.bounds).all(|(a, b)| (a - b).abs() <= OFF)
    }
}

/// Outlines to find the same one of another frame among
struct Among(Vec<Shape>);

impl Among {
    fn new(mut shapes: Vec<Shape>) -> Self {
        shapes.sort_unstable_by(|a, b| a.bounds[0].total_cmp(&b.bounds[0]));
        Among(shapes)
    }

    fn all(&self, shape: &Shape) -> impl Iterator<Item = &Shape> + use<'_> {
        let shape = *shape;
        let first = self.0.partition_point(|had| had.bounds[0] < shape.bounds[0] - OFF);
        self.0[first..].iter().take_while(move |had| had.bounds[0] <= shape.bounds[0] + OFF).filter(move |had| had.same(&shape))
    }

    fn find(&self, shape: &Shape) -> Option<&Shape> {
        self.all(shape).next()
    }
}

/// Which of `ranks` to leave as they are for most of them to go up, and none
/// down
fn rising(ranks: &[Option<f64>]) -> Vec<bool> {
    // The least a run so long can end with, and what comes before each
    let (mut ends, mut before): (Vec<usize>, _) = (Vec::new(), vec![None; ranks.len()]);
    for (i, rank) in ranks.iter().enumerate() {
        let Some(rank) = rank else { continue };
        let at = ends.partition_point(|&end| ranks[end].is_some_and(|end| end < *rank));
        before[i] = at.checked_sub(1).map(|last| ends[last]);
        if at < ends.len() { ends[at] = i } else { ends.push(i) }
    }
    let mut left = vec![false; ranks.len()];
    let mut next = ends.last().copied();
    while let Some(i) = next {
        left[i] = true;
        next = before[i];
    }
    left
}

/// The outlines of a frame of Figma's, in the order it draws them
#[derive(Clone, Default)]
pub struct Set {
    points: Vec<Point>,
    pub shapes: Vec<Shape>,
    colors: Vec<u32>,
    /// Units of these a unit of the canvas, and where they're from
    scale: f64,
    from: (f64, f64),
    /// How wide they're drawn, in CSS pixels
    width: f32,
    /// How long dashes and what's between them are, in those
    dashes: (f32, f32),
}

impl Set {
    /// Reads the strokes of a frame of `scale` units a canvas's, from `from`
    /// on the canvas, for their numbers not to run out of digits
    pub fn new(scale: f64, from: (f64, f64)) -> Self {
        Set { scale, from, width: 1.0, ..Default::default() }
    }

    /// Reads a `STROKE` command, a message of definition `def`
    pub fn stroke(&mut self, raw: &mut Raw, def: u32, points: &mut Vec<[f32; 2]>) -> Result<(), String> {
        let first = self.points.len();
        points.clear();
        // The vertex the last point is
        let mut last = None;
        let mut color = 0xff00_0000;
        let from = [self.from.0 * self.scale, self.from.1 * self.scale];
        let (mut width, strokes) = (self.width, &mut self.points);
        raw.fields(def, &mut |raw, field| {
            match (&*field.name, field.ty) {
                ("network", Type::Def(network)) => {
                    raw.fields(network, &mut |raw, field| {
                        let Type::Def(def) = field.ty else { return Ok(false) };
                        match &*field.name {
                            "vertices" => {
                                for _ in 0..raw.uint()? {
                                    let mut at = None;
                                    raw.fields(def, &mut |raw, field| match field.ty {
                                        Type::Def(def) if at.is_none() && !field.array => {
                                            at = Some(vector(raw, def)?);
                                            Ok(true)
                                        }
                                        _ => Ok(false),
                                    })?;
                                    let at = at.unwrap_or_default();
                                    points.push([(at[0] as f64 - from[0]) as f32, (at[1] as f64 - from[1]) as f32]);
                                }
                                Ok(true)
                            }
                            "segments" => {
                                for _ in 0..raw.uint()? {
                                    let mut ends = [(0u32, [0f32; 2]); 2];
                                    let mut n = 0;
                                    raw.fields(def, &mut |raw, field| match field.ty {
                                        Type::Def(def) if n < 2 && !field.array => {
                                            ends[n] = handle(raw, def)?;
                                            n += 1;
                                            Ok(true)
                                        }
                                        _ => Ok(false),
                                    })?;
                                    let at = |i: u32| points.get(i as usize).copied().ok_or("a segment to a vertex that isn't there");
                                    let [(a, ta), (b, tb)] = ends;
                                    let (a, b) = (at(a)?, at(b)?);
                                    if last != Some(ends[0].0) {
                                        strokes.push(Point { at: a, style: 0 });
                                    }
                                    last = Some(ends[1].0);
                                    let line = (ta, tb) == ([0.0; 2], [0.0; 2]);
                                    strokes.last_mut().ok_or("no point")?.style = if line { LINE } else { CURVE };
                                    if !line {
                                        strokes.push(Point { at: [a[0] + ta[0], a[1] + ta[1]], style: 0 });
                                        strokes.push(Point { at: [b[0] + tb[0], b[1] + tb[1]], style: 0 });
                                    }
                                    strokes.push(Point { at: b, style: 0 });
                                }
                                Ok(true)
                            }
                            _ => Ok(false),
                        }
                    })?;
                    Ok(true)
                }
                ("color", _) => {
                    let value = raw.one(field)?;
                    color = value.num().ok_or("a stroke's color isn't a number")? as u32;
                    Ok(true)
                }
                ("thickness", Type::Float) => {
                    width = raw.kiwi_float()?;
                    Ok(true)
                }
                _ => Ok(false),
            }
        })?;
        self.width = width;
        if self.points.len() > first {
            // Which may come after its network
            self.finish(first, color, false)?;
        }
        Ok(())
    }

    /// Adds the lines of a `RENDER_DASHED_LINES`, which are boxes' sides
    pub fn dashed(&mut self, lines: &[(skia_safe::Point, skia_safe::Point, skia_safe::Color4f)], dashes: (f32, f32)) -> Result<(), String> {
        self.dashes = dashes;
        let from = [self.from.0 * self.scale, self.from.1 * self.scale];
        let at = |p: skia_safe::Point| [(p.x as f64 - from[0]) as f32, (p.y as f64 - from[1]) as f32];
        // From where the box starts till it's back there
        let mut start: Option<(u32, skia_safe::Point)> = None;
        for (i, &(a, b, color)) in lines.iter().enumerate() {
            let (first, back) = *start.get_or_insert_with(|| {
                self.points.push(Point { at: at(a), style: 0 });
                (self.points.len() as u32 - 1, a)
            });
            if let Some(last) = self.points.last_mut() {
                last.style = DASHED;
            }
            self.points.push(Point { at: at(b), style: 0 });
            if b == back || lines.get(i + 1).is_none_or(|next| next.0 != b || next.2 != color) {
                let bytes = [color.r, color.g, color.b, color.a].map(|channel| (channel * 255.0).round().clamp(0.0, 255.0) as u8);
                self.finish(first as usize, u32::from_le_bytes(bytes), true)?;
                start = None;
            }
        }
        Ok(())
    }

    /// Has the points from `first` on as an outline of `color`
    fn finish(&mut self, first: usize, color: u32, dashed: bool) -> Result<(), String> {
        let index = match self.colors.iter().position(|had| *had == color) {
            Some(index) => index,
            None if self.colors.len() < COLORS => {
                self.colors.push(color);
                self.colors.len() - 1
            }
            None => return Err("more colors than outline mode has".into()),
        };
        self.points[first..].iter_mut().for_each(|point| point.style |= (index as u32) << 16);
        let shape = Shape { dashed, ..self.shape(first as u32, color) };
        self.shapes.push(shape);
        Ok(())
    }

    /// The outline of the points from `first` on
    fn shape(&self, first: u32, color: u32) -> Shape {
        let points = &self.points[first as usize..];
        let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut curved = 0f32;
        for (i, point) in points.iter().enumerate() {
            let at = [(point.at[0] as f64 / self.scale + self.from.0) as f32, (point.at[1] as f64 / self.scale + self.from.1) as f32];
            bounds = [bounds[0].min(at[0]), bounds[1].min(at[1]), bounds[2].max(at[0]), bounds[3].max(at[1])];
            if point.style & CURVE != 0 {
                curved = curved.max(points[i..i + 4].windows(2).map(|p| (p[1].at[0] - p[0].at[0]).hypot(p[1].at[1] - p[0].at[1])).sum());
            }
        }
        let curved = curved / self.scale as f32;
        Shape { first, count: points.len() as u32, bounds, curved, width: f32::INFINITY, color, dashed: false, rank: 0.0 }
    }

    /// Has its outlines go where the same ones of `had` are among the page's,
    /// and those that weren't there between the ones it has them between
    fn rank(&mut self, had: &Among) {
        let mut last = f64::MIN;
        let ranks: Vec<Option<f64>> = self.shapes.iter().map(|shape| {
            // Of layers on top of each other, the next one up
            let (mut over, mut any) = (None::<f64>, None);
            for had in had.all(shape) {
                any = any.or(Some(had.rank));
                if had.rank > last && over.is_none_or(|over| had.rank < over) {
                    over = Some(had.rank);
                }
            }
            last = over.unwrap_or(last);
            over.or(any)
        }).collect();
        let left = rising(&ranks);
        let mut from = None;
        let mut i = 0;
        while i < self.shapes.len() {
            if left[i] {
                from = ranks[i];
                self.shapes[i].rank = from.unwrap_or_default();
                i += 1;
                continue;
            }
            let end = (i..self.shapes.len()).find(|&i| left[i]).unwrap_or(self.shapes.len());
            let to = ranks.get(end).copied().flatten();
            let count = (end - i) as f64;
            let (from, to) = match (from, to) {
                (Some(from), Some(to)) => (from, to),
                (Some(from), None) => (from, from + count + 1.0),
                (None, Some(to)) => (to - count - 1.0, to),
                (None, None) => (-1.0, count),
            };
            for (nth, shape) in self.shapes[i..end].iter_mut().enumerate() {
                shape.rank = from + (to - from) * (nth + 1) as f64 / (count + 1.0);
            }
            i = end;
        }
    }

    /// Only the outlines `which` is true for
    fn only(self, mut which: impl FnMut(&Shape) -> bool) -> Self {
        let mut points = Vec::new();
        let shapes = self.shapes.iter().filter(|shape| which(shape)).map(|shape| {
            let first = points.len() as u32;
            points.extend_from_slice(&self.points[shape.first as usize..][..shape.count as usize]);
            Shape { first, ..*shape }
        });
        let shapes = shapes.collect();
        Set { points, shapes, ..self }
    }

    /// Has the outlines that aren't among the first of `further`, each of which
    /// was seen from further out than the next, as those of layers' strokes
    fn strokes_past(&mut self, further: &[(f32, Among)]) {
        let Some(((far, all), rest)) = further.split_first() else { return };
        let strokes = self.shapes.iter().enumerate().filter(|(_, shape)| all.find(shape).is_none());
        // Which zoom each comes between
        let strokes = strokes.map(|(i, shape)| {
            let first = rest.iter().position(|(_, seen)| seen.find(shape).is_some()).unwrap_or(rest.len());
            (i, if first > 0 { rest[first - 1].0 } else { *far }, rest.get(first).map_or(self.scale as f32, |(zoom, _)| *zoom))
        });
        let strokes: Vec<_> = strokes.collect();
        self.strokes(&strokes);
    }

    /// Has outlines as those of layers' strokes: which, the closest zoom they
    /// weren't seen at, and the furthest they were
    fn strokes(&mut self, of: &[(usize, f32, f32)]) {
        let widths: Vec<f32> = of.iter().map(|&(i, without, with)| {
            let stroke = &self.shapes[i];
            // Those are of groups and such
            if stroke.dashed {
                return f32::INFINITY;
            }
            let across = self.across(stroke);
            // How far it's out of its layer, which is next to it, as Figma
            // goes by the wider of its two sides
            let near = self.shapes[i.saturating_sub(4)..(i + 5).min(self.shapes.len())].iter();
            let out = near.filter_map(|layer| {
                let (a, b) = (layer.bounds, stroke.bounds);
                let out = [a[0] - b[0], a[1] - b[1], b[2] - a[2], b[3] - a[3]];
                let (least, most) = (out.iter().copied().fold(f32::MAX, f32::min), out.iter().copied().fold(f32::MIN, f32::max));
                (layer.color != stroke.color || layer.count != stroke.count).then_some(())?;
                (most - least < 0.1 + most * 0.02 && least > -0.1 && most < across * 1.1).then_some(most.max(0.0))
            });
            let wide = out.fold(None, |best: Option<f32>, out| Some(best.map_or(out, |best| best.max(out)))).map_or(across, |out| out.max(across - out));
            // A dashed one's width isn't in its outline, nor some vectors'
            let (least, most) = (SHOWS / with, SHOWS / without);
            if wide > least * 0.9 && wide < most * 1.1 { wide.clamp(least, most * 0.998) } else { least }
        }).collect();
        of.iter().zip(widths).for_each(|(&(i, ..), width)| self.stroke_wide(i, width));
    }

    /// Has outline `i` as that of a layer's stroke so wide
    fn stroke_wide(&mut self, i: usize, width: f32) {
        let shape = &mut self.shapes[i];
        shape.width = width.max(1e-3);
        let bits = width_bits(shape.width);
        self.points[shape.first as usize..][..shape.count as usize].iter_mut().for_each(|point| point.style |= bits);
    }

    /// How wide the stroke `shape` goes round is, in units of the canvas: as
    /// it goes along both sides of it, what's between them by half of that
    fn across(&self, shape: &Shape) -> f32 {
        let points = &self.points[shape.first as usize..][..shape.count as usize];
        let (ox, oy) = (points[0].at[0] as f64, points[0].at[1] as f64);
        // What each of its sides is round, and how long they are
        let (mut areas, mut round) = (vec![0f64], 0f64);
        let mut i = 0;
        while i < points.len() {
            let to = match points[i].style & (LINE | CURVE) {
                LINE => i + 1,
                CURVE => i + 3,
                _ => {
                    areas.push(0.0);
                    i += 1;
                    continue;
                }
            };
            let ((ax, ay), (bx, by)) = ((points[i].at[0] as f64 - ox, points[i].at[1] as f64 - oy), (points[to].at[0] as f64 - ox, points[to].at[1] as f64 - oy));
            *areas.last_mut().unwrap() += ax * by - bx * ay;
            round += (bx - ax).hypot(by - ay);
            i = to;
        }
        let (all, most) = (areas.iter().map(|area| area.abs()).sum::<f64>(), areas.iter().fold(0f64, |most, area| most.max(area.abs())));
        // The outer one less those in it, which mostly go round the other way
        let area = [areas.iter().sum::<f64>().abs(), most * 2.0 - all].into_iter().filter(|area| *area > all * 1e-5).fold(all, f64::min);
        if round > 0.0 { (area / round / self.scale) as f32 } else { 0.0 }
    }

    /// For the strokes of a frame that shows the canvas at `place`
    pub fn at(place: &Place) -> Self {
        Set::new(place.scale / place.dpr, (-place.origin.0 / place.scale, -place.origin.1 / place.scale))
    }
}

/// A point or a tangent
fn vector(raw: &mut Raw, def: u32) -> Result<[f32; 2], String> {
    if raw.is_pair(def) {
        return Ok([raw.kiwi_float()?, raw.kiwi_float()?]);
    }
    let mut at = [0.0; 2];
    raw.fields(def, &mut |raw, field| match (&*field.name, field.ty) {
        ("x", Type::Float) => raw.kiwi_float().map(|x| at[0] = x).map(|()| true),
        ("y", Type::Float) => raw.kiwi_float().map(|y| at[1] = y).map(|()| true),
        _ => Ok(false),
    })?;
    Ok(at)
}

/// An end of a segment: which vertex it's at, and its tangent
fn handle(raw: &mut Raw, def: u32) -> Result<(u32, [f32; 2]), String> {
    let mut end = (0, [0.0; 2]);
    raw.fields(def, &mut |raw, field| match field.ty {
        Type::Def(def) if !field.array => vector(raw, def).map(|at| end.1 = at).map(|()| true),
        Type::Int if !field.array => raw.int().map(|i| end.0 = i as u32).map(|()| true),
        Type::Uint if !field.array => raw.uint().map(|i| end.0 = i).map(|()| true),
        _ => Ok(false),
    })?;
    Ok(end)
}

/// A set's points, to be drawn
pub struct Ready {
    scale: f64,
    from: (f64, f64),
    width: f32,
    dashes: (f32, f32),
    colors: [u32; COLORS],
    count: u32,
    /// Its points, till they're the GPU's, and its buffer of them from then on
    written: Mutex<Vec<Point>>,
    buffer: Mutex<Option<ID3D12Resource>>,
}

impl Ready {
    fn of(set: Set) -> (Self, Vec<Shape>) {
        let Set { mut points, shapes, colors, scale, from, width, dashes } = set;
        // Each point's drawn with the three after it
        points.extend([Point { at: [0.0; 2], style: 0 }; 3]);
        let mut all = [0; COLORS];
        all[..colors.len()].copy_from_slice(&colors);
        (Ready { scale, from, width, dashes, colors: all, count: points.len() as u32, written: Mutex::new(points), buffer: Mutex::new(None) }, shapes)
    }
}

/// What a frame shows outlines from
#[derive(Clone)]
pub struct Shown {
    /// The same for frames that show the same
    id: u64,
    sets: Arc<Vec<Arc<Ready>>>,
    /// Those of them drawn, by their set, each over those before
    runs: Arc<Vec<(u32, Run)>>,
}

impl Shown {
    pub fn of(set: Set) -> Self {
        Self::all(&[Part::of(set)])
    }

    fn all(parts: &[Part]) -> Self {
        static IDS: AtomicU64 = AtomicU64::new(1);
        let mut shapes: Vec<(u32, &Shape)> = parts.iter().enumerate().flat_map(|(set, part)| part.shapes.iter().map(move |shape| (set as u32, shape))).collect();
        // Those of a part are in order already
        if parts.len() > 1 {
            shapes.sort_by(|(_, a), (_, b)| a.rank.total_cmp(&b.rank));
        }
        let mut runs: Vec<(u32, Run)> = Vec::new();
        for (set, shape) in shapes {
            match runs.last_mut() {
                Some((last, run)) if *last == set && run.first + run.count == shape.first && run.count < RUN => {
                    run.count += shape.count;
                    run.bounds = [run.bounds[0].min(shape.bounds[0]), run.bounds[1].min(shape.bounds[1]), run.bounds[2].max(shape.bounds[2]), run.bounds[3].max(shape.bounds[3])];
                    run.curved = run.curved.max(shape.curved);
                    run.width = run.width.max(shape.width);
                }
                _ => runs.push((set, Run { first: shape.first, count: shape.count, bounds: shape.bounds, curved: shape.curved, width: shape.width })),
            }
        }
        Shown { id: IDS.fetch_add(1, Ordering::Relaxed), sets: Arc::new(parts.iter().map(|part| part.ready.clone()).collect()), runs: Arc::new(runs) }
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

/// A set that's kept, and those of its outlines nothing's come for since
struct Part {
    ready: Arc<Ready>,
    shapes: Vec<Shape>,
}

impl Part {
    fn of(set: Set) -> Self {
        let (ready, shapes) = Ready::of(set);
        Part { ready: Arc::new(ready), shapes }
    }

    fn drop(&mut self, which: impl Fn(&Shape) -> bool) {
        self.shapes.retain(|shape| !which(shape));
    }
}

/// The outlines there are for frames that come without
#[derive(Default)]
pub struct Kept {
    /// Those of the last frame that had its own, where it showed the canvas,
    /// and those to take the place of what's kept of there, till the view
    /// moves on
    own: Option<(Shown, Place)>,
    patch: Option<(Set, Place)>,
    /// The page's, and what shows them, till more come
    parts: Vec<Part>,
    shown: Option<Shown>,
    /// The zoom all of it was seen at once
    zoom: f32,
    /// What a cell of it has further out, and the zoom that was at, till it's
    /// come as close up as it does
    further: Vec<(f32, Among)>,
}

impl Kept {
    /// A frame's own, of all it shows at `place`, which are `new` where the
    /// page has changed since those kept
    pub fn own(&mut self, set: Set, place: Place, new: bool) {
        if !new {
            self.own = Some((Shown::of(set), place));
            return;
        }
        if self.patch.as_ref().is_some_and(|(_, at)| *at != place) {
            self.settle(false);
        }
        self.own = Some((Shown::of(set.clone()), place));
        self.patch = Some((set, place));
    }

    /// Puts a changed page's last own in the place of what was there. Those
    /// there weren't are of layers' strokes if the page is the `same`
    fn settle(&mut self, same: bool) {
        let Some((mut set, place)) = self.patch.take() else { return };
        if self.parts.is_empty() {
            return;
        }
        let shown = place.shown();
        let view = [shown.left, shown.top, shown.right, shown.bottom];
        set = set.only(|shape| shape.meets(view));
        let had = self.among(view);
        set.rank(&had);
        let mut strokes = Vec::new();
        for i in 0..set.shapes.len() {
            match had.find(&set.shapes[i]) {
                Some(had) if had.width.is_finite() => set.stroke_wide(i, had.width),
                None if same => strokes.push((i, self.zoom, set.scale as f32)),
                _ => {}
            }
        }
        set.strokes(&strokes);
        // What hangs out of a frame that clips it, Figma only has where that
        // frame's in view too, so it stays
        let new = Among::new(if same { set.shapes.clone() } else { Vec::new() });
        self.parts.iter_mut().for_each(|part| part.drop(|shape| shape.meets(view) && (!same || new.find(shape).is_some())));
        self.add(set);
    }

    /// Those kept in `bounds`
    fn among(&self, bounds: [f32; 4]) -> Among {
        Among::new(self.parts.iter().flat_map(|part| &part.shapes).filter(|shape| shape.meets(bounds)).copied().collect())
    }

    fn add(&mut self, set: Set) {
        self.shown = None;
        self.parts.retain(|part| !part.shapes.is_empty());
        if !set.shapes.is_empty() {
            self.parts.push(Part::of(set));
        }
    }

    /// The page's from one of the frames that go over it
    pub fn part(&mut self, mut set: Set, part: &Whole) {
        match part.step {
            0 => {
                self.zoom = set.scale as f32;
                set.shapes.iter_mut().enumerate().for_each(|(i, shape)| shape.rank = i as f64);
                self.parts = vec![Part::of(set)];
                self.shown = None;
                self.settle(true);
            }
            1 => {
                self.settle(false);
                self.further = vec![(set.scale as f32, Among::new(set.shapes))];
            }
            2 => self.further.push((set.scale as f32, Among::new(set.shapes))),
            3 => {
                set.strokes_past(&std::mem::take(&mut self.further));
                set.rank(&self.among(part.r#box.map(|at| at as f32)));
                let set = set.only(|shape| shape.within(part.r#box));
                let new = Among::new(if part.keep { set.shapes.clone() } else { Vec::new() });
                let gone = |shape: &Shape| shape.within(part.r#box) && (!part.keep || shape.width.is_finite() || new.find(shape).is_some());
                self.parts.iter_mut().for_each(|part| part.drop(gone));
                self.add(set);
            }
            _ => {}
        }
    }

    /// What a frame that shows the canvas at `place` shows: its own where it
    /// had them, or one at the same place did
    pub fn shown(&mut self, place: Place) -> Option<Shown> {
        if let Some((own, at)) = &self.own {
            if *at == place || self.parts.is_empty() {
                return Some(own.clone());
            }
        }
        self.own = None;
        self.settle(false);
        if self.shown.is_none() && !self.parts.is_empty() {
            self.shown = Some(Shown::all(&self.parts));
        }
        self.shown.clone()
    }
}

#[repr(C)]
struct Constants {
    scale: [f32; 2],
    offset: [f32; 2],
    size: [f32; 2],
    half_width: f32,
    parts: f32,
    /// `width_bits` of the narrowest strokes of layers that are outlined
    narrowest: u32,
    /// How long dashes and what's between them are, in pixels
    dash: f32,
    gap: f32,
    _pad: u32,
    colors: [u32; COLORS],
}

/// Draws them, on the present thread's queue
pub struct Pass {
    device: ID3D12Device,
    root: ID3D12RootSignature,
    strokes: ID3D12PipelineState,
    target: ID3D12DescriptorHeap,
    list: ID3D12GraphicsCommandList,
    /// Each frame's commands and what it read, till the GPU's done with it
    frames: Vec<(ID3D12CommandAllocator, u64, Vec<ID3D12Resource>)>,
}

fn broke(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |error| format!("outlines: {what}: {error}")
}

fn compiled(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob, String> {
    let (mut code, mut errors) = (None, None);
    unsafe { D3DCompile(SHADER.as_ptr().cast(), SHADER.len(), None, None, None, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut errors)) }
        .map_err(|error| errors.map_or_else(|| error.to_string(), |errors: ID3DBlob| String::from_utf8_lossy(bytes_of(&errors)).into_owned()))?;
    code.ok_or_else(|| "no code".into())
}

fn bytes_of(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

fn code_of(blob: &ID3DBlob) -> D3D12_SHADER_BYTECODE {
    unsafe { D3D12_SHADER_BYTECODE { pShaderBytecode: blob.GetBufferPointer(), BytecodeLength: blob.GetBufferSize() } }
}

impl Pass {
    pub fn new(device: &ID3D12Device) -> Result<Self, String> {
        let constants = D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: (size_of::<Constants>() / 4) as u32 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let signature = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 1, pParameters: &constants, Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT, ..Default::default() };
        let mut blob = None;
        unsafe { D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None) }.map_err(broke("root signature"))?;
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, bytes_of(&blob.ok_or("no root signature")?)) }.map_err(broke("root signature"))?;
        // One for each point, which has those after it from the same buffer,
        // further on
        let element = |index: u32, format, offset| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: if offset == 0 { s!("AT") } else { s!("STYLE") },
            SemanticIndex: index,
            Format: format,
            InputSlot: index,
            AlignedByteOffset: offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
            InstanceDataStepRate: 1,
        };
        let at = |index| element(index, DXGI_FORMAT_R32G32_FLOAT, 0);
        let layout = [at(0), at(1), at(2), at(3), element(0, DXGI_FORMAT_R32_UINT, 8)];
        let (vertex, pixel) = (compiled(s!("strokes"), s!("vs_5_0"))?, compiled(s!("shown"), s!("ps_5_0"))?);
        let over = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
        formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // Only read while the pipeline's made
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            VS: code_of(&vertex),
            PS: code_of(&pixel),
            BlendState: D3D12_BLEND_DESC { RenderTarget: [over; 8], ..Default::default() },
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() },
            InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: layout.as_ptr(), NumElements: layout.len() as u32 },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            RTVFormats: formats,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let strokes = unsafe { device.CreateGraphicsPipelineState(&desc) }.map_err(broke("pipeline"))?;
        let heap = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() };
        let target = unsafe { device.CreateDescriptorHeap(&heap) }.map_err(broke("target"))?;
        let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.map_err(broke("commands"))?;
        let list: ID3D12GraphicsCommandList = unsafe { device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None) }.map_err(broke("commands"))?;
        unsafe { list.Close() }.map_err(broke("commands"))?;
        Ok(Pass { device: device.clone(), root, strokes, target, list, frames: vec![(allocator, 0, Vec::new())] })
    }

    fn buffer(&self, size: usize, heap: D3D12_HEAP_TYPE) -> Result<ID3D12Resource, String> {
        let properties = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let state = match heap {
            D3D12_HEAP_TYPE_UPLOAD => D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_HEAP_TYPE_READBACK => D3D12_RESOURCE_STATE_COPY_DEST,
            _ => D3D12_RESOURCE_STATE_COMMON,
        };
        let mut buffer: Option<ID3D12Resource> = None;
        unsafe { self.device.CreateCommittedResource(&properties, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut buffer) }.map_err(broke("buffer"))?;
        buffer.ok_or_else(|| "no buffer".into())
    }

    /// `set`'s buffer, made and copied to by the frame that first draws it
    fn ready(&self, set: &Ready, read: &mut Vec<ID3D12Resource>) -> Result<ID3D12Resource, String> {
        let mut kept = set.buffer.lock().unwrap();
        if let Some(buffer) = &*kept {
            return Ok(buffer.clone());
        }
        let points = std::mem::take(&mut *set.written.lock().unwrap());
        let bytes = size_of_val(&*points);
        let written = self.buffer(bytes, D3D12_HEAP_TYPE_UPLOAD)?;
        let mut at = std::ptr::null_mut();
        unsafe {
            written.Map(0, None, Some(&mut at)).map_err(broke("map"))?;
            std::ptr::copy_nonoverlapping(points.as_ptr().cast::<u8>(), at.cast(), bytes);
            written.Unmap(0, None);
        }
        let buffer = if bytes <= SMALL {
            written
        } else {
            let own = self.buffer(bytes, D3D12_HEAP_TYPE_DEFAULT)?;
            unsafe {
                self.list.CopyBufferRegion(&own, 0, &written, 0, bytes as u64);
                self.list.ResourceBarrier(&[moved(&own, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER)]);
            }
            read.push(written);
            own
        };
        *kept = Some(buffer.clone());
        Ok(buffer)
    }

    /// Clears `target`, the swap chain's, to `background` and draws `shown`
    /// at `view` of `size` pixels. `fence` passes `frame` once it's drawn, as
    /// the caller signals after what it draws over it
    pub fn draw(&mut self, queue: &ID3D12CommandQueue, target: &ID3D12Resource, background: [f32; 4], shown: &Shown, view: &View, size: (u32, u32), (fence, frame): (&ID3D12Fence, u64)) -> Result<(), String> {
        let done = unsafe { fence.GetCompletedValue() };
        // What the GPU's done with goes at once
        self.frames.iter_mut().filter(|(_, at, _)| *at <= done).for_each(|(.., read)| read.clear());
        let index = match self.frames.iter().position(|(_, at, _)| *at <= done) {
            Some(index) => index,
            None => {
                let allocator = unsafe { self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.map_err(broke("commands"))?;
                self.frames.push((allocator, 0, Vec::new()));
                self.frames.len() - 1
            }
        };
        let mut read = Vec::new();
        let list = &self.list;
        unsafe {
            self.frames[index].0.Reset().map_err(broke("commands"))?;
            list.Reset(&self.frames[index].0, None).map_err(broke("commands"))?;
            list.ResourceBarrier(&[moved(target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            let into = self.target.GetCPUDescriptorHandleForHeapStart();
            self.device.CreateRenderTargetView(target, None, into);
            list.OMSetRenderTargets(1, Some(&into), false, None);
            list.ClearRenderTargetView(into, &background, None);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&self.strokes);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            list.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size.0 as f32, Height: size.1 as f32, MinDepth: 0.0, MaxDepth: 1.0 }]);
        }
        let mut result = Ok(());
        unsafe { list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 }]) };
        // Each run with others next to it that are drawn alike
        let (mut seen, mut drawn) = (shown.runs.iter().filter(|(_, run)| run.seen(view, size)).peekable(), None);
        let mut constants = None;
        while let Some((index, run)) = seen.next() {
            let set = &shown.sets[*index as usize];
            if drawn != Some(*index) {
                drawn = Some(*index);
                constants = match self.ready(set, &mut read) {
                    Ok(buffer) => {
                        let constants = self.set(set, &buffer, view, size);
                        if !read.contains(&buffer) {
                            read.push(buffer);
                        }
                        Some(constants)
                    }
                    Err(error) => {
                        result = Err(error);
                        None
                    }
                };
            }
            let Some(constants) = &mut constants else { continue };
            let parts = run.parts(constants.scale[0] as f64 * set.scale);
            let mut count = run.count;
            while let Some((_, more)) = seen.next_if(|(next, more)| next == index && more.first == run.first + count && more.parts(constants.scale[0] as f64 * set.scale) == parts) {
                count += more.count;
            }
            unsafe {
                if constants.parts != parts as f32 {
                    constants.parts = parts as f32;
                    self.constants(constants);
                }
                self.list.DrawInstanced(2 * (parts + 1), count, 0, run.first);
            }
        }
        unsafe {
            self.list.ResourceBarrier(&[moved(target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT)]);
            self.list.Close().map_err(broke("commands"))?;
            queue.ExecuteCommandLists(&[Some(self.list.cast().map_err(broke("commands"))?)]);
        }
        (self.frames[index].1, self.frames[index].2) = (frame, read);
        result
    }

    /// Has what's drawn next be of `set`
    fn set(&self, set: &Ready, buffer: &ID3D12Resource, view: &View, size: (u32, u32)) -> Constants {
        let (px, (sx, sy)) = (view.px(size.0) as f64, view.stretch(size));
        let stride = size_of::<Point>() as u32;
        let from = |past: u32| D3D12_VERTEX_BUFFER_VIEW { BufferLocation: unsafe { buffer.GetGPUVirtualAddress() } + (past * stride) as u64, SizeInBytes: set.count.saturating_sub(past) * stride, StrideInBytes: stride };
        unsafe { self.list.IASetVertexBuffers(0, Some(&[from(0), from(1), from(2), from(3)])) };
        Constants {
            scale: [px * sx / set.scale, px * sy / set.scale].map(|s| s as f32),
            offset: [(set.from.0 - view.x) * px * sx, (set.from.1 - view.y) * px * sy].map(|o| o as f32),
            size: [size.0 as f32, size.1 as f32],
            half_width: set.width * view.dpr as f32 / 2.0,
            // None yet, so they're handed over with the first
            parts: 0.0,
            narrowest: width_bits(narrowest(view.zoom)),
            dash: set.dashes.0 * view.dpr as f32,
            gap: set.dashes.1 * view.dpr as f32,
            _pad: 0,
            colors: set.colors,
        }
    }

    unsafe fn constants(&self, constants: &Constants) {
        self.list.SetGraphicsRoot32BitConstants(0, (size_of::<Constants>() / 4) as u32, (constants as *const Constants).cast(), 0);
    }
}

fn moved(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // Only borrowed, for as long as the call
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

#[cfg(test)]
pub mod tests {
    use super::super::present::Device;
    use super::*;

    /// Those `shown` at `view` drawn on black, as RGBA, and how long the GPU
    /// took of it, in ms, the second time
    pub fn drawn(shown: &Shown, view: &View, size: (u32, u32)) -> (Vec<u8>, f64) {
        let device = Device::open().unwrap().device;
        let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&Default::default()) }.unwrap();
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let mut pass = Pass::new(&device).unwrap();
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: size.0 as u64,
            Height: size.1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let mut target: Option<ID3D12Resource> = None;
        unsafe { device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut target) }.unwrap();
        let target = target.unwrap();
        let mut took = 0.0;
        for frame in 1..=3 {
            let start = std::time::Instant::now();
            pass.draw(&queue, &target, [0.0, 0.0, 0.0, 1.0], shown, view, size, (&fence, frame)).unwrap();
            unsafe {
                queue.Signal(&fence, frame).unwrap();
                fence.SetEventOnCompletion(frame, Default::default()).unwrap();
            }
            took = start.elapsed().as_secs_f64() * 1000.0;
        }
        let pitch = (size.0 * 4).next_multiple_of(256);
        let back = pass.buffer((pitch * size.1) as usize, D3D12_HEAP_TYPE_READBACK).unwrap();
        let mut rgba = Vec::with_capacity((size.0 * size.1 * 4) as usize);
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let from = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&target), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 } };
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R8G8B8A8_UNORM, Width: size.0, Height: size.1, Depth: 1, RowPitch: pitch } };
            let to = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&back), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint } };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            queue.Signal(&fence, 9).unwrap();
            fence.SetEventOnCompletion(9, Default::default()).unwrap();
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            for y in 0..size.1 {
                rgba.extend_from_slice(std::slice::from_raw_parts(at.cast::<u8>().add((y * pitch) as usize), size.0 as usize * 4));
            }
            back.Unmap(0, None);
        }
        (rgba, took)
    }

    const WHITE: u32 = 0xffff_ffff;
    const DIM: u32 = 0xff45_3f4f;

    /// Layers' outlines and their strokes', as Figma has them at `zoom`: each
    /// a box, how wide its stroke is, and how far that's out of it
    fn page(zoom: f64, layers: &[([f32; 4], f32, f32)]) -> Set {
        let mut set = Set::new(zoom, (0.0, 0.0));
        let mut boxes = |color: u32, boxes: &[[f32; 4]]| {
            let first = set.points.len() as u32;
            for (i, [left, top, right, bottom]) in boxes.iter().enumerate() {
                let mut corners = vec![[left, top], [right, top], [right, bottom], [left, bottom], [left, top]];
                if i == 1 {
                    corners.reverse();
                }
                for (nth, [x, y]) in corners.iter().enumerate() {
                    set.points.push(Point { at: [**x * zoom as f32, **y * zoom as f32], style: if nth < 4 { LINE } else { 0 } });
                }
            }
            let shape = set.shape(first, color);
            set.shapes.push(shape);
        };
        for &(layer, width, out) in layers {
            let grown = |by: f32| [layer[0] - by, layer[1] - by, layer[2] + by, layer[3] + by];
            if width > 0.0 && out.max(width - out) * zoom as f32 >= SHOWS {
                boxes(DIM, &[grown(out), grown(out - width)]);
            }
            boxes(WHITE, &[layer]);
        }
        set
    }

    fn square(x: f32, y: f32, size: f32) -> [f32; 4] {
        [x, y, x + size, y + size]
    }

    /// A page gone over in cells of `boxes`, as it is at `zoom` at most
    fn gone_over(kept: &mut Kept, layers: &[([f32; 4], f32, f32)], boxes: &[[f64; 4]], keep: bool) {
        for &r#box in boxes {
            for (step, zoom) in [(1, 1.0 / 32.0), (2, 0.25), (2, 0.5), (3, 1.0)] {
                kept.part(page(zoom, layers), &Whole { ox: 0.0, oy: 0.0, scale: zoom, dpr: 1.0, step, r#box, keep });
            }
        }
    }

    fn whole(layers: &[([f32; 4], f32, f32)]) -> Kept {
        let mut kept = Kept::default();
        kept.part(page(1.0 / 32.0, layers), &Whole { ox: 0.0, oy: 0.0, scale: 1.0 / 32.0, dpr: 1.0, step: 0, r#box: [-1e4, -1e4, 1e4, 1e4], keep: false });
        kept
    }

    /// The bounds of those kept that show at `zoom`, in order
    fn at_zoom(kept: &Kept, zoom: f32) -> Vec<(u32, [i32; 4])> {
        let shapes = kept.parts.iter().flat_map(|part| &part.shapes).filter(|shape| shape.width >= narrowest(zoom as f64));
        let mut all: Vec<_> = shapes.map(|shape| (shape.color, shape.bounds.map(|at| (at * 4.0).round() as i32))).collect();
        all.sort_unstable();
        all
    }

    /// Squares with no stroke, and with ones in, out of and across them
    const LAYERS: [([f32; 4], f32, f32); 5] =
        [([0.0, 0.0, 100.0, 100.0], 0.0, 0.0), ([200.0, 0.0, 300.0, 100.0], 6.0, 0.0), ([400.0, 0.0, 500.0, 100.0], 10.0, 10.0), ([600.0, 0.0, 700.0, 100.0], 12.0, 6.0), ([2000.0, 0.0, 2300.0, 300.0], 50.0, 0.0)];
    const CELLS: [[f64; 4]; 2] = [[-100.37, -100.0, 449.37, 400.0], [449.37, -100.0, 3000.0, 400.0]];

    #[test]
    fn strokes_are_outlined_from_the_zoom_figma_has_them() {
        let mut kept = whole(&LAYERS);
        assert_eq!(at_zoom(&kept, 1.0).len(), LAYERS.len(), "before they're gone over");
        gone_over(&mut kept, &LAYERS, &CELLS, true);
        for zoom in [0.01, 0.07, 0.09, 0.2, 0.3, 0.39, 0.41, 0.6, 0.65, 0.68, 0.9, 1.0] {
            let mut figma: Vec<_> = page(zoom, &LAYERS).shapes.iter().map(|shape| (shape.color, shape.bounds.map(|at| (at * 4.0).round() as i32))).collect();
            figma.sort_unstable();
            assert_eq!(at_zoom(&kept, zoom as f32), figma, "at {zoom}");
        }
        // And again, each once
        let once = at_zoom(&kept, 1.0);
        gone_over(&mut kept, &LAYERS, &CELLS, false);
        assert_eq!(at_zoom(&kept, 1.0), once);
    }

    #[test]
    fn a_stroke_shows_at_the_zoom_it_was_first_seen_at() {
        for dpr in [1.0, 1.2, 1.25, 1.5, 1.75, 2.0] {
            for zoom in [0.25, 0.5, 1.0, 2.0, 4.0] {
                // As the frame gives it, and as the view has it
                let seen = (zoom as f32 * dpr as f32) as f64 / dpr;
                let layers = [(square(0.0, 0.0, 100.0), 0.0, 0.0)];
                let mut set = page(seen, &layers);
                set.strokes(&[(0, (seen / 2.0) as f32, seen as f32)]);
                let (width, bits) = (set.shapes[0].width, set.points[0].style & 0xffff);
                let shows = |zoom: f64| (width >= narrowest(zoom), bits >= width_bits(narrowest(zoom)));
                assert_eq!((shows(zoom), shows(seen)), ((true, true), (true, true)), "{zoom} at {dpr}");
                assert_eq!(shows(zoom / 2.0), (false, false), "{zoom} at {dpr}, from further out");
            }
        }
    }

    /// What's drawn of those kept, from the lowest up
    fn drawn_in_order(kept: &mut Kept) -> Vec<(u32, [i32; 4])> {
        let far = Place { scale: 1.0, origin: (1e6, 1e6), size: (10.0, 10.0), dpr: 1.0 };
        let shown = kept.shown(far).unwrap();
        let of = |shape: &Shape| (shape.color, shape.bounds.map(|at| (at * 4.0).round() as i32));
        let runs = shown.runs.iter().flat_map(|(set, run)| kept.parts[*set as usize].shapes.iter().filter(move |shape| shape.first >= run.first && shape.first < run.first + run.count));
        runs.map(of).collect()
    }

    #[test]
    fn outlines_lie_over_each_other_as_figma_has_them() {
        // Ones that go through both cells, between those of either
        let mut layers = vec![(square(0.0, 0.0, 900.0), 0.0, 0.0)];
        for i in 0..40 {
            let at = (i * 7 % 40) as f32 * 20.0;
            layers.push((square(at, at / 2.0, 30.0 + i as f32), (i % 3) as f32 * 4.0, 0.0));
        }
        let figma = |layers: &[([f32; 4], f32, f32)]| page(1.0, layers).shapes.iter().map(|shape| (shape.color, shape.bounds.map(|at| (at * 4.0).round() as i32))).collect::<Vec<_>>();
        let cells = [[-100.37, -100.0, 449.37, 1000.0], [449.37, -100.0, 3000.0, 1000.0]];
        let mut kept = whole(&layers);
        gone_over(&mut kept, &layers, &cells, true);
        assert_eq!(drawn_in_order(&mut kept), figma(&layers));
        // One to the top, one to the bottom, and a new one between
        let (up, down) = (layers.remove(5), layers.pop().unwrap());
        layers.push(up);
        layers.insert(0, down);
        layers.insert(12, (square(440.0, 10.0, 15.0), 0.0, 0.0));
        gone_over(&mut kept, &layers, &cells, false);
        assert_eq!(drawn_in_order(&mut kept), figma(&layers));
    }

    #[test]
    fn dashed_boxes_are_kept_with_the_rest() {
        let with_boxes = |zoom: f64, boxes: &[[f32; 4]]| {
            let mut set = page(zoom, &LAYERS);
            let mut lines = Vec::new();
            for [left, top, right, bottom] in boxes {
                let corners = [(left, top), (right, top), (right, bottom), (left, bottom), (left, top)].map(|(x, y)| skia_safe::Point::new(x * zoom as f32, y * zoom as f32));
                lines.extend(corners.windows(2).map(|side| (side[0], side[1], skia_safe::Color4f::new(1.0, 1.0, 1.0, 0.9))));
            }
            set.dashed(&lines, (4.0, 3.0)).unwrap();
            set
        };
        // The second's as big as the first layer
        let boxes = [[20.0, 20.0, 480.0, 90.0], [0.0, 0.0, 100.0, 100.0]];
        let mut kept = Kept::default();
        let part = |step, scale, r#box| Whole { ox: 0.0, oy: 0.0, scale, dpr: 1.0, step, r#box, keep: true };
        kept.part(with_boxes(1.0 / 32.0, &boxes), &part(0, 1.0 / 32.0, [-1e4, -1e4, 1e4, 1e4]));
        let dashed = |kept: &Kept| {
            let mut all: Vec<_> = kept.parts.iter().flat_map(|part| &part.shapes).filter(|shape| shape.dashed).map(|shape| (shape.rank, shape.count, shape.bounds.map(|at| at.round()), shape.width)).collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            all.into_iter().map(|(_, count, bounds, width)| (count, bounds, width)).collect::<Vec<_>>()
        };
        let all = boxes.map(|at| (5, at, f32::INFINITY));
        assert_eq!(dashed(&kept), all);
        for cell in CELLS {
            for (step, zoom) in [(1, 1.0 / 32.0), (2, 0.25), (2, 0.5), (3, 1.0)] {
                kept.part(with_boxes(zoom, &boxes), &part(step, zoom, cell));
            }
        }
        assert_eq!(dashed(&kept), all, "gone over");
        // Over all others, as Figma draws them
        let most = kept.parts.iter().flat_map(|part| &part.shapes).filter(|shape| !shape.dashed).map(|shape| shape.rank).fold(f64::MIN, f64::max);
        assert!(kept.parts.iter().flat_map(|part| &part.shapes).filter(|shape| shape.dashed).all(|shape| shape.rank > most));
    }

    #[test]
    fn a_change_takes_the_place_of_what_was_in_view() {
        let mut kept = whole(&LAYERS);
        gone_over(&mut kept, &LAYERS, &CELLS, true);
        // The first goes down, in view, and the last, which isn't
        let mut layers = LAYERS;
        layers[0].0 = square(0.0, 150.0, 100.0);
        layers[4].0 = square(2000.0, 900.0, 300.0);
        let place = Place { scale: 0.5, origin: (0.0, 0.0), size: (500.0, 200.0), dpr: 1.0 };
        let shown = place.shown();
        let mut own = page(0.5, &layers);
        own = own.only(|shape| shape.meets([shown.left, shown.top, shown.right, shown.bottom]));
        kept.own(own, place, true);
        let id = |kept: &mut Kept, place| kept.shown(place).unwrap().id();
        assert_eq!(id(&mut kept, place), id(&mut kept, place));
        let moved = Place { origin: (-10.0, 0.0), ..place };
        assert_ne!(id(&mut kept, place), id(&mut kept, moved));
        let has = |kept: &Kept, at: [f32; 4]| at_zoom(kept, 1.0).contains(&(WHITE, at.map(|at| at as i32 * 4)));
        assert_eq!([LAYERS[0].0, layers[0].0, LAYERS[4].0, layers[4].0].map(|at| has(&kept, at)), [false, true, true, false]);
        // The one stroke wide enough, which is out of view
        assert_eq!(at_zoom(&kept, 0.1).len(), LAYERS.len() + 1);
        gone_over(&mut kept, &layers, &[[-100.37, -100.0, 449.37, 400.0], [449.37, -100.0, 3000.0, 2000.0]], false);
        assert_eq!(at_zoom(&kept, 1.0), at_zoom(&{ let mut new = whole(&layers); gone_over(&mut new, &layers, &[[-1e4, -1e4, 1e4, 1e4]], true); new }, 1.0));
    }

    #[test]
    fn what_a_frame_clips_stays_as_it_goes_out_of_view() {
        let mut kept = whole(&LAYERS);
        // Figma leaves the second out of the cell, as what clips it isn't in
        // view
        let less = [LAYERS[0], LAYERS[2]];
        gone_over(&mut kept, &less, &CELLS[..1], true);
        assert!(at_zoom(&kept, 1.0).contains(&(WHITE, LAYERS[1].0.map(|at| at as i32 * 4))));
        gone_over(&mut kept, &less, &CELLS[..1], false);
        assert!(!at_zoom(&kept, 1.0).contains(&(WHITE, LAYERS[1].0.map(|at| at as i32 * 4))), "once it may have changed");
    }
}
