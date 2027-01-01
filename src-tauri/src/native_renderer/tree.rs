//! Draws Figma's own scene: the render tree its main thread sends its render
//! worker every frame (see rt.rs), handed over by page_hook.js as each frame
//! goes. Unlike the plugin API's scene, it's every file Figma can show, the
//! moment it changes, already laid out: text as outlines, strokes widened,
//! effects as the steps Figma's renderer takes
//!
//! `Tree` keeps the scene and what's worked out from it once, as nodes never
//! change: a new node replaces one that would, and its parents up to a new
//! root. `Tree::units` splits the scene into the units tiles are drawn from,
//! `Drawer` draws a node and what's under it

use std::sync::{Mutex, RwLock};
use crate::native_renderer::fast::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use serde::Deserialize;
use skia_safe::canvas::{SaveLayerFlags, SaveLayerRec};
use skia_safe::gradient::{shaders as gradients, Colors, Gradient, Interpolation};
use skia_safe::{
    color_filters, image_filters, BlendMode, Blender, Canvas, ClipOp, Color4f, ColorChannel, Data, FilterMode, Matrix, MipmapMode, Paint, Path, Picture,
    PictureRecorder, Point, RRect, Rect, SamplingOptions, TileMode,
};

use super::adjust::Adjust;
use super::draw::{self, Counts, Img, Kit, Rgba, MAX_SIGMA};
use super::rt::{self, Forest, IdMap, MaskOpType, Mix, Node, Op, PaintType, Schema};
use super::spatial;
use super::vello_blur::GlassLook;

/// Dev tools (see `Painter::probe`): what the drawer leaves out, to time
/// what each kind of thing costs. 1 masks drawn as their content alone, 2
/// blends and opacity without layers, 4 blurs left out, 8 silhouettes left
/// out, 16 paths drawn without smoothed edges, 32 no paths drawn
pub static SKIP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Dev tools: masks drawn as layers and as clips, blend layers, blur
/// layers, silhouette layers, paths drawn and their points
pub static COUNTED: [std::sync::atomic::AtomicU64; 7] = [const { std::sync::atomic::AtomicU64::new(0) }; 7];

/// `path` in lines, a fiftieth of a pixel off it at most at `scale` pixels a
/// unit. Skia cuts a small curve whose edges it doesn't smooth into so few
/// that pixels by it are on the wrong side
fn flat(path: &Path, scale: f32) -> Path {
    use skia_safe::PathVerb;
    let mut out = skia_safe::PathBuilder::new();
    out.set_fill_type(path.fill_type());
    for rec in path.iter() {
        let points = rec.points();
        match rec.verb() {
            PathVerb::Move => {
                out.move_to(points[0]);
            }
            PathVerb::Line => {
                out.line_to(points[1]);
            }
            PathVerb::Close => {
                out.close();
            }
            verb => {
                let length: f32 = points.windows(2).map(|ends| (ends[1] - ends[0]).length()).sum();
                let parts = ((length * scale).sqrt() * 3.0).ceil().clamp(1.0, 256.0) as usize;
                for part in 1..=parts {
                    let t = part as f32 / parts as f32;
                    let s = 1.0 - t;
                    let shares = match verb {
                        PathVerb::Cubic => [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t],
                        PathVerb::Conic => [s * s, 2.0 * s * t * rec.conic_weight(), t * t, 0.0],
                        _ => [s * s, 2.0 * s * t, t * t, 0.0],
                    };
                    let at = points.iter().zip(shares).fold(Point::default(), |at, (point, share)| at + *point * share);
                    out.line_to(at * (1.0 / shares.iter().sum::<f32>()));
                }
            }
        }
    }
    out.detach()
}

/// `path`, of lines, with those straight across or down that `to` puts right
/// on the middles of a row or column of texels moved up or left by the least
/// Skia tells apart. A GPU has those texels in a shape at its left and top and
/// not at its right and bottom, and Skia on the CPU the other way around
fn off_middles(path: &Path, to: &Matrix) -> Path {
    use skia_safe::PathVerb;
    if !to.is_scale_translate() {
        return path.clone();
    }
    let middle = |at: f32, next: f32| (at - next).abs() < 1.0 / 256.0 && (at - at.floor() - 0.5).abs() < 1.0 / 256.0;
    let least = Point::new(1.0 / 64.0 / to.scale_x(), 1.0 / 64.0 / to.scale_y());
    let mut contours: Vec<Vec<Point>> = Vec::new();
    for rec in path.iter() {
        match rec.verb() {
            PathVerb::Move => contours.push(vec![rec.points()[0]]),
            PathVerb::Line => contours.last_mut().into_iter().for_each(|contour| contour.push(rec.points()[1])),
            _ => {}
        }
    }
    let mut out = skia_safe::PathBuilder::new();
    out.set_fill_type(path.fill_type());
    for contour in contours {
        let mut moved = contour.clone();
        for i in 0..contour.len() {
            let next = (i + 1) % contour.len();
            let (at, to) = (to.map_point(contour[i]), to.map_point(contour[next]));
            if middle(at.x, to.x) {
                moved[i].x = contour[i].x - least.x;
                moved[next].x = contour[next].x - least.x;
            }
            if middle(at.y, to.y) {
                moved[i].y = contour[i].y - least.y;
                moved[next].y = contour[next].y - least.y;
            }
        }
        out.add_polygon(&moved, true);
    }
    out.detach()
}

/// `path` with no more detail than `tolerance` shows: segments shorter
/// than it, and curves within it of a line, as lines, or left out
fn coarse(path: &Path, tolerance: f32) -> Path {
    use skia_safe::PathVerb;
    let mut out = skia_safe::PathBuilder::new();
    out.set_fill_type(path.fill_type());
    let mut last = Point::default();
    let far = |a: Point, b: Point| (a.x - b.x).abs().max((a.y - b.y).abs()) >= tolerance;
    for rec in path.iter() {
        let points = rec.points();
        match rec.verb() {
            PathVerb::Move => {
                last = points[0];
                out.move_to(last);
            }
            PathVerb::Close => {
                out.close();
            }
            verb => {
                let end = *points.last().unwrap_or(&last);
                let (mut left, mut top, mut right, mut bottom) = (end.x, end.y, end.x, end.y);
                for point in points {
                    left = left.min(point.x);
                    top = top.min(point.y);
                    right = right.max(point.x);
                    bottom = bottom.max(point.y);
                }
                let small = right - left < tolerance * 2.0 && bottom - top < tolerance * 2.0;
                if verb == PathVerb::Line || small {
                    if far(end, last) {
                        out.line_to(end);
                        last = end;
                    }
                    continue;
                }
                match verb {
                    PathVerb::Quad => out.quad_to(points[1], points[2]),
                    PathVerb::Conic => out.conic_to(points[1], points[2], rec.conic_weight()),
                    _ => out.cubic_to(points[1], points[2], points[3]),
                };
                last = end;
            }
        }
    }
    out.detach()
}

/// Dev tools: nodes under this many device pixels left out, and layers
/// under this many drawn without their layer, as f32 bits
pub static SMALL: [std::sync::atomic::AtomicU32; 2] = [const { std::sync::atomic::AtomicU32::new(0) }; 2];

fn small(which: usize) -> f32 {
    f32::from_bits(SMALL[which].load(std::sync::atomic::Ordering::Relaxed))
}

fn skip(bit: u32) -> bool {
    SKIP.load(std::sync::atomic::Ordering::Relaxed) & bit != 0
}

fn count(what: usize, n: u64) {
    COUNTED[what].fetch_add(n, std::sync::atomic::Ordering::Relaxed);
}

/// A frame's layout guides, which Figma's renderer gets only as triangles in
/// its main thread's memory, so page.js reads them
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Guides {
    /// The frame, and what's shown of it by those it's in that clip: left,
    /// top, width and height on the canvas
    pub frame: [f64; 4],
    pub clip: [f64; 4],
    pub grids: Vec<Grid>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Grid {
    pub kind: Kind,
    #[serde(default)]
    pub align: Align,
    /// Columns or rows, or as many as there's room for
    #[serde(default)]
    pub count: Option<f64>,
    #[serde(default)]
    pub gutter: f64,
    #[serde(default)]
    pub offset: f64,
    /// Of a square of the grid, or a column or row that isn't stretched
    #[serde(default)]
    pub size: f64,
    /// Straight RGBA, 0 to 1
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Kind {
    Grid,
    Columns,
    Rows,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Align {
    #[default]
    Min,
    Center,
    Max,
    Stretch,
}

/// What page_hook.js sends with each frame, ahead of its forest
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Header {
    pub session: String,
    pub seq: u64,
    /// 0 for a whole scene, 1 for what changed
    pub mode: u32,
    pub root: u32,
    /// What's drawn over `root`, where Figma draws the scene in parts
    #[serde(default)]
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub released: Vec<u32>,
    /// Figma's canvas to device pixels: `pixel = point · scale + offset`
    pub ox: f64,
    pub oy: f64,
    pub scale: f64,
    pub dpr: f64,
    /// What Figma clears its canvas to, straight RGBA, 0 to 1
    #[serde(default)]
    pub bg: [f32; 4],
    /// 0 none, 1 Figma's light checkerboard, 2 its dot grid, 3 its dark one
    #[serde(default)]
    pub checker: u32,
    #[serde(default)]
    pub grid: bool,
    /// Pixels a unit Figma's pixel preview shows, or 0
    #[serde(default)]
    pub preview: f64,
    /// Outline mode's background, 0xRRGGBB, or -1
    #[serde(default = "no_outline")]
    pub outline: f64,
    /// Where its outlines are: 0 among what's drawn over the canvas, 1 there
    /// but for `outlines.rs` to draw, 2 those had of the page before
    #[serde(default)]
    pub outlines: u32,
    /// Whether they're newer than those had of the page
    #[serde(default)]
    pub patch: bool,
    /// Its outlines alone, of a view not to be shown, for the frames after
    #[serde(default)]
    pub whole: Option<Whole>,
    /// Figma's canvas in the tab, in CSS pixels
    pub cx: f64,
    pub cy: f64,
    pub cw: f64,
    pub ch: f64,
    #[serde(default)]
    pub visible: bool,
    /// When the page sent it, in ms since 1970
    #[serde(default)]
    pub at: f64,
    /// Bytes of what Figma draws over the canvas, after the forest
    #[serde(default)]
    pub ui: usize,
    /// The layout guides shown, where they're not as in the frame before
    #[serde(default)]
    pub guides: Option<Vec<Guides>>,
    /// For tracing: what the page went through since the frame before, see
    /// `pageLog` in page_hook.js
    #[serde(default)]
    pub page: Option<serde_json::Value>,
}

/// How Figma drew a frame that isn't shown, for the page's outlines, as `ox`,
/// `oy`, `scale` and `dpr` of `Header`
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Whole {
    pub ox: f64,
    pub oy: f64,
    pub scale: f64,
    pub dpr: f64,
    /// 0 for all of the page's but those of strokes, 1 for a cell's from as
    /// far out, 2 for it closer up, 3 for it as close up as it's had, with
    /// those of strokes, and 4 for none
    pub step: u32,
    /// The left, top, right and bottom of what it's had for
    pub r#box: [f64; 4],
    /// Nothing's changed there since the last
    pub keep: bool,
}

/// A part of the scene Figma draws apart, for it to move without the scene
/// being sent again: a frame as it's dragged or an auto layout's item as it
/// slides, and what's over it
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Layer {
    pub root: u32,
    /// How far it's from where its nodes put it
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
    /// Nodes that clip it, where they are
    #[serde(default)]
    pub masks: Vec<u32>,
}

fn no_outline() -> f64 {
    -1.0
}

/// A frame as the page sends it: a little-endian u32 length, that much
/// JSON (`Header`), the forest, then what Figma draws over the canvas
/// (`uiCommands`, see overlay.rs)
pub struct Frame {
    pub header: Header,
    /// The tab it came from
    pub tab: String,
    /// Has no images fetched till it's taken in, see `Requests::hold`
    pub hold: Option<super::render::Hold>,
    body: Vec<u8>,
    start: usize,
    /// What was made of it before it's taken in, see `Ahead`
    pub ahead: Option<Ahead>,
}

/// What's made of a frame with a whole scene away from the thread that
/// draws, which a big one held up for over a tenth of a second
#[derive(Default)]
pub struct Ahead {
    /// As told whether it's the last one again
    pub sum: Option<(usize, u64)>,
    /// None where it's that, or can't be made without the scene before
    pub whole: Option<WholeScene>,
}

/// A whole scene's nodes, and hashes of what they draw
pub struct WholeScene {
    forest: Forest,
    applied: rt::Applied,
    owns: IdMap<u32, (u64, u64)>,
    contents: IdMap<u32, u64>,
    schema: &'static Schema,
}

impl WholeScene {
    pub fn of(frame: &Frame) -> Result<WholeScene, String> {
        let schema = Schema::current();
        let mut forest = Forest::new();
        let applied = forest.apply(frame.forest(), 0, &frame.header.released, schema)?;
        let (mut owns, mut contents) = (IdMap::default(), IdMap::default());
        let made = own_hashes(applied.new_nodes.iter().filter_map(|&id| Some((id, forest.get(id)?, None))).collect());
        owns.extend(made);
        hash(&forest, &applied.new_nodes, &owns, &mut contents);
        Ok(WholeScene { forest, applied, owns, contents, schema })
    }
}

impl Frame {
    pub fn parse(body: Vec<u8>) -> Result<Frame, String> {
        let length = u32::from_le_bytes(body.get(..4).ok_or("no header")?.try_into().unwrap()) as usize;
        let end = 4usize.checked_add(length).filter(|&end| end <= body.len()).ok_or("header past the end")?;
        let header: Header = serde_json::from_slice(&body[4..end]).map_err(|error| error.to_string())?;
        if header.ui > body.len() - end {
            return Err("overlay past the end".into());
        }
        Ok(Frame { header, tab: String::new(), hold: None, body, start: end, ahead: None })
    }

    /// The bytes it was parsed from
    pub fn into_body(self) -> Vec<u8> {
        self.body
    }

    pub fn forest(&self) -> &[u8] {
        &self.body[self.start..self.body.len() - self.header.ui]
    }

    pub fn ui(&self) -> &[u8] {
        &self.body[self.body.len() - self.header.ui..]
    }

    /// Where the frame shows the canvas
    pub fn place(&self) -> super::overlay::Place {
        let h = &self.header;
        super::overlay::Place { scale: h.scale, origin: (h.ox, h.oy), size: (h.cw * h.dpr, h.ch * h.dpr), dpr: h.dpr }
    }

    /// Whether the frame changes the scene, rather than only what's over
    /// it or the view: a whole scene, nodes let go, or more than a reference
    /// to the root as it was
    pub fn edits(&self) -> bool {
        self.header.mode == 0 || !self.header.released.is_empty() || self.forest().len() > 16
    }

    /// The view Figma drew this frame at
    pub fn view(&self) -> super::render::View {
        let h = &self.header;
        let scale = h.scale.max(1e-9);
        let mut view = super::render::View {
            x: -h.ox / scale,
            y: -h.oy / scale,
            w: 0.0,
            h: 0.0,
            zoom: scale / h.dpr.max(1e-9),
            cx: h.cx,
            cy: h.cy,
            cw: h.cw,
            ch: h.ch,
            dpr: h.dpr,
            page: String::new(),
            visible: h.visible,
            preview: h.preview,
            grid: h.grid,
            outline: h.outline,
        };
        // Over the canvas's pixels, so a pixel is `scale` a unit exactly
        let (w, h) = view.canvas();
        view.w = w as f64 / scale;
        view.h = h as f64 / scale;
        view
    }
}

/// Whether what's in an `op` shows only where it's drawn, so what's
/// outside where it can show needn't be drawn. Blurs widen that
pub(super) fn keeps_place(op: Op) -> bool {
    matches!(
        op,
        Op::Group
            | Op::StaticTransformBinding
            | Op::Mask
            | Op::Glass
            | Op::Blend
            | Op::Blur
            | Op::OcclusionScope
            | Op::HardMaskWithColor
            | Op::Fill
            | Op::FillStroke
            | Op::FillGlyphs
            | Op::SpatialPlane
    )
}

/// What's worked out once for a node and what's under it
#[derive(Clone, Copy)]
pub(super) struct Info {
    /// Where it draws, in the space it's drawn in
    pub(super) bounds: Option<Rect>,
    /// Where Figma takes it to draw, which what glass shows ends at. Its
    /// blurs reach a little past that
    pub(super) reach: Option<Rect>,
    /// Nodes under it, itself included, counting shared ones each time
    pub(super) count: u32,
    /// Points of the paths under it, counted the same way
    points: u32,
    /// Draws with a blend mode that reaches what's drawn before it
    pub(super) blends: bool,
    /// Has glass or a background blur, which the page's color may show in
    pub(super) on_page: bool,
    /// Has a custom effect, drawn as Figma's canvas draws it at its zoom
    custom: bool,
    /// Has a blur or grain, which draw past what they're of
    pub(super) spreads: bool,
    /// Has an image or video fill, or may
    pub images: bool,
    /// Has a pattern fill
    patterns: bool,
    /// Has glass
    glass: bool,
    /// Has a plane drawn with a perspective
    perspective: bool,
    /// A plane under it drawn with a perspective blends with what's drawn
    /// before it, outside this
    seeps: bool,
    /// One does under it and no further than this, so where Skia draws
    /// what has a perspective, it draws all of this
    pub(super) alone: bool,
    /// The depth it was worked out from, when what's under it went past
    /// `DEPTH` there: it's only kept for asking from as deep or deeper
    cut: Option<u8>,
}

/// A unit tiles are drawn from: node `id` drawn with `at`, inside `clips`
#[derive(Clone)]
pub struct Place {
    pub id: u32,
    pub at: Matrix,
    pub clips: Clips,
}

/// What a unit's clipped to, shared by those in the same clips. Nothing's
/// counted for one in none, as tens of thousands of a big file's are
#[derive(Clone, Default)]
pub struct Clips(Option<Arc<[Clip]>>);

impl Clips {
    fn of(clips: &[Clip]) -> Self {
        Clips((!clips.is_empty()).then(|| clips.into()))
    }

    /// Whether `other`'s are these, not only the same
    pub fn shares(&self, other: &Clips) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl std::ops::Deref for Clips {
    type Target = [Clip];
    fn deref(&self) -> &[Clip] {
        self.0.as_deref().unwrap_or_default()
    }
}

/// A clip units are drawn in: the fill node whose outline it is, where it's
/// drawn, and whether it's of a mask Figma draws what it keeps of in a layer
/// of its own, see `Tree::clips_as_box`
pub type Clip = (u32, Matrix, bool);

/// An opaque border inside a shape, see `Tree::border`
pub struct Border {
    /// The shape's outline, by its content, and where it is
    pub of: u64,
    pub at: Matrix,
    /// The outline that far in, in the shape's space
    pub under: Path,
    /// What of it shows in what's under it
    pub key: u64,
}

/// See `Tree::look`
pub struct Look {
    pub what: u64,
    pub at: Vec<[f32; 6]>,
    /// The scale and turn of those that have no place of their own
    pub scales: Vec<[f32; 4]>,
    /// How many of `at`, first, are its clips'
    pub clips: usize,
}

impl Look {
    /// Whether `self` and `other` draw the same but for a float's last bits
    pub fn same(&self, other: &Look) -> bool {
        fn near<'a>(all: impl Iterator<Item = &'a f32>, others: impl Iterator<Item = &'a f32>) -> bool {
            all.zip(others).all(|(a, b)| (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0))
        }
        self.what == other.what
            && (self.at.len(), self.scales.len()) == (other.at.len(), other.scales.len())
            && near(self.at.iter().flatten(), other.at.iter().flatten())
            && near(self.scales.iter().flatten(), other.scales.iter().flatten())
    }

    /// How far `other` is moved to draw just what `self` does, where all
    /// it draws is moved alike and nothing else changes, as what's dragged
    /// is, and what moves aside for it in an auto layout, and whether any
    /// clip it's in stays where it was, as one around what it's dragged in
    pub fn moved(&self, other: &Look) -> Option<((f32, f32), bool)> {
        if self.what != other.what || self.at.len() != other.at.len() || self.scales.len() != other.scales.len() || self.clips != other.clips {
            return None;
        }
        let near = |a: f32, b: f32, by: f32| (a - b).abs() <= by * 1e-6 * a.abs().max(b.abs()).max(1.0);
        if !self.scales.iter().flatten().zip(other.scales.iter().flatten()).all(|(a, b)| near(*a, *b, 1.0)) {
            return None;
        }
        let mut by: Option<(f32, f32, f32)> = None;
        for (a, b) in self.at.iter().zip(&other.at).skip(self.clips) {
            if ![0, 1, 3, 4].into_iter().all(|i| near(a[i], b[i], 1.0)) {
                return None;
            }
            let (x, y) = (a[2] - b[2], a[5] - b[5]);
            let size = a[2].abs().max(b[2].abs()).max(a[5].abs()).max(b[5].abs());
            match by {
                None => by = Some((x, y, size)),
                Some((bx, by, was)) => {
                    let size = size.max(was);
                    if !near(x + size, bx + size, 4.0) || !near(y + size, by + size, 4.0) {
                        return None;
                    }
                }
            }
        }
        let (x, y, size) = by.filter(|&(x, y, _)| x != 0.0 || y != 0.0)?;
        let mut stays = false;
        for (a, b) in self.at.iter().zip(&other.at).take(self.clips) {
            if ![0, 1, 3, 4].into_iter().all(|i| near(a[i], b[i], 1.0)) {
                return None;
            }
            let size = size.max(a[2].abs()).max(b[2].abs()).max(a[5].abs()).max(b[5].abs());
            if near(a[2] - b[2] + size, x + size, 4.0) && near(a[5] - b[5] + size, y + size, 4.0) {
                continue;
            }
            if near(a[2], b[2], 4.0) && near(a[5], b[5], 4.0) {
                stays = true;
                continue;
            }
            return None;
        }
        Some(((x, y), stays))
    }
}

/// See `Tree::worn`
pub struct Worn {
    pub node: u32,
    pub what: u64,
    pub by: Wear,
    /// What draws it, but for how it's placed in a view
    pub at: Matrix,
}

pub enum Wear {
    Opacity(f32),
    Blur(f32),
}

#[derive(Clone)]
pub struct TreeUnit {
    /// Stays the same while the unit does, as its node never changes
    pub key: usize,
    pub place: Place,
    pub bounds: Rect,
    pub blends: bool,
    /// The page's color may show in it
    pub on_page: bool,
    pub custom: bool,
    /// The key of the unit the units made last had that's split now into
    /// this and others, when what it's split into draws all it drew, the
    /// same: what drew it is the same and where, split only where that's
    /// drawn the same in parts, with nothing that blends
    pub regroups: Option<usize>,
    /// Draws, where it did, what was part of a unit the units made last
    /// had whose node has gone since, see `Tree::resplit`
    pub kept_part: bool,
    /// What its node draws, see `Tree::content`
    pub content: u64,
}

/// What `Tree::expand` tells `TreeUnit::regroups` by: the units made last,
/// see `Tree::last_units`, and the keys of those split now into what
/// doesn't draw all they drew the same. And what it made of subtrees last,
/// see `Made`, with what it's made of them so far
struct Regrouping<'a> {
    last: &'a IdMap<u64, usize>,
    broken: crate::native_renderer::fast::HashSet<usize>,
    made: Made,
    subtrees: IdMap<u64, Subtree>,
    /// How many nodes so far were hot or given an owner, and the keys
    /// looked for in `last`, which a subtree made goes by
    hot: usize,
    owned: usize,
    keys: Vec<u64>,
    /// The clips units are made in now, once a unit's made in them
    shared: Option<Clips>,
}

/// What `Tree::units` made last of each subtree split into units, by its
/// node and where it's drawn, for the same subtree there to make the same
/// units again without walking it: walking all of a big file's tree took
/// milliseconds each frame of an edit
#[derive(Default)]
struct Made {
    /// The node each of `units` is of, apart from them, as they're all looked
    /// through for the few an edit lets go of
    ids: Vec<u32>,
    /// The units made, before those drawn twice were told apart, and
    /// whether any were
    units: Arc<Vec<TreeUnit>>,
    twice: bool,
    /// See `Since`
    serial: u64,
    subtrees: IdMap<u64, Subtree>,
    /// Nodes let go of since whose units `resplit` has the parts of
    noted: rt::IdSet<u32>,
}

/// Units looked at one by one as units are made, those not the same at
/// either end
#[cfg(test)]
pub static TOLD_APART: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// How the units made, `serial`, are as those made before them, `of`
pub struct Since {
    pub of: u64,
    pub serial: u64,
    /// How many of the first are the very same, and of the last
    pub first: usize,
    pub last: usize,
}

/// Units as they're made, among those made before
#[derive(Default)]
struct Making {
    /// `Made::units`
    was: Vec<TreeUnit>,
    new: Vec<TreeUnit>,
    parts: Vec<Part>,
    len: usize,
}

enum Part {
    /// Of `Making::was`, none of them twice
    Was(std::ops::Range<usize>),
    /// So many more of `Making::new`
    New(usize),
}

impl Making {
    fn push(&mut self, unit: TreeUnit) {
        self.new.push(unit);
        self.len += 1;
        match self.parts.last_mut() {
            Some(Part::New(many)) => *many += 1,
            _ => self.parts.push(Part::New(1)),
        }
    }

    fn again(&mut self, units: std::ops::Range<usize>) {
        self.len += units.len();
        match self.parts.last_mut() {
            _ if units.is_empty() => {}
            Some(Part::Was(before)) if before.end == units.start => before.end = units.end,
            _ => self.parts.push(Part::Was(units)),
        }
    }

    /// How many of the first units made before are the first still, how many
    /// of the last the last, and those between them now, which are taken.
    /// Those made again as they were are too, as what's too small to be made
    /// again only where it changes is, which would leave few at either end
    fn between(&mut self) -> (usize, usize, Vec<TreeUnit>) {
        let mut parts = std::collections::VecDeque::from(std::mem::take(&mut self.parts));
        let mut new = std::collections::VecDeque::from(std::mem::take(&mut self.new));
        let (mut first, mut last) = (0, 0);
        while let Some(part) = parts.front_mut() {
            match part {
                Part::Was(units) if units.start == first => first = units.end,
                Part::New(many) => {
                    let same = new.iter().take(*many).zip(&self.was[first..]).take_while(|(new, was)| new.same(was)).count();
                    new.drain(..same);
                    first += same;
                    *many -= same;
                    if *many > 0 {
                        break;
                    }
                }
                _ => break,
            }
            parts.pop_front();
        }
        while let Some(part) = parts.back_mut() {
            let end = self.was.len() - last;
            match part {
                Part::Was(units) if units.end == end && units.start >= first => last += units.len(),
                Part::New(many) => {
                    let same = new.iter().rev().take(*many).zip(self.was[first..end].iter().rev()).take_while(|(new, was)| new.same(was)).count();
                    new.truncate(new.len() - same);
                    last += same;
                    *many -= same;
                    if *many > 0 {
                        break;
                    }
                }
                _ => break,
            }
            parts.pop_back();
        }
        let mut between = Vec::with_capacity(self.len - first - last);
        for part in parts {
            match part {
                Part::Was(units) => between.extend_from_slice(&self.was[units]),
                Part::New(many) => between.extend(new.drain(..many)),
            }
        }
        (first, last, between)
    }
}

impl TreeUnit {
    /// Whether it draws just what `was` did, for `was` to stay
    fn same(&self, was: &TreeUnit) -> bool {
        let of = |unit: &TreeUnit| (unit.key, unit.place.id, unit.place.at, unit.bounds, unit.blends, unit.on_page, unit.custom, unit.content);
        of(self) == of(was) && self.regroups.is_none() && was.regroups.is_none() && self.place.clips[..] == was.place.clips[..]
    }
}

/// Puts `new` in place of those at `at` in `all`, which are returned, with
/// little more room than that takes, as there are tens of thousands
pub(super) fn put_between<T>(all: &mut Vec<T>, at: std::ops::Range<usize>, new: Vec<T>) -> Vec<T> {
    let many = all.len() - at.len() + new.len();
    if many > all.capacity() {
        all.reserve_exact(many + many / 16 - all.len());
    }
    let gone = all.splice(at, new).collect();
    if all.capacity() / 2 > many {
        all.shrink_to(many + many / 16);
    }
    gone
}

/// Units made or looked at to know those that are as they were, and those
/// copied, for those holding them before to go on doing so
#[cfg(test)]
pub static UNITS_GONE_THROUGH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Of the units made, those there were none like before
#[cfg(test)]
pub static UNITS_CHANGED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub static UNITS_COPIED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A subtree as it was split, and the units it made in `Made::units`
struct Subtree {
    id: u32,
    content: u64,
    depth: u8,
    at: [u32; 9],
    /// Each clip's fill, where, and what it draws
    clips: Vec<(u32, [u32; 9], u64, bool)>,
    units: std::ops::Range<usize>,
    /// The keys it and subtrees in it looked for in the units made before
    /// them, where finding one splits differently
    keys: Vec<u64>,
}

pub(super) fn bits(m: &Matrix) -> [u32; 9] {
    let mut values = [0.0f32; 9];
    m.get_9(&mut values);
    values.map(f32::to_bits)
}

/// A custom effect node's effects, as the effect host runs them
pub struct CustomEffect {
    /// What they draw goes by this, which stays the same while the node does
    pub key: String,
    /// The Figma node they're on
    pub node: String,
    /// Where what they drew is kept while they run again (see `stand_in`)
    pub stand_in: String,
    /// Where the last they drew for the node is kept (see `last_drawn`)
    pub last_drawn: String,
    /// Each effect's code by name, and its settings
    pub chain: Vec<(String, serde_json::Value)>,
    /// The box they run over and draw, in the node's own space
    pub area: Rect,
    /// From the node's own space to the space the custom effect node is in
    pub to: Matrix,
    /// What they run on, or for a shader fill, nothing
    pub child: Option<u32>,
}

/// Each effect's code by name in `texture`'s chain, and its settings
fn effect_chain(texture: &rt::EffectTexture) -> Option<Vec<(String, serde_json::Value)>> {
    texture
        .intra_layer_chain
        .iter()
        .map(|entry| {
            let id = entry.code_component_id.as_deref()?;
            let id = id.strip_prefix("CodeComponentId:").unwrap_or(id).to_string();
            let params = serde_json::from_str(entry.params_json.as_deref().unwrap_or("{}")).ok()?;
            Some((id, params))
        })
        .collect()
}

/// The shader fills of `node`, as they're counted for `Tree::custom_fill`
pub(super) fn custom_fills(node: &Node) -> impl Iterator<Item = &Arc<rt::Paint>> {
    node.geometry
        .iter()
        .chain(&node.fill_geometries)
        .chain(&node.stroke_geometries)
        .flat_map(|geometry| &geometry.paints)
        .filter(|paint| paint.kind == Some(PaintType::CustomEffect))
}

/// How big a plane with a perspective counts as drawn, at most, in device
/// pixels a unit: one passing the eye is as big as can be there
const SHARPEST: f32 = 4096.0;

/// Subtrees with more nodes than this are split into units of their own
/// children where that draws the same, so a change redraws less
const SPLIT: u32 = 1500;

// `SPLIT`, less where a test has the thread that draws split small pages as
// big files are
#[cfg(test)]
thread_local!(pub(super) static SPLIT_AT: std::cell::Cell<u32> = const { std::cell::Cell::new(SPLIT) });

#[cfg(test)]
fn split_at() -> u32 {
    SPLIT_AT.get()
}

#[cfg(not(test))]
const fn split_at() -> u32 {
    SPLIT
}

/// Subtrees with paths of more points than this are split too, as
/// encoding them for Vello again takes milliseconds each time
const SPLIT_POINTS: u32 = 50_000;

/// Hashes of what `node` draws of itself, by everything of it but the nodes
/// it refers to, see `Tree::contents`, and of that but for its matrix
fn own_hash(node: &Node) -> (u64, u64) {
    let mut hasher = rt::Mixer::new();
    // Each field, so one added to `Node` has to be thought of here
    let Node {
        id,
        op,
        children,
        child,
        transform,
        paint_size,
        geometry,
        fill_geometries,
        stroke_geometries,
        stroke_mode,
        bg_blur_expansion_for_frame_fill,
        is_created_from_brush,
        blend_mode,
        opacity,
        alpha_node,
        color_node,
        mask_op,
        color,
        radius,
        ext,
        extra,
    } = node;
    // Custom effects are run and kept by node
    if matches!(op, Op::CustomEffect) {
        id.hash(&mut hasher);
    }
    // A 3D node says what's in it by id there, which are told by what they
    // draw like any other, and a transform not turned by a perspective
    // moves all that's in it by where it is across, which is its matrix
    let mut across = None;
    let spatial = ext.as_deref().filter(|ext| ext.spatial_plane_content_id.is_some() || ext.spatial_transform_child_id.is_some() || !ext.spatial_composition_child_ids.is_empty()).map(|ext| {
        let mut ext = ext.clone();
        (ext.spatial_plane_content_id, ext.spatial_transform_child_id) = (ext.spatial_plane_content_id.map(|_| 0), ext.spatial_transform_child_id.map(|_| 0));
        ext.spatial_composition_child_ids.fill(0);
        if let [.., x, _, _, _, y, _, _, _, _, 0.0, 0.0, 0.0, 1.0] = ext.spatial_transform.as_mut_slice() {
            across = Some([x.to_bits(), y.to_bits()]);
            (*x, *y) = (0.0, 0.0);
        }
        Some(Box::new(ext))
    });
    let ext = spatial.as_ref().unwrap_or(ext);
    // All but what's rare by its bits, as written out as text paths took
    // over a second of a big file's whole scene, and the rest was most of
    // taking in a change to thousands of nodes
    (op, stroke_mode, is_created_from_brush, blend_mode, mask_op).hash(&mut hasher);
    (rt::bits(*paint_size), [bg_blur_expansion_for_frame_fill, opacity, radius].map(|number| number.map(f32::to_bits))).hash(&mut hasher);
    rt::bits(color.map(|color| [color.r, color.g, color.b, color.a])).hash(&mut hasher);
    (ext.is_some(), extra.len()).hash(&mut hasher);
    if let Some(ext) = ext {
        ext.mix(&mut hasher);
    }
    rt::hash_extra(&mut hasher, extra);
    // How many of each kind first, so a fill
    // moved to the strokes changes the hash
    (geometry.is_some(), fill_geometries.len(), stroke_geometries.len()).hash(&mut hasher);
    for geometry in geometry.iter().chain(fill_geometries).chain(stroke_geometries) {
        let rt::Geometry { path, paints, glyphs, extra } = geometry;
        (path.as_deref().map(rt::Path::content), glyphs, paints.len(), extra.len()).hash(&mut hasher);
        for paint in paints {
            paint.mix(&mut hasher);
        }
        rt::hash_extra(&mut hasher, extra);
        0xfeu8.hash(&mut hasher);
    }
    (children.len(), child.is_some(), alpha_node.is_some(), color_node.is_some()).hash(&mut hasher);
    let free = hasher.finish();
    let mut hasher = rt::Mixer::new();
    free.hash(&mut hasher);
    across.hash(&mut hasher);
    rt::bits(*transform).hash(&mut hasher);
    (hasher.finish(), free)
}

/// A node to hash, and the one its id was with that one's hash
type ToHash<'a> = (u32, &'a Arc<Node>, Option<(&'a Arc<Node>, (u64, u64))>);

/// `own_hash` of each, by its id
fn own_hashes(todo: Vec<ToHash>) -> Vec<(u32, (u64, u64))> {
    let own = |(id, node, old): &ToHash| match old {
        Some((old, own)) if Arc::ptr_eq(old, node) || ***old == ***node => (*id, *own),
        _ => (*id, own_hash(node)),
    };
    // Ten thousand nodes take a few milliseconds. Threads started for them
    // took tens to begin with other programs keeping the computer busy
    if todo.len() < HASHED_ALONE {
        return todo.iter().map(own).collect();
    }
    const PART: usize = 1024;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let parts = super::pool::run(super::cores().min(super::pool::MOST), &|| {
        let mut done = Vec::new();
        while let Some(part) = todo.get(next.fetch_add(PART, std::sync::atomic::Ordering::Relaxed)..).filter(|part| !part.is_empty()) {
            done.extend(part.iter().take(PART).map(own));
        }
        done
    });
    parts.into_iter().flatten().collect()
}

/// A hash of what each of `nodes` draws with what it refers to into
/// `contents`, each after those, which a frame can send after it, as a
/// pattern's source
fn hash(forest: &Forest, nodes: &[u32], owns: &IdMap<u32, (u64, u64)>, contents: &mut IdMap<u32, u64>) {
    let mut visiting = rt::IdSet::default();
    let mut stack = Vec::new();
    for &id in nodes {
        stack.push((id, false));
        while let Some((id, ready)) = stack.pop() {
            if contents.contains_key(&id) {
                continue;
            }
            let Some(node) = forest.get(id) else { continue };
            if !ready {
                // One that refers back to itself hashes without that
                if !visiting.insert(id) {
                    continue;
                }
                stack.push((id, true));
                stack.extend(node.refs().filter(|id| !contents.contains_key(id) && !visiting.contains(id)).map(|id| (id, false)));
                continue;
            }
            let mut hasher = rt::Mixer::new();
            owns.get(&id).map_or(0, |own| own.0).hash(&mut hasher);
            for id in node.refs() {
                contents.get(&id).copied().unwrap_or(0).hash(&mut hasher);
            }
            contents.insert(id, hasher.finish());
        }
    }
}

/// Nodes hashed by the thread that takes them in alone
pub(super) const HASHED_ALONE: usize = 16_384;

/// Nested nodes drawn at most, against a tree that refers to itself
pub(super) const DEPTH: u8 = 96;

/// How far grain moves what's drawn along each axis at most, in its radii:
/// as far as three octaves of noise, each half the last, come to
pub(super) const GRAIN_REACH: f32 = 1.25;

pub struct Tree {
    pub forest: Forest,
    schema: &'static Schema,
    /// What's drawn, the scene and any parts over it, bottom first
    pub roots: Vec<u32>,
    /// Whether that's nothing, as of a page with nothing on it, which Figma
    /// sends as root 0 with no nodes at all
    empty: bool,
    /// The nodes made here for the parts over the scene, see `layer`
    layers: Vec<(Layer, Vec<u32>)>,
    /// The id last given to one
    made_id: u32,
    pub header: Option<Header>,
    info: RwLock<IdMap<u32, Info>>,
    /// What's worked out of each 3D node reached from flat content, see
    /// `plan`, with what it draws and how facing was told there
    plans: Mutex<IdMap<u32, (u64, Arc<spatial::Plan>)>>,
    /// A hash of what each node draws, with all under it, by which units
    /// are known: Figma sends a node again under another id, unchanged, and
    /// an id again for another node
    contents: IdMap<u32, u64>,
    /// What each node draws of itself, see `own_hash`
    /// and that but for its matrix, see `look`
    owns: IdMap<u32, (u64, u64)>,
    /// Pattern tiles, by source, tiling and scale
    patterns: Mutex<HashMap<(u32, u64, u32), PatternTile>>,
    /// Outlines under borders, by those of the shape and border, how far
    /// under it and their scale, see `Drawer::bordered` and `Tree::border`
    rings: Mutex<HashMap<(u64, u64, Ring, i32), Option<rt::Outline>>>,
    /// Figma's noise octaves, see `OCTAVES` in run.rs
    pub octaves: Vec<f32>,
    /// Those of each other seed noise and grain have, as the page worked
    /// them out, see `octaves_of`
    pub seeded: HashMap<i32, Vec<f32>>,
    /// Nodes changes lately sent again over some sent before, the way to
    /// what changed, which are split into units of their own children, so
    /// what's beside what changes is drawn apart from it, see `hot_after`,
    /// as of when each was
    hot: IdMap<u32, std::time::Instant>,
    /// Where in the tree those are, by the children's places that lead
    /// there, which stay split as Figma sends them under new ids, as each
    /// change sends again those on the way to it
    hot_places: Mutex<IdMap<u64, std::time::Instant>>,
    /// The keys of the units `units` last made, by the keys as worked out
    /// before those drawn twice are told apart, those drawn twice left out
    last_units: Mutex<IdMap<u64, usize>>,
    made: Mutex<Made>,
    /// Since then, the keys the parts of those whose nodes frames let go
    /// of would have as units, taken before the nodes went: a unit with
    /// one of them draws what was drawn there before
    resplit: Mutex<crate::native_renderer::fast::HashSet<u64>>,
}

/// How many ids at the end of them nodes made here take in turn, which
/// Figma, counting from the start, doesn't reach
const MADE_IDS: u32 = 1 << 24;

/// Changes with more nodes on the way to what changed than this split
/// nothing, as a change that big is more than an edit, and splitting it all
/// makes thousands of units
const HOT_MOST: usize = 256;

/// How long nodes on the way to what changed stay split, so units don't
/// come apart and together again as an edit's changes and others take turns
const HOT_KEPT: std::time::Duration = std::time::Duration::from_secs(1);

/// How long they stay split at most while edits go on
const HOT_KEPT_EDITING: std::time::Duration = std::time::Duration::from_secs(30);

impl Tree {
    pub fn new(schema: &'static Schema) -> Self {
        Tree {
            forest: Forest::new(),
            schema,
            roots: Vec::new(),
            empty: false,
            layers: Vec::new(),
            made_id: 0,
            header: None,
            info: RwLock::default(),
            plans: Mutex::default(),
            contents: IdMap::default(),
            owns: IdMap::default(),
            patterns: Mutex::default(),
            rings: Mutex::default(),
            octaves: Vec::new(),
            seeded: HashMap::default(),
            hot: IdMap::default(),
            hot_places: Mutex::default(),
            last_units: Mutex::default(),
            made: Mutex::default(),
            resplit: Mutex::default(),
        }
    }

    /// The layers in `area` of the canvas, as Figma sent them, to see why
    /// something's drawn as it is
    pub fn described(&self, area: Rect) -> String {
        fn paints(out: &mut String, name: &str, geometries: &[rt::Geometry]) {
            for geometry in geometries {
                let path = geometry.path.as_ref().map(|path| path.outline.count_points());
                let paints: Vec<String> = geometry.paints.iter().map(|paint| format!("{:?} {:?} a{:.2} o{:.2}", paint.kind.unwrap_or(PaintType::Solid), paint.blend_mode, paint.color.map_or(1.0, |c| c.a), paint.opacity.unwrap_or(1.0))).collect();
                *out += &format!(" {name}({path:?}) [{}]", paints.join(", "));
            }
        }
        fn one(tree: &Tree, id: u32, depth: usize, at: Matrix, area: &Rect, name: &str, out: &mut String) {
            let Some(node) = tree.node(id) else { return };
            let info = tree.info(id);
            let bounds = info.bounds.map(|bounds| at.map_rect(bounds).0);
            // What a mask's of is shown wherever it is, as glass has no bounds
            if depth > 60 || !(name == "color: " || bounds.is_some_and(|bounds| Rect::intersects2(&bounds, area))) {
                return;
            }
            *out += &format!("{:depth$}{name}{id} {:?}", "", node.op);
            for (what, value) in [("", node.mask_op.map(|v| format!("{v:?}"))), ("", node.blend_mode.map(|v| format!("{v:?}"))), ("opacity ", node.opacity.map(|v| format!("{v:.2}"))), ("radius ", node.radius.map(|v| format!("{v:.1}"))), ("stroke ", node.stroke_mode.map(|v| format!("{v:?}")))] {
                *out += &value.map(|value| format!(" {what}{value}")).unwrap_or_default();
            }
            if node.op == Op::Glass {
                let ext = node.ext();
                *out += &format!(
                    " {:?} from {:?} of {:?}, bends {:?} by {:?}, bevel {:?}, splay {:?}, lit {:?} at {:?}, splits {:?}, frosted {:?}, tinted {:?}",
                    ext.glass_rect_corner_info,
                    ext.rect_center_point,
                    ext.fill_index,
                    ext.refraction_distance,
                    ext.refraction_intensity,
                    ext.bevel_size,
                    ext.splay,
                    ext.light_intensity,
                    ext.light_angle,
                    ext.chromatic_aberration,
                    ext.blur_radius,
                    ext.tint_color
                );
            }
            if node.op == Op::Blur {
                let ext = node.ext();
                *out += &format!(" space {:?} clamp {:?} from {:?} {:?} to {:?}", ext.node_to_canvas_space_transform, ext.clamp, ext.start_radius, ext.start_offset, ext.end_offset);
            }
            if matches!(node.op, Op::Grain | Op::Noise) {
                let ext = node.ext();
                *out += &format!(" space {:?} noise size {:?} center {:?} clipped {} seed {:?} {:?} density {:?}", ext.node_to_canvas_space_transform, ext.noise_size, ext.center_point, ext.clip_to_shape, ext.seed, ext.noise_type, ext.density);
            }
            paints(out, "fill", node.geometry.as_slice());
            paints(out, "fills", &node.fill_geometries);
            paints(out, "strokes", &node.stroke_geometries);
            if let Some(glyphs) = &node.ext().painted_glyph_geometry {
                paints(out, "glyphs", &[rt::Geometry { paints: glyphs.paints.clone().into(), ..Default::default() }]);
            }
            match bounds {
                Some(b) => *out += &format!(" at {:.2},{:.2} to {:.2},{:.2}{}{}\n", b.left, b.top, b.right, b.bottom, if info.blends { " blends" } else { "" }, if info.on_page { " on page" } else { "" }),
                None => *out += "\n",
            }
            let within = if node.op == Op::StaticTransformBinding { Matrix::concat(&at, &rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY))) } else { at };
            for child in node.refs() {
                let name = if Some(child) == node.alpha_node { "alpha: " } else if Some(child) == node.color_node { "color: " } else { "" };
                one(tree, child, depth + 1, within, area, name, out);
            }
        }
        let mut out = String::new();
        for &root in &self.roots {
            one(self, root, 0, Matrix::default(), &area, "", &mut out);
        }
        out
    }

    /// Figma's noise octaves for noise and grain of `seed`, as its GPU
    /// hashes them, or as they likely are till the page's worked them out
    pub fn octaves_of(&self, seed: i32) -> [f32; 36] {
        let known = if seed == 0 { Some(&self.octaves) } else { self.seeded.get(&seed) };
        match known.filter(|octaves| octaves.len() >= 36) {
            Some(octaves) => std::array::from_fn(|i| octaves[i]),
            None => draw::noise_octaves(seed),
        }
    }

    /// The seeds of noise and grain in `nodes` the page hasn't worked out
    /// octaves for
    pub fn unseeded(&self, nodes: &[u32]) -> Vec<i32> {
        let mut seeds: Vec<i32> = nodes
            .iter()
            .filter_map(|id| self.forest.get(*id))
            .filter(|node| matches!(node.op, Op::Noise | Op::Grain))
            .filter_map(|node| node.ext().seed)
            .map(|seed| seed as i32)
            .filter(|seed| *seed != 0 && !self.seeded.contains_key(seed))
            .collect();
        seeds.sort_unstable();
        seeds.dedup();
        seeds
    }

    /// Whether a whole scene can be made without this one's paths
    pub fn stands_alone(&self) -> bool {
        !self.forest.relied()
    }

    /// Applies a frame. On an error the scene is as it was, and Figma has to
    /// send it whole again
    #[cfg(test)]
    pub fn apply(&mut self, frame: &Frame) -> Result<rt::Applied, String> {
        self.apply_made(frame, None)
    }

    /// `apply`, of a whole scene that's been made already
    pub fn apply_made(&mut self, frame: &Frame, whole: Option<WholeScene>) -> Result<rt::Applied, String> {
        let header = &frame.header;
        if header.mode != 0 && self.roots.is_empty() && !self.empty {
            return Err("a change before the whole scene".into());
        }
        if header.mode == 0 {
            self.schema = whole.as_ref().map_or_else(Schema::current, |whole| whole.schema);
        }
        // What a whole scene's nodes were, to know those sent again the same
        let previous = {
            let _span = super::span::span("keep tree");
            (header.mode == 0 && whole.is_none()).then(|| self.forest.nodes.clone())
        };
        // With the nodes made for parts over the scene that aren't as they
        // were, which a whole scene lets go of itself
        let mut released = header.released.clone();
        if header.mode != 0 {
            released.extend(self.layers.iter().filter(|(layer, _)| !header.layers.contains(layer)).flat_map(|(_, made)| made));
        }
        let released = &released;
        if header.mode != 0 && !released.is_empty() {
            let _span = super::span::span("parts let go");
            self.note_parts(released);
        }
        // And the hashes of one made already, with what was before it
        let (mut applied, mut made) = match whole {
            Some(WholeScene { forest, applied, owns, contents, .. }) => (applied, Some((std::mem::replace(&mut self.forest, forest), owns, contents))),
            None => {
                let _span = super::span::span("decode tree");
                (self.forest.apply(frame.forest(), header.mode, released, self.schema)?, None)
            }
        };
        if header.mode == 0 {
            self.layers.clear();
        }
        self.roots.clear();
        self.empty = false;
        let root = Some(&header.root).filter(|root| **root != 0);
        if let Some(missing) = root.into_iter().chain(header.layers.iter().flat_map(|layer| std::iter::once(&layer.root).chain(&layer.masks))).find(|id| !self.forest.nodes.contains_key(id)) {
            return Err(format!("root {missing} isn't there"));
        }
        self.empty = root.is_none();
        self.roots.extend(root);
        self.layer(&header.layers, &mut applied.new_nodes);
        let before = match &mut made {
            Some((_, owns, contents)) => {
                std::mem::swap(&mut self.owns, owns);
                std::mem::swap(&mut self.contents, contents);
                Some(std::mem::take(contents))
            }
            None => {
                let _span = super::span::span("hash nodes");
                self.renew(&applied, previous.as_ref(), released)
            }
        };
        let mut info = self.info.write().unwrap();
        match before {
            // Of a whole scene, what's known of nodes that draw the same as
            // they did stays, as it's of them and what they refer to alone,
            // which is most of them, as working it out again for all is
            // much of taking a scene
            Some(before) => {
                info.retain(|id, _| before.get(id).is_some_and(|content| self.contents.get(id) == Some(content)));
                // Tens of thousands of nodes take milliseconds to let go of
                if let Some((forest, owns, _)) = made {
                    super::pool::later(move || drop((forest, owns, before)));
                }
            }
            None => {
                for id in released {
                    info.remove(id);
                }
            }
        }
        drop(info);
        let plans = self.plans.get_mut().unwrap();
        if header.mode == 0 {
            plans.clear();
        } else {
            for id in released {
                plans.remove(id);
            }
        }
        if header.mode == 0 || !released.is_empty() {
            self.patterns.lock().unwrap().clear();
        } else if !applied.new_nodes.is_empty() {
            // A pattern's source can change
            self.patterns.lock().unwrap().clear();
        }
        self.header = Some(header.clone());
        if header.mode == 0 {
            self.made.get_mut().unwrap().subtrees.clear();
            self.hot.clear();
            self.hot_places.lock().unwrap().clear();
        } else if !applied.new_nodes.is_empty() {
            let hot = self.hot_after(&applied.new_nodes);
            let (forest, now) = (&self.forest, std::time::Instant::now());
            self.hot.retain(|id, at| forest.get(*id).is_some() && now.duration_since(*at) < HOT_KEPT);
            if hot.len() <= HOT_MOST {
                self.hot.extend(hot.into_iter().map(|id| (id, now)));
            }
        }
        Ok(applied)
    }

    /// Puts the parts over the scene in `roots`, each in nodes made here
    /// that move, fade and clip it, so it's drawn and what changed is told
    /// as for any other node. Those of a part as it was are kept, and new
    /// ones, under ids not used before, put in `new`, each after those
    /// it's of
    fn layer(&mut self, layers: &[Layer], new: &mut Vec<u32>) {
        let mut was = std::mem::take(&mut self.layers);
        for layer in layers {
            let made = match was.iter().position(|(was, _)| was == layer) {
                Some(index) => was.swap_remove(index).1,
                None => {
                    let mut made = Vec::new();
                    let mut top = layer.root;
                    let mut put = |node: Node| {
                        self.made_id = (self.made_id + 1) % MADE_IDS;
                        let id = u32::MAX - self.made_id;
                        self.forest.nodes.insert(id, Arc::new(Node { id, ..node }));
                        made.push(id);
                        id
                    };
                    if (layer.x, layer.y) != (0.0, 0.0) {
                        top = put(Node { op: Op::StaticTransformBinding, child: Some(top), transform: Some([1.0, 0.0, layer.x, 0.0, 1.0, layer.y]), ..Node::default() });
                    }
                    if layer.opacity < 1.0 {
                        top = put(Node { op: Op::Blend, child: Some(top), opacity: Some(layer.opacity), ..Node::default() });
                    }
                    for &mask in &layer.masks {
                        top = put(Node { op: Op::Mask, alpha_node: Some(mask), color_node: Some(top), mask_op: Some(MaskOpType::Normal), ..Node::default() });
                    }
                    new.extend(&made);
                    made
                }
            };
            self.roots.push(made.last().copied().unwrap_or(layer.root));
            self.layers.push((layer.clone(), made));
        }
    }

    /// Of a change's `new` nodes, those with some of their children, or
    /// theirs, sent before: the way from the root to what changed, not what
    /// the view pans to, which comes all new
    fn hot_after(&self, new: &[u32]) -> rt::IdSet<u32> {
        let new: rt::IdSet<u32> = new.iter().copied().collect();
        let mut over_old: IdMap<u32, bool> = IdMap::with_capacity_and_hasher(new.len(), Default::default());
        let (mut stack, mut visiting) = (Vec::new(), rt::IdSet::default());
        for &id in &new {
            stack.push((id, false));
            while let Some((id, ready)) = stack.pop() {
                if over_old.contains_key(&id) {
                    continue;
                }
                let Some(node) = self.forest.get(id) else {
                    over_old.insert(id, false);
                    continue;
                };
                if !ready {
                    // One that refers back to itself ends there
                    if !visiting.insert(id) {
                        continue;
                    }
                    stack.push((id, true));
                    stack.extend(Self::parts(node).filter(|child| new.contains(child) && !over_old.contains_key(child) && !visiting.contains(child)).map(|child| (child, false)));
                    continue;
                }
                let any = Self::parts(node).any(|child| !new.contains(&child) || over_old.get(&child).copied().unwrap_or(false));
                over_old.insert(id, any);
            }
        }
        over_old.into_iter().filter(|&(_, any)| any).map(|(id, _)| id).collect()
    }

    /// What `node` draws in it, not what it refers to otherwise, as shared
    /// sources what the view pans to draws can be
    fn parts(node: &Node) -> impl DoubleEndedIterator<Item = u32> + '_ {
        node.children.iter().copied().chain(node.child).chain(node.color_node).chain(node.alpha_node)
    }

    /// Notes in `resplit`, while the nodes are there still, the keys of
    /// the parts of the units of nodes `released` lets go of, as `expand`
    /// would split them, down through nodes let go of too: Figma sends the
    /// way to what changes again under new ids, and what that's split into
    /// beside what changed is drawn as it was
    fn note_parts(&mut self, released: &[u32]) {
        let released: rt::IdSet<u32> = released.iter().copied().collect();
        let made = self.made.get_mut().unwrap();
        let of = |id: &u32| released.contains(id) && !made.noted.contains(id);
        let roots: Vec<(u32, Matrix, Clips)> =
            made.ids.iter().enumerate().filter(|(_, id)| of(id)).map(|(index, _)| &made.units[index].place).map(|place| (place.id, place.at, place.clips.clone())).collect();
        if roots.is_empty() {
            return;
        }
        made.noted.extend(roots.iter().map(|(id, ..)| *id));
        let mut keys = Vec::new();
        for (id, at, clips) in roots {
            self.parts_of(id, at, &clips, &released, 0, &mut keys);
        }
        self.resplit.get_mut().unwrap().extend(keys);
    }

    fn parts_of(&self, id: u32, at: Matrix, clips: &[Clip], released: &rt::IdSet<u32>, depth: u8, out: &mut Vec<u64>) {
        let Some(node) = self.forest.get(id).filter(|_| depth < 32) else {
            return;
        };
        let (parts, at): (&[u32], Matrix) = match (node.op, &node.child, node.transform) {
            (Op::Group, ..) => (&node.children, at),
            (Op::OcclusionScope | Op::Metadata | Op::CompositeTileGrid, Some(child), _) => (std::slice::from_ref(child), at),
            (Op::SpatialPlane, ..) => match &node.ext().spatial_plane_content_id {
                Some(content) => (std::slice::from_ref(content), at),
                None => return,
            },
            (Op::StaticTransformBinding, Some(child), Some(t)) => (std::slice::from_ref(child), Matrix::concat(&at, &rt::to_matrix(&t))),
            _ => return,
        };
        for &part in parts {
            out.push(self.key_of(part, &at, clips));
            if released.contains(&part) {
                self.parts_of(part, at, clips, released, depth + 1, out);
            }
        }
    }

    /// Hashes what the frame's new nodes draw, each after those it refers
    /// to, as they come. Of a whole scene, a node the same as the one its
    /// id was, over nodes all the same too, keeps its hash, which is most
    /// of them and far quicker than hashing them again
    /// Returns, of a whole scene, the hashes nodes had before
    fn renew(&mut self, applied: &rt::Applied, previous: Option<&IdMap<u32, Arc<Node>>>, released: &[u32]) -> Option<IdMap<u32, u64>> {
        let (before, contents) = match previous {
            Some(_) => (std::mem::take(&mut self.owns), Some(std::mem::take(&mut self.contents))),
            None => {
                for id in released {
                    self.contents.remove(id);
                    self.owns.remove(id);
                }
                (IdMap::default(), None)
            }
        };
        // What each draws of itself, on every core, as a file's whole scene
        // is a hundred thousand nodes or so. One the same as the node its id
        // was keeps its hash, which telling takes about as long
        let todo: Vec<ToHash> = applied
            .new_nodes
            .iter()
            .filter_map(|&id| {
                let node = self.forest.get(id)?;
                let old = previous.and_then(|previous| previous.get(&id)).zip(before.get(&id).copied());
                Some((id, node, old))
            })
            .collect();
        // A change that sends a node again under its id leaves what those
        // it's in draw as it was, which what units made of them goes by
        if previous.is_none() && todo.iter().any(|(id, ..)| self.owns.contains_key(id)) {
            self.made.get_mut().unwrap().subtrees.clear();
        }
        self.owns.extend(own_hashes(todo));
        for &id in &applied.new_nodes {
            self.contents.remove(&id);
        }
        hash(&self.forest, &applied.new_nodes, &self.owns, &mut self.contents);
        contents
    }

    /// A hash of what node `id` draws, see `contents`
    pub fn content(&self, id: u32) -> u64 {
        self.contents.get(&id).copied().unwrap_or(0)
    }

    pub fn node(&self, id: u32) -> Option<&Arc<Node>> {
        self.forest.get(id)
    }

    /// Dev tools: how many of each op node `id` and what's under it have,
    /// and the points of their paths
    pub fn census(&self, id: u32) -> String {
        let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
        let mut points = 0;
        let mut stack = vec![id];
        let mut seen = crate::native_renderer::fast::HashSet::default();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(node) = self.node(id) else { continue };
            *counts.entry(format!("{:?}", node.op)).or_default() += 1;
            for geometry in node.geometry.iter().chain(&node.fill_geometries).chain(&node.stroke_geometries) {
                points += geometry.path.as_ref().map_or(0, |path| path.outline.count_points());
            }
            stack.extend(node.children.iter().copied().chain(node.child).chain(node.alpha_node).chain(node.color_node));
        }
        format!("{counts:?} points={points}")
    }

    /// Pattern tiles drawn without image `key`, or all of them
    pub fn forget_patterns(&self, key: Option<&str>) {
        match key {
            Some(key) => self.patterns.lock().unwrap().retain(|_, tile| !tile.missing.iter().any(|missing| missing == key)),
            None => self.patterns.lock().unwrap().clear(),
        }
    }

    /// Whether node `id` draws a pattern, or may
    pub(super) fn draws_patterns(&self, id: u32) -> bool {
        self.info(id).patterns
    }

    /// Whether node `id` draws glass
    pub(super) fn draws_glass(&self, id: u32) -> bool {
        self.info(id).glass
    }

    /// Whether node `id` draws an image, video or shader fill, or may
    pub(super) fn draws_images(&self, id: u32) -> bool {
        let info = self.info(id);
        info.images || info.custom
    }

    pub(super) fn info(&self, id: u32) -> Info {
        self.info_at(id, 0)
    }

    /// Whether node `id` draws a plane with a perspective
    pub(super) fn has_perspective(&self, id: u32) -> bool {
        self.info(id).perspective
    }

    /// The planes of 3D node `id` to draw, back to front, where it's
    /// reached from flat content
    pub(super) fn plan(&self, id: u32) -> Arc<spatial::Plan> {
        let content = self.content(id);
        if let Some((_, plan)) = self.plans.lock().unwrap().get(&id).filter(|(was, _)| *was == content) {
            return plan.clone();
        }
        let plan = Arc::new(spatial::plan(self, id));
        self.plans.lock().unwrap().insert(id, (content, plan.clone()));
        plan
    }

    fn info_at(&self, id: u32, depth: u8) -> Info {
        if let Some(info) = self.info.read().unwrap().get(&id).filter(|info| info.cut.is_none_or(|at| depth >= at)) {
            return *info;
        }
        let none = Info { bounds: None, reach: None, count: 1, points: 0, blends: false, on_page: false, custom: false, spreads: false, images: false, patterns: false, glass: false, perspective: false, seeps: false, alone: false, cut: None };
        let Some(node) = self.forest.get(id).cloned() else {
            return none;
        };
        if depth > DEPTH {
            return Info { cut: Some(depth), ..none };
        }
        let of = |id: Option<u32>| id.map(|id| self.info_at(id, depth + 1));
        let union = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
            (Some(a), Some(b)) => Some(Rect::join2(a, b)),
            (a, b) => a.or(b),
        };
        let intersect = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
            (Some(a), Some(b)) => Rect::intersects2(&a, &b).then(|| {
                let mut a = a;
                a.intersect(b);
                a
            }),
            _ => None,
        };
        let mut info = none;
        let refs: Vec<u32> = node.refs().collect();
        let below: Vec<Info> = refs.iter().map(|&child| self.info_at(child, depth + 1)).collect();
        info.count = below.iter().fold(1, |count, info| count.saturating_add(info.count));
        info.cut = below.iter().any(|info| info.cut.is_some()).then_some(depth);
        let own = node.geometry.iter().chain(&node.fill_geometries).chain(&node.stroke_geometries).filter_map(|g| g.path.as_ref()).map(|path| path.outline.count_points() as u32).sum::<u32>();
        info.points = below.iter().fold(own, |points, info| points.saturating_add(info.points));
        info.custom = below.iter().any(|info| info.custom);
        info.spreads = matches!(node.op, Op::Blur | Op::Grain | Op::CustomEffect | Op::CustomEffectFill) || below.iter().any(|info| info.spreads);
        info.on_page = below.iter().any(|info| info.on_page);
        info.perspective = below.iter().any(|info| info.perspective);
        let image = |paint: &std::sync::Arc<rt::Paint>| matches!(paint.kind, Some(PaintType::Image | PaintType::Video | PaintType::CustomEffect));
        let painted = |by: &dyn Fn(&std::sync::Arc<rt::Paint>) -> bool| node.geometry.iter().chain(&node.fill_geometries).chain(&node.stroke_geometries).any(|g| g.paints.iter().any(by));
        info.images = below.iter().any(|info| info.images) || painted(&image);
        info.glass = below.iter().any(|info| info.glass) || node.op == Op::Glass;
        info.patterns = below.iter().any(|info| info.patterns) || painted(&|paint| paint.kind == Some(PaintType::Pattern));
        let children_bounds = || below.iter().map(|info| info.bounds).fold(None, union);
        let children_reach = || below.iter().map(|info| info.reach).fold(None, union);
        let transform = node.transform.map(|t| rt::to_matrix(&t)).unwrap_or_default();
        let ext = node.ext();
        match node.op {
            Op::Fill => {
                let geometry = node.geometry.as_ref();
                let painted = geometry.is_some_and(|g| !g.paints.is_empty());
                info.bounds = geometry.filter(|_| painted).and_then(|g| g.path.as_ref()).map(|path| transform.map_rect(*self.skia_path(path).bounds()).0);
                info.blends = geometry.is_some_and(|g| g.paints.iter().any(|paint| blends(paint.blend_mode)));
            }
            Op::FillStroke | Op::ScatterBrushFill | Op::ScatterBrushFillStroke => {
                let mut of_paths = |geometries: &[rt::Geometry], painted: bool| {
                    let mut bounds = None;
                    for g in geometries.iter().filter(|g| !painted || !g.paints.is_empty()) {
                        if let Some(path) = &g.path {
                            bounds = union(bounds, Some(*self.skia_path(path).bounds()));
                        }
                        if painted {
                            info.blends |= g.paints.iter().any(|paint| blends(paint.blend_mode));
                        }
                    }
                    bounds
                };
                let fills = of_paths(&node.fill_geometries, true);
                let mut strokes = of_paths(&node.stroke_geometries, true);
                // A stroke inside is its path, twice as wide, as far as the
                // fills' outlines
                if node.stroke_mode == Some(rt::StrokeMask::Inside) {
                    if let Some(outline) = of_paths(&node.fill_geometries, false) {
                        strokes = intersect(strokes, Some(outline));
                    }
                }
                let bounds = union(fills, strokes);
                let instances: Vec<Matrix> = if ext.instance_transforms.is_empty() {
                    vec![Matrix::default()]
                } else {
                    ext.instance_transforms.iter().map(rt::to_matrix).collect()
                };
                info.bounds = bounds.map(|bounds| {
                    instances.iter().map(|instance| Matrix::concat(&transform, instance).map_rect(bounds).0).reduce(Rect::join2).unwrap_or(bounds)
                });
            }
            Op::FillGlyphs => {
                // Where its glyphs are, so a frame they're well inside
                // needn't clip them
                let glyphs = ext.painted_glyph_geometry.as_ref().and_then(|glyphs| {
                    glyphs
                        .glyphs
                        .iter()
                        .filter_map(|glyph| {
                            let path = glyph.path.as_ref()?;
                            Some(glyph.matrix().map_rect(*self.skia_path(path).bounds()).0)
                        })
                        .reduce(Rect::join2)
                });
                info.bounds = Some(match glyphs.filter(|b| b.left.is_finite() && b.top.is_finite() && b.right.is_finite() && b.bottom.is_finite()) {
                    Some(glyphs) => transform.map_rect(glyphs.with_outset((1.0, 1.0))).0,
                    None => {
                        let size = node.paint_size.unwrap_or([0.0, 0.0]);
                        // Glyphs reach past the box by their ascent and descent
                        let margin = size[1].max(1.0);
                        transform.map_rect(Rect::from_wh(size[0], size[1]).with_outset((margin, margin))).0
                    }
                });
            }
            Op::StaticTransformBinding => {
                info.bounds = of(node.child).and_then(|child| child.bounds).map(|bounds| transform.map_rect(bounds).0);
                info.blends = below.iter().any(|info| info.blends);
            }
            Op::Blend => {
                info.bounds = children_bounds();
                let child = below.iter().any(|info| info.blends);
                info.blends = blends(node.blend_mode) || pass_through(node.blend_mode) && child;
            }
            Op::Blur => {
                let radius = finite(node.radius).max(finite(ext.start_radius));
                let reach = radius * 1.5;
                info.bounds = children_bounds().map(|bounds| bounds.with_outset((reach, reach)));
                if let Some(clamp) = node.clamped() {
                    let space = Drawer::effect_space(&node);
                    info.bounds = intersect(info.bounds, Some(space.map_rect(clamp).0.with_outset((1.0, 1.0))));
                }
            }
            Op::HardMaskWithColor => {
                info.bounds = of(node.alpha_node).and_then(|alpha| alpha.bounds);
            }
            Op::Mask => {
                let alpha = of(node.alpha_node).and_then(|alpha| alpha.bounds);
                let color = of(node.color_node);
                info.bounds = match node.mask_op {
                    Some(MaskOpType::KnockoutShadow) => color.and_then(|color| color.bounds),
                    Some(MaskOpType::InnerShadow) => alpha,
                    // The page where nothing's under it
                    Some(MaskOpType::Glass | MaskOpType::BackgroundBlur) => alpha,
                    _ => intersect(alpha, color.and_then(|color| color.bounds)),
                };
                info.blends = color.is_some_and(|color| color.blends);
                info.on_page |= matches!(node.mask_op, Some(MaskOpType::Glass | MaskOpType::BackgroundBlur));
            }
            Op::CustomEffect | Op::CustomEffectFill => {
                info.custom = true;
                info.bounds = children_bounds();
                if let (Some(target), Some(to)) = (ext.custom_effect_render_target_local_bounds, ext.node_to_canvas_space_transform.filter(|t| t.iter().all(|v| v.is_finite()))) {
                    info.bounds = union(info.bounds, Some(rt::to_matrix(&to).map_rect(target.to_skia()).0));
                }
            }
            Op::Grain if !ext.clip_to_shape => {
                let space = Drawer::effect_space(&node);
                // Its radius, as Figma has it: a pattern of it starts there
                let reach = finite(node.radius) * space.scale_x().hypot(space.skew_y());
                info.bounds = children_bounds().map(|bounds| bounds.with_outset((reach, reach)));
            }
            Op::Glass => {
                // What's under it is bent out of where it is, all over it
                let look = GlassLook::of(&node);
                let space = Drawer::effect_space(&node);
                let stretch = space.scale_x().hypot(space.skew_y()).max(space.skew_x().hypot(space.scale_y()));
                let reach = look.distance * look.intensity.abs().max(1.0) * (1.0 + look.dispersion) * stretch;
                let over = space.map_rect(Rect::from_wh(2.0 * look.half_size[0], 2.0 * look.half_size[1])).0;
                let under = children_bounds();
                info.bounds = union(under, intersect(under.map(|bounds| bounds.with_outset((reach, reach))), Some(over)));
                info.blends = below.iter().any(|info| info.blends);
            }
            // A plane's drawn alone, so what blends in it reaches no
            // further, and it's put down with its own blend mode
            Op::SpatialPlane => {
                info.bounds = children_bounds();
                info.blends = blends(ext.spatial_plane_blend_mode);
            }
            Op::SpatialTransform | Op::SpatialComposition => {
                let plan = self.plan(id);
                info.bounds = plan.reach;
                info.perspective |= !plan.affine;
                // A composition's planes blend with each other and no further
                info.blends = node.op != Op::SpatialComposition && below.iter().any(|info| info.blends);
                info.seeps = !plan.affine && info.blends;
            }
            _ => {
                info.bounds = children_bounds();
                info.blends = below.iter().any(|info| info.blends);
            }
        }
        info.reach = match node.op {
            // A lit box of glass lights its edge where nothing's under it too,
            // and all of a shape's drawn where something's under some of it
            Op::Mask if node.mask_op == Some(MaskOpType::Glass) => {
                let under = intersect(info.bounds, of(node.color_node).and_then(|color| color.reach));
                match node.color_node.and_then(|color| self.forest.get(color)).is_some_and(|color| lit_over_nothing(color)) || under.is_some() {
                    true => info.bounds,
                    false => under,
                }
            }
            Op::Mask if matches!(node.mask_op, Some(MaskOpType::Glass | MaskOpType::BackgroundBlur)) => intersect(info.bounds, of(node.color_node).and_then(|color| color.reach)),
            // As nearly all are, with no blur in them
            op if op != Op::Blur && below.iter().all(|info| info.reach == info.bounds) => info.bounds,
            Op::StaticTransformBinding => of(node.child).and_then(|child| child.reach).map(|reach| transform.map_rect(reach).0),
            Op::Blur => {
                let radius = finite(node.radius).max(finite(ext.start_radius));
                intersect(info.bounds, children_reach().map(|reach| reach.with_outset((radius, radius))))
            }
            Op::Mask if node.mask_op == Some(MaskOpType::KnockoutShadow) => of(node.color_node).and_then(|color| color.reach),
            Op::Mask if node.mask_op != Some(MaskOpType::InnerShadow) => intersect(info.bounds, of(node.color_node).and_then(|color| color.reach)),
            Op::Mask | Op::CustomEffect | Op::CustomEffectFill | Op::Grain | Op::SpatialTransform | Op::SpatialComposition => info.bounds,
            Op::Glass => children_reach().and(info.bounds),
            _ => intersect(info.bounds, children_reach()),
        };
        // Blending that reaches past what's under this goes on past it
        // where this blends too, and no further where it doesn't, as at a
        // plane, which what's in it never blends past
        let under = below.iter().any(|info| info.seeps);
        let through = under && info.blends && node.op != Op::SpatialPlane;
        info.alone = under && !through;
        info.seeps |= through;
        if let Some(bounds) = info.bounds {
            if !(bounds.left.is_finite() && bounds.top.is_finite() && bounds.right.is_finite() && bounds.bottom.is_finite()) {
                (info.bounds, info.reach) = (None, None);
            }
        }
        self.info.write().unwrap().insert(id, info);
        info
    }

    /// The keys of all images its nodes draw
    pub fn images(&self) -> crate::native_renderer::fast::HashSet<String> {
        let geometries = self.forest.nodes.values().flat_map(|node| node.geometry.iter().chain(&node.fill_geometries).chain(&node.stroke_geometries));
        geometries.flat_map(|geometry| &geometry.paints).filter_map(|paint| image_key(paint)).collect()
    }

    /// Dev tools: the paths there are, and what they take
    pub fn path_bytes(&self) -> (usize, usize) {
        (self.forest.paths.len(), self.forest.paths.values().map(|path| path.outline.approximate_bytes_used()).sum())
    }

    pub fn skia_path(&self, path: &rt::Path) -> Path {
        (*path.outline).clone()
    }

    /// The units to draw tiles from, bottom first, and which of them are as
    /// they were
    pub fn units(&self) -> (Arc<Vec<TreeUnit>>, Since) {
        let last = std::mem::take(&mut *self.last_units.lock().unwrap());
        let mut made = std::mem::take(&mut *self.made.lock().unwrap());
        #[cfg(test)]
        if Arc::strong_count(&made.units) > 1 {
            UNITS_COPIED.fetch_add(made.units.len(), std::sync::atomic::Ordering::Relaxed);
        }
        let mut out = Making { was: Arc::unwrap_or_clone(std::mem::take(&mut made.units)), ..Default::default() };
        let mut regrouping = Regrouping { last: &last, broken: Default::default(), made, subtrees: IdMap::default(), hot: 0, owned: 0, keys: Vec::new(), shared: None };
        if !self.roots.is_empty() {
            let mut places = self.hot_places.lock().unwrap();
            // While an edit goes on, those split as it started stay so too,
            // as coming together again redrew all they hold as changed
            let going = places.values().any(|at| at.elapsed() < HOT_KEPT);
            places.retain(|_, at| at.elapsed() < if going { HOT_KEPT_EDITING } else { HOT_KEPT });
            for (index, &root) in self.roots.iter().enumerate() {
                self.expand(root, index as u64, &mut places, Matrix::default(), &mut Vec::new(), 0, None, &mut regrouping, &mut out);
            }
        }
        #[cfg(test)]
        let from_nothing = super::render::units_checked().then(|| self.units_from_nothing(&last));
        let Regrouping { broken, made: Made { twice, serial: of, mut ids, .. }, subtrees, .. } = regrouping;
        let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let resplit = std::mem::take(&mut *self.resplit.lock().unwrap());
        if !broken.is_empty() {
            for unit in out.new.iter_mut().filter(|unit| unit.regroups.is_some_and(|key| broken.contains(&key))) {
                unit.regroups = None;
            }
        }
        // Those made before at either end stay where they are, and only
        // those between are put in place of what was there
        #[cfg(test)]
        UNITS_GONE_THROUGH.fetch_add(out.new.len(), std::sync::atomic::Ordering::Relaxed);
        let (first, end_first, between) = out.between();
        #[cfg(test)]
        UNITS_GONE_THROUGH.fetch_add(between.len(), std::sync::atomic::Ordering::Relaxed);
        let mut out = out.was;
        #[cfg(test)]
        UNITS_CHANGED.fetch_add(between.iter().filter(|unit| !last.contains_key(&(unit.key as u64))).count(), std::sync::atomic::Ordering::Relaxed);
        // Those the same as before at either end keep their keys, which is
        // nearly all of a big file's as something small in it is edited
        let mut keys = last;
        let (start, end) = match twice || keys.len() != out.len() {
            true => (0, 0),
            false => {
                let was = &out[first..out.len() - end_first];
                let start = was.iter().zip(&between).take_while(|(was, now)| was.key == now.key).count();
                let end = was[start..].iter().rev().zip(between[start..].iter().rev()).take_while(|(was, now)| was.key == now.key).count();
                (first + start, end_first + end)
            }
        };
        if (start, end) == (0, 0) {
            // In the room the keys before took, unless that's far more
            let many = first + between.len() + end_first;
            keys.clear();
            if keys.capacity() / 4 > many {
                keys.shrink_to(many);
            }
            keys.reserve(many);
        } else {
            for unit in &out[start..out.len() - end] {
                keys.remove(&(unit.key as u64));
            }
        }
        let replaced = first..out.len() - end_first;
        put_between(&mut ids, replaced.clone(), between.iter().map(|unit| unit.place.id).collect());
        put_between(&mut out, replaced, between);
        #[cfg(test)]
        if let Some(from_nothing) = from_nothing {
            assert!(ids.iter().copied().eq(out.iter().map(|unit| unit.place.id)), "units aren't of the nodes noted");
            let what = |unit: &TreeUnit| format!("{:?}", (unit.key, unit.place.id, unit.place.at, &unit.place.clips[..], unit.bounds, unit.blends, unit.on_page, unit.custom, unit.regroups, unit.content));
            assert_eq!(out.len(), from_nothing.len(), "units aren't as many as made from nothing");
            for (index, (unit, other)) in out.iter().zip(&from_nothing).enumerate() {
                assert_eq!(what(unit), what(other), "unit {index} of {} isn't as made from nothing, {first} and {end_first} left at the ends", out.len());
            }
        }
        #[cfg(test)]
        TOLD_APART.fetch_add(out.len() - start - end, std::sync::atomic::Ordering::Relaxed);
        let middle = start..out.len() - end;
        let mut same = false;
        for unit in &mut out[middle.clone()] {
            unit.kept_part = resplit.contains(&(unit.key as u64));
            same |= keys.insert(unit.key as u64, unit.key).is_some();
        }
        if !same {
            // All were looked at again where none stayed
            let (first, last) = if (start, end) == (0, 0) { (0, 0) } else { (first, end_first) };
            let out = Arc::new(out);
            *self.made.lock().unwrap() = Made { ids, units: out.clone(), twice: false, serial, subtrees, noted: Default::default() };
            *self.last_units.lock().unwrap() = keys;
            return (out, Since { of, serial, first, last });
        }
        *self.made.lock().unwrap() = Made { ids, units: Arc::new(out.clone()), twice: true, serial, subtrees, noted: Default::default() };
        // The same drawn twice in the same place is two units, for either
        // to go on its own: those after the first, told apart by how many
        // came before them
        keys.clear();
        let mut twice: IdMap<u64, usize> = IdMap::default();
        for unit in &mut out {
            let worked_out = unit.key;
            match keys.entry(worked_out as u64) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(unit.key);
                }
                std::collections::hash_map::Entry::Occupied(_) => {
                    let count = twice.entry(worked_out as u64).or_insert(1);
                    let mut hasher = rt::Mixer::new();
                    (unit.key, *count).hash(&mut hasher);
                    unit.key = hasher.finish() as usize;
                    *count += 1;
                }
            }
        }
        keys.retain(|key, _| !twice.contains_key(key));
        *self.last_units.lock().unwrap() = keys;
        (Arc::new(out), Since { of, serial, first: 0, last: 0 })
    }

    /// The units as `units` makes them where it's made none before, but for
    /// what tells those drawn twice apart, `last` the keys of those before
    #[cfg(test)]
    fn units_from_nothing(&self, last: &IdMap<u64, usize>) -> Vec<TreeUnit> {
        let (mut out, mut places) = (Making::default(), self.hot_places.lock().unwrap().clone());
        let mut regrouping = Regrouping { last, broken: Default::default(), made: Made::default(), subtrees: IdMap::default(), hot: 0, owned: 0, keys: Vec::new(), shared: None };
        for (index, &root) in self.roots.iter().enumerate() {
            self.expand(root, index as u64, &mut places, Matrix::default(), &mut Vec::new(), 0, None, &mut regrouping, &mut out);
        }
        for unit in out.new.iter_mut().filter(|unit| unit.regroups.is_some_and(|key| regrouping.broken.contains(&key))) {
            unit.regroups = None;
        }
        out.new
    }

    /// What a unit of node `id` drawn with `at` inside `clips` is known by
    fn key_of(&self, id: u32, at: &Matrix, clips: &[Clip]) -> u64 {
        let mut hasher = rt::Mixer::new();
        self.content(id).hash(&mut hasher);
        let mut values = [0.0f32; 9];
        for m in std::iter::once(at).chain(clips.iter().map(|(_, m, _)| m)) {
            m.get_9(&mut values);
            for value in values {
                value.to_bits().hash(&mut hasher);
            }
        }
        for (fill, _, alone) in clips {
            (self.content(*fill), alone).hash(&mut hasher);
        }
        hasher.finish()
    }

    /// `place` is where `id` is in the tree, see `hot_places`. `owner` is
    /// the key of the unit before that what it's in drew as, see
    /// `TreeUnit::regroups`
    #[allow(clippy::too_many_arguments)]
    fn expand(
        &self,
        id: u32,
        place: u64,
        places: &mut IdMap<u64, std::time::Instant>,
        at: Matrix,
        clips: &mut Vec<Clip>,
        depth: u8,
        owner: Option<usize>,
        regrouping: &mut Regrouping,
        out: &mut Making,
    ) {
        let Some(node) = self.forest.get(id) else {
            return;
        };
        let info = self.info(id);
        let hot = match self.hot.get(&id) {
            Some(&since) => {
                let latest = places.entry(place).or_insert(since);
                *latest = (*latest).max(since);
                true
            }
            None => places.contains_key(&place),
        };
        regrouping.hot += hot as usize;
        regrouping.owned += owner.is_some() as usize;
        let big = (info.count > split_at() || info.points > SPLIT_POINTS || hot) && depth < 32;
        if !big || hot || owner.is_some() {
            return self.split(id, node, info, big, hot, place, places, at, clips, depth, owner, regrouping, out);
        }
        // Nothing in it hot or split by the units before, as it was, it
        // makes what it made. A node changes under a new id, as do all
        // those it's in, and what's made is forgotten where the tree's sent
        // whole or a node's sent again under its id, see `apply` and `renew`
        let content = self.content(id);
        let same_clips = |was: &[(u32, [u32; 9], u64, bool)]| was.len() == clips.len() && was.iter().zip(clips.iter()).all(|((fill, at, content, alone), (now, m, now_alone))| fill == now && *at == bits(m) && *content == self.content(*now) && alone == now_alone);
        // Not by its place among the rest, as a layer put in or taken out
        // moves all after it to another. Nothing in it is hot, as whatever
        // something hot is in is hot too
        let known = {
            let mut hasher = rt::Mixer::new();
            (id, bits(&at)).hash(&mut hasher);
            hasher.finish()
        };
        if let Some(was) = regrouping.made.subtrees.remove(&known) {
            if was.id == id && was.content == content && was.depth == depth && was.at == bits(&at) && same_clips(&was.clips) && !was.keys.iter().any(|key| regrouping.last.contains_key(key)) {
                let start = out.len;
                out.again(was.units.clone());
                regrouping.keys.extend_from_slice(&was.keys);
                regrouping.subtrees.insert(known, Subtree { units: start..out.len, ..was });
                return;
            }
        }
        let (start, hot_before, owned_before, keys_before) = (out.len, regrouping.hot, regrouping.owned, regrouping.keys.len());
        self.split(id, node, info, big, hot, place, places, at, clips, depth, owner, regrouping, out);
        if regrouping.hot == hot_before && regrouping.owned == owned_before {
            let clips = clips.iter().map(|(fill, m, alone)| (*fill, bits(m), self.content(*fill), *alone)).collect();
            let keys = regrouping.keys[keys_before..].to_vec();
            regrouping.subtrees.insert(known, Subtree { id, content, depth, at: bits(&at), clips, units: start..out.len, keys });
        }
    }

    /// `expand` of node `id`, `big` if it's split into its children's units
    /// and `hot` if an edit in it goes on
    #[allow(clippy::too_many_arguments)]
    fn split(
        &self,
        id: u32,
        node: &Arc<Node>,
        info: Info,
        big: bool,
        hot: bool,
        place: u64,
        places: &mut IdMap<u64, std::time::Instant>,
        at: Matrix,
        clips: &mut Vec<Clip>,
        depth: u8,
        owner: Option<usize>,
        regrouping: &mut Regrouping,
        out: &mut Making,
    ) {
        let inner = |index: u64| {
            let mut hasher = rt::Mixer::new();
            (place, index).hash(&mut hasher);
            hasher.finish()
        };
        // Split under a mask, what's in it is clipped piece by piece where
        // Skia draws it, which shows where they meet along its edge, so only
        // where there's no other way to keep a change from redrawing much
        let many = info.count > split_at() && depth < 32;
        // Split now, a node that a unit the units made last was of, drawn
        // the same where it was, is split into what draws all it drew. Not
        // inside clips, which Skia draws around each unit
        let split_owner = |clips: &[Clip], regrouping: &mut Regrouping| match owner {
            Some(owner) => Some(owner),
            None if !clips.is_empty() || info.blends || info.custom => None,
            None => {
                let key = self.key_of(id, &at, clips);
                regrouping.keys.push(key);
                let owner = regrouping.last.get(&key).copied();
                regrouping.owned += owner.is_some() as usize;
                owner
            }
        };
        match node.op {
            Op::OcclusionScope | Op::Metadata | Op::CompositeTileGrid if big => {
                if let Some(child) = node.child {
                    let owner = split_owner(clips.as_slice(), regrouping);
                    // It draws its children too, which it isn't split into
                    if let Some(owner) = owner.filter(|_| !node.children.is_empty()) {
                        regrouping.broken.insert(owner);
                    }
                    return self.expand(child, inner(u64::MAX), places, at, clips, depth + 1, owner, regrouping, out);
                }
            }
            // A plane in flat content is that content, drawn alone only
            // where something in it blends
            Op::SpatialPlane if big && !info.blends && node.ext().spatial_plane_content_id.is_some_and(|content| !self.info(content).blends) => {
                if let Some(content) = node.ext().spatial_plane_content_id {
                    let owner = split_owner(clips.as_slice(), regrouping);
                    return self.expand(content, inner(u64::MAX), places, at, clips, depth + 1, owner, regrouping, out);
                }
            }
            Op::Group if big => {
                let owner = split_owner(clips.as_slice(), regrouping);
                for (index, &child) in node.children.iter().enumerate() {
                    self.expand(child, inner(index as u64), places, at, clips, depth + 1, owner, regrouping, out);
                }
                return;
            }
            Op::StaticTransformBinding if big => {
                if let (Some(child), Some(t)) = (node.child, node.transform) {
                    let owner = split_owner(clips.as_slice(), regrouping);
                    return self.expand(child, inner(u64::MAX), places, Matrix::concat(&at, &rt::to_matrix(&t)), clips, depth + 1, owner, regrouping, out);
                }
            }
            // Or while an edit in it goes on, as the view draws what's in
            // the same clips as one (see `vello::Fragment::cuts`)
            Op::Mask if (many || hot) && depth < 32 && matches!(node.mask_op, None | Some(MaskOpType::Normal)) => {
                if let (Some(color), Some(alpha), Some((fill, to))) = (node.color_node, node.alpha_node, node.alpha_node.and_then(|alpha| self.clip_of(alpha, false))) {
                    // Clipped piece by piece, it's drawn a little otherwise
                    if let Some(owner) = owner {
                        regrouping.broken.insert(owner);
                    }
                    clips.push((fill, Matrix::concat(&at, &to), !self.clips_as_box(alpha)));
                    regrouping.shared = None;
                    self.expand(color, inner(u64::MAX - 1), places, at, clips, depth + 1, None, regrouping, out);
                    clips.pop();
                    regrouping.shared = None;
                    return;
                }
            }
            _ => {}
        }
        let Some(bounds) = info.bounds.map(|bounds| at.map_rect(bounds).0) else {
            return;
        };
        let mut bounds = bounds;
        // A clip's place has its fill's own matrix in it already, which
        // the fill's bounds are in too
        for (fill, to, _) in clips.iter() {
            let own = self.forest.get(*fill).and_then(|fill| fill.transform).map_or(Matrix::default(), |own| rt::to_matrix(&own));
            let Some(clip) = own.invert().zip(self.info(*fill).bounds).map(|(back, clip)| Matrix::concat(to, &back).map_rect(clip).0) else {
                return;
            };
            if !bounds.intersect(clip) {
                return;
            }
        }
        // Past what numbers hold nothing's drawn, and all there is would
        // have no end, with no level to zoom out to that shows it
        if !bounds.is_finite() {
            return;
        }
        let shared = regrouping.shared.get_or_insert_with(|| Clips::of(clips)).clone();
        out.push(TreeUnit {
            key: self.key_of(id, &at, clips) as usize,
            place: Place { id, at, clips: shared },
            bounds,
            blends: info.blends,
            on_page: info.on_page,
            custom: info.custom,
            regroups: owner,
            kept_part: false,
            content: self.content(id),
        });
    }

    /// What unit `place` draws, with the matrices it's drawn with apart, so
    /// it can be told it draws the same as one before but for where floats
    /// round, though Figma sent it again in another space, as it does
    /// what's in a group whose bounds an edit moves
    pub fn look(&self, place: &Place) -> Look {
        let six = |m: &Matrix| {
            let mut values = [0.0f32; 9];
            m.get_9(&mut values);
            [values[0], values[1], values[2], values[3], values[4], values[5]]
        };
        let mut hasher = rt::Mixer::new();
        let (mut at, mut scales) = (Vec::new(), Vec::new());
        for (fill, m, alone) in place.clips.iter() {
            (self.content(*fill), alone).hash(&mut hasher);
            at.push(six(m));
        }
        let mut stack = vec![(place.id, place.at, 0u8)];
        while let Some((id, m, depth)) = stack.pop() {
            let Some(node) = self.forest.get(id).filter(|_| depth < DEPTH) else {
                u64::MAX.hash(&mut hasher);
                continue;
            };
            self.owns.get(&id).map_or(0, |own| own.1).hash(&mut hasher);
            let parts = node.children.len() + node.child.iter().len() + node.alpha_node.iter().len() + node.color_node.iter().len();
            for id in node.refs().skip(parts) {
                self.content(id).hash(&mut hasher);
            }
            // A transform draws nothing itself, but what's in it by its
            // matrix, any other node by its own and what's in it not
            let inner = match node.transform {
                Some(t) if node.op == Op::StaticTransformBinding => Matrix::concat(&m, &rt::to_matrix(&t)),
                Some(t) => {
                    at.push(six(&Matrix::concat(&m, &rt::to_matrix(&t))));
                    if parts > 0 {
                        at.push(six(&m));
                    }
                    m
                }
                // Where what's in it is drawn says where it is, but not
                // its scale, which its effects go by, unless they've a place
                // of their own, as the box a background blur stays in
                None if (parts > 0 || matches!(node.op, Op::Group | Op::Metadata | Op::OcclusionScope)) && !node.effect_placed() => {
                    let [a, b, _, c, d, _] = six(&m);
                    scales.push([a, b, c, d]);
                    m
                }
                // A 3D transform no perspective turns moves what's in it
                // by where it is across, see `own_hash`
                None if node.op == Op::SpatialTransform => {
                    let across = match node.ext().spatial_transform.as_slice() {
                        &[.., x, _, _, _, y, _, _, _, _, 0.0, 0.0, 0.0, 1.0] => (x, y),
                        _ => (0.0, 0.0),
                    };
                    at.push(six(&Matrix::concat(&m, &Matrix::translate(across))));
                    m
                }
                None => {
                    at.push(six(&m));
                    m
                }
            };
            stack.extend(Self::parts(node).rev().map(|id| (id, inner, depth + 1)));
        }
        Look { what: hasher.finish(), at, scales, clips: place.clips.len() }
    }

    /// Whether mask `op` shows all of `color` wherever its shape is at all,
    /// however see-through that is: a background blur does, and glass that's
    /// a box or in a layer. Glass of any other shape, on the page itself, is
    /// as see-through as that is
    pub(super) fn solid_mask(&self, op: MaskOpType, color: u32, layered: bool) -> bool {
        match op {
            MaskOpType::BackgroundBlur | MaskOpType::Pattern => true,
            MaskOpType::Glass => layered || !self.forest.get(color).is_some_and(|node| node.op == Op::Glass && glass_shaped(node)),
            _ => false,
        }
    }

    /// Whether what `color` shows takes nothing out of what's been drawn
    /// where there's nothing under it: a background blur doesn't, and glass
    /// that's an upright box straight on the page, as Figma draws that
    /// without a layer, unless it's lit, as its edge is lit over nothing too.
    /// `m` is how it's drawn
    pub(super) fn idle(&self, alpha: u32, color: u32, faint: bool, m: &Matrix) -> bool {
        let Some(node) = self.forest.get(color).filter(|node| node.op == Op::Glass) else { return true };
        !faint
            && !glass_lit(node)
            && !glass_shaped(node)
            && self.clip_of(alpha, false).is_some_and(|(fill, at)| self.boxed(fill, &Matrix::concat(m, &at)))
    }

    /// Whether a mask of `alpha` is a box upright in the mask's own space,
    /// which Figma clips to as it draws: what any other keeps, it draws in a
    /// layer of its own
    pub(super) fn clips_as_box(&self, alpha: u32) -> bool {
        self.clip_of(alpha, false).is_some_and(|(fill, at)| {
            let shape = self.forest.get(fill).and_then(|node| node.geometry.as_ref()?.path.as_ref()?.metadata.as_ref()).map(|metadata| metadata.shape());
            let square = match shape {
                Some(rt::Shape::Rect(_)) => true,
                Some(rt::Shape::RoundedRect { radii, .. }) => radii.iter().all(|radius| *radius == 0.0),
                _ => false,
            };
            square && at.is_scale_translate()
        })
    }

    /// Whether fill `id` is a box with even corners, upright as it's drawn by
    /// `m`
    fn boxed(&self, id: u32, m: &Matrix) -> bool {
        let shape = self.forest.get(id).and_then(|node| node.geometry.as_ref()?.path.as_ref()?.metadata.as_ref()).map(|metadata| metadata.shape());
        let even = match shape {
            Some(rt::Shape::Rect(_)) => true,
            Some(rt::Shape::RoundedRect { radii, .. }) => radii.iter().all(|radius| *radius == radii[0]),
            _ => false,
        };
        even && m.is_scale_translate()
    }

    /// Whether an inner shadow is in all of the fill `alpha`, whatever that's
    /// filled with, rather than where its fills are: Figma draws one that's
    /// the blur of a box, as those with a spread are, as boxes alone
    pub(super) fn boxed_shadow(&self, alpha: u32, color: u32, m: &Matrix) -> bool {
        let Some(node) = self.forest.get(alpha).filter(|node| node.op == Op::Fill) else { return false };
        let blur = self.forest.get(color).filter(|node| node.op == Op::Blur && node.radius.is_some_and(|radius| radius > 0.0));
        blur.and_then(|node| self.clip_of(node.child?, false)).is_some_and(|(cast, at)| self.boxed(cast, &Matrix::concat(m, &at)))
            && self.boxed(alpha, &Matrix::concat(m, &rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY))))
    }

    /// Where unit `place` is no more than something in a layer or blurred,
    /// how opaque that is or how far it's blurred, and what else of it there
    /// is. By the id of what's in it too, as some of it's drawn by its nodes
    pub fn worn(&self, place: &Place) -> Option<Worn> {
        let mut hasher = rt::Mixer::new();
        bits(&place.at).hash(&mut hasher);
        for (fill, m, alone) in place.clips.iter() {
            (self.content(*fill), bits(m), alone).hash(&mut hasher);
        }
        let (mut id, mut at) = (place.id, place.at);
        for _ in 0..16 {
            let node = self.forest.get(id)?;
            let mut refs = node.refs();
            let (Some(inner), None) = (refs.next(), refs.next()) else { return None };
            let by = match node.op {
                Op::Blend => Some(Wear::Opacity(node.opacity.unwrap_or(1.0))),
                Op::Blur if node.ext().blur_op_type != Some(rt::BlurOpType::Progressive) && node.ext().clamp.is_none() => Some(Wear::Blur(node.radius.unwrap_or(0.0))),
                Op::StaticTransformBinding | Op::OcclusionScope | Op::Metadata | Op::CompositeTileGrid | Op::Group => None,
                _ => return None,
            };
            let Some(by) = by else {
                own_hash(node).hash(&mut hasher);
                if let Some(t) = node.transform.as_ref().filter(|_| node.op == Op::StaticTransformBinding) {
                    at = Matrix::concat(&at, &rt::to_matrix(t));
                }
                id = inner;
                continue;
            };
            let mut worn = Node { opacity: None, radius: None, ..Node::clone(node) };
            // Only a progressive blur starts at another
            if let (Wear::Blur(_), Some(ext)) = (&by, &mut worn.ext) {
                ext.start_radius = None;
            }
            own_hash(&worn).hash(&mut hasher);
            (inner, self.content(inner)).hash(&mut hasher);
            return Some(Worn { node: id, what: hasher.finish(), by, at });
        }
        None
    }

    /// When node `id` is no more than an opaque shape, or a shape at all when
    /// it's `casting`, the fill node it is and where that's drawn, for a mask
    /// of it to be a clip instead
    pub(super) fn clip_of(&self, id: u32, casting: bool) -> Option<(u32, Matrix)> {
        let mut at = Matrix::default();
        let mut id = id;
        for _ in 0..8 {
            let node = self.forest.get(id)?;
            match node.op {
                Op::StaticTransformBinding => {
                    at = Matrix::concat(&at, &rt::to_matrix(&node.transform?));
                    id = node.child?;
                }
                Op::Group if node.children.len() == 1 => id = node.children[0],
                Op::OcclusionScope => id = node.child?,
                Op::Fill => {
                    let geometry = node.geometry.as_ref()?;
                    geometry.path.as_ref()?;
                    let opaque = !geometry.paints.is_empty()
                        && geometry.paints.iter().all(|paint| {
                            paint.kind == Some(PaintType::Solid) && (casting || !blends(paint.blend_mode) && paint.opacity.unwrap_or(1.0) >= 0.999 && paint.color.is_some_and(|color| color.a >= 0.999))
                        });
                    return opaque.then(|| (id, Matrix::concat(&at, &rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)))));
                }
                _ => return None,
            }
        }
        None
    }

    /// Custom effect node `id`'s effects, when they're of a kind that runs
    pub fn custom_effect(&self, id: u32) -> Option<CustomEffect> {
        let node = self.forest.get(id)?;
        if node.op != Op::CustomEffect {
            return None;
        }
        let ext = node.ext();
        // One run of effects over the node is all that's taken
        let [texture] = ext.custom_effect_textures.as_slice() else {
            return None;
        };
        let chain = effect_chain(texture)?;
        let area = ext.custom_effect_render_target_local_bounds?.to_skia();
        if chain.is_empty() || !area.is_finite() || area.is_empty() {
            return None;
        }
        let guid = texture.node_guid.unwrap_or_default();
        let child = node.child?;
        let to = Drawer::effect_space(node);
        let node_id = format!("{}:{}", guid.session_id, guid.local_id);
        Some(CustomEffect {
            key: format!("{}t{id}.{}", draw::EFFECT, self.content(id)),
            stand_in: super::render::stand_in(&node_id, self.content(child)),
            last_drawn: super::render::last_drawn(&node_id, area, &to),
            node: node_id,
            chain,
            area,
            to,
            child: Some(child),
        })
    }

    /// Node `id`'s shader fill `index`, counted as `custom_fills` does, as
    /// the effect host runs it: over the node's box in its own space, on
    /// nothing, as what it draws doesn't depend on what's under it
    pub fn custom_fill(&self, id: u32, index: usize) -> Option<CustomEffect> {
        let node = self.forest.get(id)?;
        let texture = custom_fills(node).nth(index)?.custom_effect_texture.as_ref()?;
        let chain = effect_chain(texture)?;
        let [w, h] = node.paint_size?;
        let area = Rect::from_wh(w, h);
        if chain.is_empty() || !area.is_finite() || area.is_empty() {
            return None;
        }
        // Each fill of a node runs on its own
        let node_id = match texture.node_guid {
            Some(guid) => format!("{}:{}f{index}", guid.session_id, guid.local_id),
            None => format!("t{id}f{index}"),
        };
        let content = self.content(id);
        Some(CustomEffect {
            key: format!("{}t{id}.{content}.{index}", draw::EFFECT),
            stand_in: super::render::stand_in(&node_id, content),
            last_drawn: super::render::last_drawn(&node_id, area, &Matrix::default()),
            node: node_id,
            chain,
            area,
            to: Matrix::default(),
            child: None,
        })
    }

    /// Custom effect node `id`'s effects, or with `fill`, its shader fill
    pub fn effect(&self, id: u32, fill: Option<usize>) -> Option<CustomEffect> {
        match fill {
            Some(index) => self.custom_fill(id, index),
            None => self.custom_effect(id),
        }
    }

    /// Whether the node whose effects image `key` is of is still here, as it
    /// was then
    pub fn runs(&self, key: &str) -> bool {
        super::render::tree_effect_of(key).is_some_and(|(id, content, _)| self.forest.get(id).is_some() && self.content(id) == content)
    }

    /// The outline of fill node `id`, in its own space
    pub(super) fn outline(&self, id: u32) -> Option<Path> {
        let node = self.forest.get(id)?;
        node.geometry.as_ref()?.path.as_ref().map(|path| self.skia_path(path))
    }

    /// The one node `id` draws, with nothing else done to it, and where
    fn alone(&self, mut id: u32, mut at: Matrix) -> Option<(&Node, Matrix)> {
        for _ in 0..8 {
            let node = self.forest.get(id)?;
            match node.op {
                Op::StaticTransformBinding => at = Matrix::concat(&at, &rt::to_matrix(&node.transform?)),
                Op::Group if node.children.len() == 1 => {
                    id = node.children[0];
                    continue;
                }
                Op::OcclusionScope => {}
                _ => return Some((node, Matrix::concat(&at, &rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY))))),
            }
            id = node.child?;
        }
        None
    }

    /// Where unit `place` is an opaque border all around inside a shape, that
    /// shape and how far what's in it may end under the border, drawn at `px`
    pub fn border(&self, images: &HashMap<String, Img>, place: &Place, px: f32) -> Option<Border> {
        let (node, at) = self.alone(place.id, place.at)?;
        let (outline, stroke, false) = framed(images, node)? else { return None };
        let scale = (px * at.scale_x().hypot(at.skew_y()).max(at.skew_x().hypot(at.scale_y()))).max(1e-6).log2().ceil().exp2();
        let (shape, stroke) = (self.skia_path(outline), self.skia_path(stroke));
        // No further than clears its smoothed edge, for a border made wider
        // to leave what's under it as it is
        let by = half_of_ring(&shape, &stroke)?.min(1.5 / scale);
        let mut rings = self.rings.lock().unwrap();
        if rings.len() > 256 {
            rings.clear();
        }
        let under = rings.entry((shape.generation_id(), stroke.generation_id(), Ring::Edge, scale.log2() as i32)).or_insert_with(|| under_ring(&shape, &stroke, by, scale).map(rt::Outline::new)).as_deref().cloned()?;
        let mut hasher = rt::Mixer::new();
        (outline.content(), bits(&at), by.to_bits()).hash(&mut hasher);
        Some(Border { of: outline.content(), at, under, key: hasher.finish() })
    }

    /// The outlines unit `place` may end at: those of its clips, by which of
    /// them each is, and its own where it's no more than a fill, each with
    /// where it is
    pub fn edges(&self, place: &Place) -> impl Iterator<Item = (Option<usize>, u64, Matrix)> + '_ {
        let of = |node: &Node| Some(node.geometry.as_ref()?.path.as_ref()?.content());
        let clips = place.clips.clone();
        let own = self.alone(place.id, place.at).filter(|(node, _)| node.op == Op::Fill).and_then(|(node, at)| Some((None, of(node)?, at)));
        (0..clips.len()).filter_map(move |index| Some((Some(index), of(self.forest.get(clips[index].0)?)?, clips[index].1))).chain(own)
    }

    /// Ids of nodes under the absolute `point`, from the top-level one down
    pub fn hit(&self, point: (f32, f32)) -> Vec<String> {
        let mut out = Vec::new();
        let Some(&root) = self.roots.first() else {
            return out;
        };
        let mut id = root;
        let mut at = Matrix::default();
        for _ in 0..64 {
            let Some(node) = self.forest.get(id) else { break };
            let inside = |child: u32, at: &Matrix| {
                self.info(child).bounds.is_some_and(|bounds| {
                    let bounds = at.map_rect(bounds).0;
                    point.0 >= bounds.left && point.0 <= bounds.right && point.1 >= bounds.top && point.1 <= bounds.bottom
                })
            };
            let next = match node.op {
                Op::Group => node.children.iter().rev().copied().find(|&child| inside(child, &at)),
                Op::StaticTransformBinding => {
                    at = Matrix::concat(&at, &rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)));
                    node.child
                }
                Op::Mask => node.color_node,
                _ => node.child,
            };
            out.push(format!("{id} {:?}", node.op));
            match next {
                Some(next) => id = next,
                None => break,
            }
        }
        out
    }

    /// What Figma clears its canvas to, if opaque, whether the page shows a
    /// checkerboard, and whether that's the dark one
    pub fn background(&self) -> Option<(Option<Color4f>, bool, bool)> {
        let header = self.header.as_ref()?;
        let [r, g, b, a] = header.bg;
        let opaque = (a >= 0.999).then(|| Color4f::new(r, g, b, 1.0));
        Some((opaque, opaque.is_none() && header.checker != 0, header.checker == 3))
    }
}

fn finite(value: Option<f32>) -> f32 {
    value.filter(|value| value.is_finite()).unwrap_or(0.0).max(0.0)
}

pub(super) fn pass_through(mode: Option<rt::BlendMode>) -> bool {
    matches!(mode, None | Some(rt::BlendMode::None) | Some(rt::BlendMode::PassThrough))
}

/// Whether glass `node` lights its edge
pub(super) fn glass_lit(node: &Node) -> bool {
    node.ext().light_intensity.is_some_and(|light| light.is_finite() && light > 0.0)
}

/// Whether glass `node` lights its edge where nothing's under any of it, as
/// Figma draws a box of it, straight over what it's on, where it draws a
/// shape only where something's under some of it
pub(super) fn lit_over_nothing(node: &Node) -> bool {
    node.op == Op::Glass && glass_lit(node) && !glass_shaped(node)
}

/// Whether glass `node` is of a shape of its own, not a box
pub(super) fn glass_shaped(node: &Node) -> bool {
    let ext = node.ext();
    ext.glass_rect_corner_info.is_none() || ext.fill_index.is_some()
}

/// An outline that something else drawn cuts at: whatever has it too, at the
/// same place, reaches under or past that instead, or both would smooth the
/// same edge and what's beneath show through
struct Edge {
    outline: Path,
    /// From its space to the canvas's pixels
    at: Matrix,
    instead: Path,
}

/// Whether `a` and `b` put things in the same place, but for how they round
pub fn same_place(a: &Matrix, b: &Matrix) -> bool {
    let (mut p, mut q) = ([0.0f32; 9], [0.0f32; 9]);
    a.get_9(&mut p);
    b.get_9(&mut q);
    p.iter().zip(&q).enumerate().all(|(n, (p, q))| (p - q).abs() <= if matches!(n, 2 | 5) { 1e-2 } else { 1e-7 + p.abs() * 1e-4 })
}

/// Which of the outlines under a border, in `Tree::rings`: halfway under one
/// inside or outside, or only as far in as clears the shape's edge
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Ring {
    Under,
    Over,
    Edge,
}

/// The outline of `node` and that of its border, where it has an opaque one
/// inside or outside it, and whether that's outside
fn framed<'n>(images: &HashMap<String, Img>, node: &'n Node) -> Option<(&'n rt::Path, &'n rt::Path, bool)> {
    if node.op != Op::FillStroke || !node.ext().instance_transforms.is_empty() {
        return None;
    }
    let out = match node.stroke_mode? {
        rt::StrokeMask::Inside => false,
        rt::StrokeMask::Outside => true,
        _ => return None,
    };
    let ([fill], [stroke]) = (&node.fill_geometries[..], &node.stroke_geometries[..]) else { return None };
    let hides = |paint: &Arc<rt::Paint>| paint.kind.unwrap_or(PaintType::Solid) == PaintType::Solid && !seen_through(images, paint);
    stroke.paints.iter().any(hides).then_some(())?;
    Some((fill.path.as_ref()?, stroke.path.as_ref()?, out))
}

/// The convex `outline` as far out as the middle of `stroke`, the part of it
/// kept outside. None unless that goes all the way around
fn over_ring(outline: &Path, stroke: &Path, scale: f32) -> Option<Path> {
    let by = half_of_ring(outline, stroke)?;
    let mut pen = Paint::default();
    pen.set_style(skia_safe::PaintStyle::Stroke).set_stroke_width(2.0 * by);
    let mut ring = skia_safe::PathBuilder::new();
    skia_safe::path_utils::fill_path_with_paint(outline, &pen, &mut ring, None, Some(Matrix::scale((scale, scale)))).then_some(())?;
    let grown = outline.op(&ring.detach(), skia_safe::PathOp::Union)?;
    let covered = |line: &[Point]| {
        let parts = ((line[1] - line[0]).length() / (2.0 * by)).ceil().clamp(1.0, 64.0);
        (0..parts as usize).all(|part| stroke.contains(line[0] + (line[1] - line[0]) * ((part as f32 + 0.5) / parts)))
    };
    let covered = flat(&grown, scale).iter().all(|rec| rec.verb() != skia_safe::PathVerb::Line || covered(rec.points()));
    (!grown.is_empty() && covered).then_some(grown)
}

/// Half of how far `stroke` reaches out of the convex `outline` it's all
/// around: it's as far in
fn half_of_ring(outline: &Path, stroke: &Path) -> Option<f32> {
    let (all, wide) = (outline.bounds(), stroke.bounds());
    let by = (all.left - wide.left).min(all.top - wide.top).min(wide.right - all.right).min(wide.bottom - all.bottom) / 2.0;
    (outline.is_convex() && by > 0.0).then_some(by)
}

/// The convex `outline` moved in `by`, up to halfway under `stroke`, the part
/// of it kept inside, in lines. None unless that goes all the way around
fn under_ring(outline: &Path, stroke: &Path, by: f32, scale: f32) -> Option<Path> {
    use skia_safe::PathVerb;
    let by = by as f64;
    let mut corners: Vec<[f64; 2]> = Vec::new();
    for rec in flat(outline, scale).iter() {
        if let Some(&at) = rec.points().last().filter(|_| matches!(rec.verb(), PathVerb::Move | PathVerb::Line)) {
            let at = [at.x as f64, at.y as f64];
            if corners.last().is_none_or(|last| (last[0] - at[0]).hypot(last[1] - at[1]) > 1e-4) {
                corners.push(at);
            }
        }
    }
    let ends = |n: usize| (corners[n], corners[(n + 1) % corners.len()]);
    let turn: f64 = (0..corners.len()).map(|n| ends(n)).map(|(p, q)| p[0] * q[1] - q[0] * p[1]).sum::<f64>().signum();
    // Cut by each of its sides moved in
    let mut left = corners.clone();
    for n in 0..corners.len() {
        let (p, q) = ends(n);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let long = dx.hypot(dy);
        if long < 1e-4 {
            continue;
        }
        let inside = |at: &[f64; 2]| turn * (dx * (at[1] - p[1]) - dy * (at[0] - p[0])) / long - by;
        let mut cut = Vec::with_capacity(left.len() + 1);
        for n in 0..left.len() {
            let (a, b) = (left[n], left[(n + 1) % left.len()]);
            let (u, v) = (inside(&a), inside(&b));
            if u >= 0.0 {
                cut.push(a);
            }
            if (u >= 0.0) != (v >= 0.0) {
                let t = u / (u - v);
                cut.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        left = cut;
    }
    let points: Vec<Point> = left.iter().map(|at| Point::new(at[0] as f32, at[1] as f32)).collect();
    // One with gaps, or without some of its sides, leaves the edge there to
    // what's under it
    let covered = (0..points.len()).all(|n| {
        let (a, b) = (points[n], points[(n + 1) % points.len()]);
        let parts = ((b - a).length() / (2.0 * by as f32)).ceil().clamp(1.0, 64.0);
        (0..parts as usize).all(|part| stroke.contains(a + (b - a) * ((part as f32 + 0.5) / parts)))
    });
    (points.len() > 2 && covered).then(|| Path::polygon(&points, true, None, None))
}

/// Whether any of `paints` is laid over the size of what it paints, so a
/// brush's stamps show parts of one that goes along the whole stroke
pub(super) fn laid(paints: &[Arc<rt::Paint>]) -> bool {
    paints.iter().any(|paint| paint.kind.unwrap_or(PaintType::Solid) != PaintType::Solid)
}

/// Whether what's under `paint` shows through it, by what's known of its image
pub(super) fn seen_through(images: &HashMap<String, Img>, paint: &rt::Paint) -> bool {
    let kind = paint.kind.unwrap_or(PaintType::Solid);
    blends(paint.blend_mode)
        || paint.opacity.unwrap_or(1.0) < 1.0
        || match kind {
            PaintType::Solid => rgba(paint.color.unwrap_or_default()).a < 1.0,
            PaintType::Image => image_key(paint).and_then(|key| images.get(&key)).is_some_and(|img| !img.opaque),
            _ => paint.gradient.as_ref().is_some_and(|ramp| ramp.stops.iter().any(|stop| rgba(stop.color).a < 1.0)),
        }
}

/// Whether any of `paints` is a pattern, which starts from the corner of what
/// it's drawn in
fn patterned(paints: &[Arc<rt::Paint>]) -> bool {
    paints.iter().any(|paint| paint.kind == Some(PaintType::Pattern))
}

/// `paints` a shape has one over another, in those Figma cuts by its edge
/// once: all of them, but where one blends each is on its own
pub(super) fn sharing_an_edge(paints: &[Arc<rt::Paint>]) -> impl Iterator<Item = &[Arc<rt::Paint>]> {
    let most = if paints.iter().any(|paint| blends(paint.blend_mode)) { 1 } else { paints.len().max(1) };
    paints.chunks(most)
}

/// The stamps of brush stroke `node`, where any of its paints shows what's
/// under it: Figma puts each of those on once over all the stamps, however
/// many of them are over each other
pub(super) fn stamped_as_one<'n>(images: &HashMap<String, Img>, node: &'n Node) -> Option<&'n rt::Geometry> {
    let [geometry] = &node.fill_geometries[..] else { return None };
    (node.op == Op::ScatterBrushFill && node.ext().instance_transforms.len() > 1 && geometry.paints.iter().any(|paint| seen_through(images, paint))).then_some(geometry)
}

/// A blend mode that reaches what's drawn before
pub(super) fn blends(mode: Option<rt::BlendMode>) -> bool {
    !matches!(mode, None | Some(rt::BlendMode::None) | Some(rt::BlendMode::PassThrough) | Some(rt::BlendMode::Normal))
}

/// The blend mode's name as the plugin API gives it, for draw.rs
fn blend_name(mode: rt::BlendMode) -> Option<&'static str> {
    use rt::BlendMode::*;
    Some(match mode {
        None | PassThrough | Normal => return Option::None,
        Darken => "DARKEN",
        Multiply => "MULTIPLY",
        LinearBurn => "LINEAR_BURN",
        ColorBurn => "COLOR_BURN",
        Lighten => "LIGHTEN",
        Screen => "SCREEN",
        LinearDodge => "LINEAR_DODGE",
        ColorDodge => "COLOR_DODGE",
        Overlay => "OVERLAY",
        SoftLight => "SOFT_LIGHT",
        HardLight => "HARD_LIGHT",
        Difference => "DIFFERENCE",
        Exclusion => "EXCLUSION",
        Hue => "HUE",
        Saturation => "SATURATION",
        Color => "COLOR",
        Luminosity => "LUMINOSITY",
        Unknown(_) => return Option::None,
    })
}

pub(super) fn rgba(color: rt::Color) -> Rgba {
    Rgba { r: color.r, g: color.g, b: color.b, a: color.a }
}

/// Draws the tree onto a canvas whose matrix maps absolute coordinates to
/// pixels, `px` of them a unit
pub struct Drawer<'a> {
    pub tree: &'a Tree,
    pub images: &'a HashMap<String, Img>,
    pub kit: &'a Kit,
    pub canvas: &'a Canvas,
    pub px: f32,
    pub counts: Counts,
    pub missing_images: Vec<(String, f64)>,
    pub sharper_images: Vec<(String, f64)>,
    pub used_images: Vec<(String, f64)>,
    pub aa: bool,
    /// How far into a pixel it's drawn from, where `px` is just what it's
    /// drawn at, rather than near it, and whether anything went by that
    pub phase: Option<(f32, f32)>,
    pub phased: bool,
    /// Edges aren't smoothed, though all else is as it would be
    hard: bool,
    pub draft: bool,
    /// Draws what casts a silhouette: every paint solid wherever it's at
    /// all, an image's texels before they're smoothed, as Figma casts
    /// shadows
    cast: bool,
    /// Whether what casts a silhouette is a luminance mask, whose fills are
    /// as light as can be in it, but solid ones, which are black
    lit: bool,
    /// Whether what casts a silhouette does wherever its shape is, see
    /// `Tree::boxed_shadow`
    whole: bool,
    /// Whether anything it's drawn in a pattern's tile has a shader that takes
    /// long without a GPU
    slow: bool,
    /// How much smaller than its source what's drawn is, in a pattern's tile
    factor: f32,
    /// How many times rounder and more blurred than they are boxes are drawn,
    /// see `Drawer::shadow_inside`
    swollen: f32,
    /// The color a silhouette's drawn in, rather than in a layer of it
    shade: Option<skia_safe::ColorFilter>,
    /// The page's color, under what a background blur blurs: it shows none
    /// of what it's over as it is, so where that's see-through, it's the page
    pub page: Option<Color4f>,
    /// The next blur is one of what's behind
    on_page: bool,
    /// Whether it draws in a layer of Figma's, see `Tree::solid_mask`
    layered: bool,
    /// Whether it draws in a see-through layer, see `Tree::idle`
    faint: bool,
    /// Whether the layer it draws in started with nothing in it, as
    /// `Drawer::fresh` in vello.rs
    fresh: bool,
    depth: u8,
    patterns: u8,
    /// Where what's drawn can show, in device pixels: inside the masks
    /// it's in, so what's masked away isn't drawn at all
    within: Option<Rect>,
    /// Where the stamp of a brush being painted is on its stroke
    stamp: Option<Matrix>,
    /// Outlines something around or over what's drawn cuts at, the last
    /// first
    edges: Vec<Edge>,
    /// What tells which way a plane faces, see `spatial::faces_away`
    pub(super) facing: spatial::M4,
    /// In a plane drawn with a perspective, what takes the canvas's matrix
    /// to one without that's nearest it, see `ctm`
    pub(super) lens: Option<Matrix>,
    /// In a plane of a composition, the planes drawn before it
    pub(super) behind: Option<spatial::Behind>,
    /// The next glass is of this node's silhouette, where it isn't a box
    glass_of: Option<u32>,
    /// For what a custom effect runs on: images made smaller than they're
    /// here, by how big they are, to draw each at `EFFECT_TEXELS` whichever
    /// copy of it came first
    pub fitted: Option<&'a Fitted>,
    /// Those `fitted` is still to have, by how big it's to have them
    pub bigger_images: Vec<(String, u32)>,
}

/// Pixels each way the image glass bends is made at most
const MOST_UNDER_GLASS: f32 = 4096.0;

/// Images as big as something draws them, by key and their longer side
pub type Fitted = HashMap<(String, u32), Img>;

/// Texels a pixel the images a custom effect runs on have at least, and no
/// more than twice as many. From Figma's own pictures, half as big they're
/// further from how it draws them, and twice as big they're no closer
const EFFECT_TEXELS: f32 = 2.0;

impl<'a> Drawer<'a> {
    pub fn new(tree: &'a Tree, images: &'a HashMap<String, Img>, kit: &'a Kit, canvas: &'a Canvas, px: f32) -> Self {
        Drawer {
            tree,
            images,
            kit,
            canvas,
            px,
            counts: Counts::default(),
            missing_images: Vec::new(),
            sharper_images: Vec::new(),
            used_images: Vec::new(),
            aa: true,
            phase: None,
            phased: false,
            hard: false,
            draft: false,
            cast: false,
            lit: false,
            whole: false,
            slow: false,
            factor: 1.0,
            swollen: 1.0,
            shade: None,
            page: None,
            on_page: false,
            layered: false,
            faint: false,
            fresh: false,
            depth: 0,
            patterns: 0,
            within: None,
            stamp: None,
            edges: Vec::new(),
            facing: spatial::IDENTITY,
            lens: None,
            behind: None,
            glass_of: None,
            fitted: None,
            bigger_images: Vec::new(),
        }
    }

    /// The canvas's matrix, for what goes by how big it draws: with a
    /// perspective that's different everywhere, so it's as big as about
    /// the nearest of the plane that shows
    fn ctm(&self) -> Matrix {
        let m = self.canvas.local_to_device_as_3x3();
        match &self.lens {
            Some(lens) => {
                let mut values = [0.0f32; 9];
                Matrix::concat(lens, &m).get_9(&mut values);
                let w = if values[8].is_finite() && values[8].abs() > 1e-12 { values[8] } else { 1.0 };
                Matrix::new_all(values[0] / w, values[1] / w, values[2] / w, values[3] / w, values[4] / w, values[5] / w, 0.0, 0.0, 1.0)
            }
            None => m,
        }
    }

    /// Unit `place`: its node inside its clips
    pub fn place(&mut self, place: &Place) {
        self.canvas.save();
        let fresh = self.fresh;
        self.fresh |= place.clips.iter().any(|(.., alone)| *alone);
        for (fill, at, _) in place.clips.iter() {
            if let Some(outline) = self.tree.outline(*fill) {
                self.canvas.clip_path(&self.cutting(outline.with_transform(at)), ClipOp::Intersect, self.smooth());
                super::emit::clip(self.canvas);
            }
        }
        self.canvas.concat(&place.at);
        self.draw(place.id);
        self.fresh = fresh;
        self.canvas.restore();
    }

    fn flat(&self, bounds: Rect) -> bool {
        bounds.width().max(bounds.height()) * self.device_scale() < small(1)
    }

    fn device_scale(&self) -> f32 {
        let m = self.ctm();
        m.scale_x().hypot(m.skew_y()).max(m.skew_x().hypot(m.scale_y())) * self.px
    }

    /// `volatile` to clip by. An upright box Figma cuts at whole texels, each
    /// edge to the nearest, the next where it's right between two, not at
    /// those whose middles are in it, and so does Skia
    fn cutting(&self, mut path: Path) -> Path {
        if !self.hard || path.is_rect().is_none() {
            return self.volatile(path);
        }
        // Right between but for how where it is rounds, too
        let to = self.ctm();
        let least = 1.0 / 128.0 / self.px;
        if to.is_scale_translate() {
            path = path.with_offset((least / to.scale_x(), least / to.scale_y()));
        }
        path.set_is_volatile(true);
        path
    }

    fn volatile(&self, mut path: Path) -> Path {
        if !self.aa {
            path.set_is_volatile(true);
        }
        if self.hard {
            let mut to = self.ctm();
            to.post_scale((self.px, self.px), None);
            return off_middles(&flat(&path, self.device_scale()), &to);
        }
        // Skia draws a corner's curve and the line before it apart: seen in
        // perspective, a pixel between them is too light or dark by how
        // where it is rounds
        if self.lens.is_some() && path.is_convex() {
            return flat(&path, self.device_scale());
        }
        path
    }

    pub fn draw(&mut self, id: u32) {
        if self.depth >= DEPTH {
            return;
        }
        let Some(node) = self.tree.node(id).cloned() else {
            return;
        };
        let info = self.tree.info(id);
        let Some(bounds) = info.bounds else {
            return;
        };
        let device = self.device_scale();
        if bounds.width().max(bounds.height()) * device < if self.draft { 2.0 } else { small(0).max(0.5) } {
            return;
        }
        let within = self.within;
        if let Some(inside) = within {
            let m = self.canvas.local_to_device_as_3x3();
            if !Rect::intersects2(&m.map_rect(bounds).0, &inside) {
                return;
            }
            // What moves or repeats what's in it shows it outside where it
            // is, and a blur shows what's just outside where it shows
            if node.op == Op::Blur {
                let radius = finite(node.radius).max(finite(node.ext().start_radius));
                let scale = m.scale_x().hypot(m.skew_y()).max(m.skew_x().hypot(m.scale_y()));
                let spread = 2.0 * radius * scale + 2.0;
                self.within = Some(inside.with_outset((spread, spread)));
            } else if !keeps_place(node.op) {
                self.within = None;
            }
        }
        self.depth += 1;
        // What's blurred or cast shows past where it's cut
        let kept = matches!(node.op, Op::Group | Op::StaticTransformBinding | Op::Fill | Op::FillStroke | Op::Blend | Op::OcclusionScope | Op::Metadata) || node.op == Op::Mask && node.mask_op.unwrap_or(MaskOpType::Normal) == MaskOpType::Normal;
        let edges = (!kept && !self.edges.is_empty()).then(|| std::mem::take(&mut self.edges));
        self.op(&node, bounds);
        if let Some(edges) = edges {
            self.edges = edges;
        }
        self.depth -= 1;
        self.within = within;
    }

    pub(super) fn op(&mut self, node: &Node, bounds: Rect) {
        let ext = node.ext();
        match node.op {
            Op::Group => {
                let mut n = 0;
                while let Some(&child) = node.children.get(n) {
                    let shaded = if self.lens.is_some() { self.shaded_inside(&node.children[n..]) } else { 0 };
                    // A frame's border comes after what's in it
                    let border = node.children.get(n + 1 + shaded).filter(|_| self.lens.is_some()).and_then(|&next| self.tree.node(next));
                    let edges = self.edges.len();
                    self.edges.extend(border.and_then(|node| self.bordered(node, &rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)))));
                    if shaded == 0 || self.cut_as_one(&node.children[n..=n + shaded]).is_none() {
                        self.draw(child);
                    } else {
                        n += shaded;
                    }
                    self.edges.truncate(edges);
                    n += 1;
                }
            }
            Op::StaticTransformBinding => {
                let Some(child) = node.child else { return };
                self.canvas.save();
                self.canvas.concat(&rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)));
                self.draw(child);
                self.canvas.restore();
            }
            Op::Fill => {
                self.counts.native += 1;
                let Some(geometry) = &node.geometry else { return };
                let Some(path) = &geometry.path else { return };
                let mut path = match path.metadata.as_ref().map(|metadata| metadata.shape()) {
                    Some(rt::Shape::RoundedRect { radii, .. }) if self.swollen != 1.0 => {
                        let radius = radii[0] * self.swollen;
                        Path::rrect(RRect::new_rect_xy(self.tree.skia_path(path).bounds(), radius, radius), None)
                    }
                    _ => self.tree.skia_path(path),
                };
                self.canvas.save();
                self.canvas.concat(&rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)));
                if !patterned(&geometry.paints) {
                    path = self.past_edge(path, &Matrix::default());
                }
                self.paints(node, &geometry.paints, &path);
                self.canvas.restore();
            }
            Op::FillStroke | Op::ScatterBrushFill | Op::ScatterBrushFillStroke => {
                self.counts.native += 1;
                let instances: Vec<Matrix> =
                    if ext.instance_transforms.is_empty() { vec![Matrix::default()] } else { ext.instance_transforms.iter().map(rt::to_matrix).collect() };
                if let Some(geometry) = stamped_as_one(self.images, node).filter(|_| !self.cast) {
                    return self.stamped(node, geometry, &instances);
                }
                for instance in instances {
                    self.canvas.save();
                    self.canvas.concat(&rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)));
                    self.canvas.concat(&instance);
                    let was = std::mem::replace(&mut self.stamp, (node.op != Op::FillStroke).then_some(instance));
                    self.fill_stroke(node);
                    self.stamp = was;
                    self.canvas.restore();
                }
            }
            Op::FillGlyphs => {
                self.counts.native += 1;
                let Some(glyphs) = &ext.painted_glyph_geometry else { return };
                let mut outline = skia_safe::PathBuilder::new();
                for glyph in &glyphs.glyphs {
                    let Some(path) = &glyph.path else { continue };
                    outline.add_path(&self.tree.skia_path(path).with_transform(&glyph.matrix()), None);
                }
                let outline = outline.detach();
                self.canvas.save();
                self.canvas.concat(&rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)));
                for paint in &glyphs.paints {
                    self.paint(node, paint, &outline);
                }
                self.canvas.restore();
            }
            Op::Blend => {
                let Some(child) = node.child else { return };
                let opacity = node.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
                if self.cast {
                    // A silhouette is solid however see-through what casts it
                    self.draw(child);
                    return;
                }
                if opacity <= 0.0 {
                    return;
                }
                let within = self.tree.info(child);
                // What's in a layer that passes through blends with what's
                // under that, and is in place of it as a background blur is,
                // by as much of it as the layer's opaque
                if (within.on_page || within.blends) && opacity < 0.999 && pass_through(node.blend_mode) && !skip(2) {
                    let mut paint = Paint::default();
                    paint.set_blender(Blender::arithmetic(0.0, opacity, 1.0 - opacity, 0.0, true));
                    self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&paint).flags(SaveLayerFlags::INIT_WITH_PREVIOUS));
                    super::emit::layer(self.canvas, Some(&bounds));
                    let faint = std::mem::replace(&mut self.faint, true);
                    self.draw_layered(child);
                    self.faint = faint;
                    self.canvas.restore();
                    return;
                }
                let isolate = !pass_through(node.blend_mode);
                if (opacity >= 0.999 && !blends(node.blend_mode) && !isolate) || skip(2) || self.flat(bounds) {
                    self.draw(child);
                    return;
                }
                count(2, 1);
                let mut paint = Paint::default();
                paint.set_alpha_f(opacity);
                self.set_blend(&mut paint, node.blend_mode);
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&paint));
                super::emit::layer(self.canvas, Some(&bounds));
                let fresh = std::mem::replace(&mut self.fresh, true);
                self.draw_layered(child);
                self.fresh = fresh;
                self.canvas.restore();
            }
            Op::Blur => {
                if node.child.is_none() && self.composited(node).is_none() {
                    return;
                }
                if ext.blur_op_type == Some(rt::BlurOpType::Progressive) {
                    return self.progressive(node, bounds);
                }
                let sigma = draw::tent_sigma((finite(node.radius) * self.swollen) as f64);
                let bounds = if self.swollen > 1.0 { bounds.with_outset((3.0 * sigma, 3.0 * sigma)) } else { bounds };
                if (sigma <= 0.0 && !(self.on_page && self.page.is_some())) || skip(4) || self.flat(bounds) {
                    self.on_page = false;
                    return self.blurred(node);
                }
                count(3, 1);
                self.blur(node, sigma, bounds);
            }
            Op::HardMaskWithColor => {
                let Some(alpha) = node.alpha_node else { return };
                if skip(8) || self.flat(bounds) {
                    return;
                }
                let color = node.color.unwrap_or_default();
                let shade = color_filters::blend(draw::solid_color(rgba(color), 1.0).to_color(), BlendMode::SrcIn);
                // A silhouette drawn at once comes out the same colored as
                // it's drawn, as a text's shadow is, without a layer each
                if !self.cast && self.single_draw(alpha) {
                    let was = std::mem::replace(&mut self.shade, shade);
                    self.cast_with(alpha);
                    self.shade = was;
                    return;
                }
                let mut paint = Paint::default();
                if !self.cast {
                    paint.set_color_filter(shade);
                }
                count(4, 1);
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&paint));
                super::emit::layer(self.canvas, Some(&bounds));
                self.cast_with(alpha);
                self.canvas.restore();
            }
            Op::Mask if skip(1) || self.flat(bounds) => {
                if let Some(color) = node.color_node {
                    self.draw(color);
                }
            }
            Op::Mask => self.mask(node, bounds),
            Op::Noise => {
                let Some(child) = node.child else { return };
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
                super::emit::layer(self.canvas, Some(&bounds));
                let fresh = std::mem::replace(&mut self.fresh, true);
                self.draw(child);
                self.fresh = fresh;
                if !self.cast {
                    self.noise(node, bounds);
                }
                self.canvas.restore();
            }
            Op::Grain => {
                let Some(child) = node.child else { return };
                if self.lens.is_some() && self.aa && !self.cast && self.grain_between(node, child, bounds).is_some() {
                    return;
                }
                let filter = if self.cast { None } else { self.grain(node) };
                let mut paint = Paint::default();
                paint.set_image_filter(filter);
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&paint));
                super::emit::layer(self.canvas, Some(&bounds));
                let fresh = std::mem::replace(&mut self.fresh, true);
                self.draw(child);
                self.fresh = fresh;
                self.canvas.restore();
            }
            Op::CustomEffect if !self.cast && self.custom_effect(node.id) => {}
            Op::Glass if !self.cast && (node.child.is_some() || self.composited(node).is_some()) => {
                self.glass(node, bounds);
            }
            Op::CustomEffect | Op::CustomEffectFill | Op::Glass => {
                // Drawn without the effect until it's run, or where it can't
                // be, as Figma would if it couldn't run it
                self.counts.approximate += 1;
                for child in node.child.into_iter().chain(node.children.iter().copied()) {
                    self.draw(child);
                }
            }
            // A plane in flat content is that content, and where facing's
            // told from if it says so
            Op::SpatialPlane => {
                let Some(content) = ext.spatial_plane_content_id else { return };
                let was = self.facing;
                if ext.spatial_plane_resets_facing {
                    self.facing = spatial::IDENTITY;
                }
                self.plane(content, ext.spatial_plane_blend_mode);
                self.facing = was;
            }
            Op::SpatialTransform | Op::SpatialComposition => self.spatial(node.id),
            Op::Metadata if spatial::hides_back(node) && spatial::faces_away(&self.facing) => {}
            _ => {
                for child in node.child.into_iter().chain(node.children.iter().copied()) {
                    self.draw(child);
                }
            }
        }
    }

    /// A plane's `content`, alone where something in it blends, so that
    /// reaches no further than the plane, which is put down with `blend`
    fn plane(&mut self, content: u32, blend: Option<rt::BlendMode>) {
        let info = self.tree.info(content);
        let Some(bounds) = info.bounds else { return };
        if self.cast || !(info.blends || blends(blend)) || skip(2) || self.flat(bounds) {
            return self.draw(content);
        }
        count(2, 1);
        let mut paint = Paint::default();
        self.set_blend(&mut paint, blend);
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&paint));
        super::emit::layer(self.canvas, Some(&bounds));
        self.draw(content);
        self.canvas.restore();
    }

    /// 3D node `id`, reached from flat content: its planes back to front,
    /// each its content drawn through the plane's matrix, inside the lines
    /// other planes cut it along
    fn spatial(&mut self, id: u32) {
        let plan = self.tree.plan(id);
        let apart = plan.reach.filter(|_| plan.apart && !self.cast && !skip(2));
        if let Some(reach) = apart {
            count(2, 1);
            self.canvas.save_layer(&SaveLayerRec::default().bounds(&reach));
            super::emit::layer(self.canvas, Some(&reach));
        }
        self.canvas.save();
        self.canvas.translate(plan.origin);
        let m = self.canvas.local_to_device_as_3x3();
        let was = self.behind.take();
        for (drawn, layer) in plan.layers.iter().enumerate() {
            self.behind = spatial::Behind::under(&plan, drawn, m, was.as_ref());
            self.canvas.save();
            self.layer(layer);
            self.canvas.restore();
        }
        self.behind = was;
        self.canvas.restore();
        if apart.is_some() {
            self.canvas.restore();
        }
    }

    /// `layer` of a plan, in the plan's space, which leaves the canvas in
    /// the layer's own
    fn layer(&mut self, layer: &spatial::Layer) {
        let (facing, lens, within) = (self.facing, self.lens, self.within);
        let mut seen = None;
        if !layer.affine {
            // How big it's drawn goes by what of it could show here, and
            // it isn't drawn where none could. That's with room, as
            // where a plane nears the eye a matrix places it coarsely
            let m = Matrix::concat(&self.canvas.local_to_device_as_3x3(), &layer.to);
            let near = self.canvas.device_clip_bounds().and_then(|clip| {
                let room = 2.0 + 0.5 * clip.width().max(clip.height()) as f32;
                spatial::lens(&m, &layer.outline, Rect::from(clip).with_outset((room, room)), SHARPEST / self.px)
            });
            let Some(near) = near else { return };
            seen = m.invert().map(|back| Matrix::concat(&near, &back));
        }
        if !layer.cuts.is_empty() {
            // A pixel in units, and what could show of it with room
            // for its smoothed edges
            let pixel = 1.0 / self.device_scale().max(1e-6);
            let Some(points) = spatial::cut(layer.bounds.with_outset((2.0 * pixel, 2.0 * pixel)), &layer.cuts, pixel as f64) else { return };
            let points: Vec<skia_safe::Point> = points.into_iter().map(skia_safe::Point::from).collect();
            self.canvas.clip_path(&self.volatile(Path::polygon(&points, true, None, None)), ClipOp::Intersect, self.smooth());
            super::emit::clip(self.canvas);
        }
        self.canvas.concat(&layer.to);
        if !layer.affine {
            self.lens = seen;
            self.within = None;
        }
        self.facing = layer.facing;
        self.plane(layer.content, layer.blend);
        (self.facing, self.lens, self.within) = (facing, lens, within);
    }

    /// The planes under `node`, a background blur or glass, that Figma
    /// leaves out of what it sends as under it
    fn composited(&self, node: &Node) -> Option<spatial::Behind> {
        self.behind.as_ref().filter(|_| !self.cast).and_then(|behind| behind.of(node))
    }

    /// What blur or glass `node` blurs: its child, and over it the planes
    /// drawn before the one it's in
    fn blurred(&mut self, node: &Node) {
        if let Some(child) = node.child {
            self.draw(child);
        }
        let Some(behind) = self.composited(node) else { return };
        let was = (self.behind.take(), self.lens.take(), self.within.take());
        let own = self.canvas.local_to_device();
        self.canvas.save();
        self.canvas.set_matrix(&skia_safe::M44::from(&behind.m));
        if behind.plan.apart {
            self.canvas.save_layer(&SaveLayerRec::default());
            super::emit::layer(self.canvas, None);
        }
        for (drawn, layer) in behind.layers().iter().enumerate() {
            self.behind = behind.further(drawn);
            self.canvas.save();
            self.layer(layer);
            self.canvas.restore();
        }
        (self.behind, self.lens, self.within) = was;
        if let Some(local) = behind.local {
            self.canvas.set_matrix(&own);
            self.draw(local);
        }
        if behind.plan.apart {
            self.canvas.restore();
        }
        self.canvas.restore();
    }

    /// Draws custom effect node `id` as its effects drew it, run by the
    /// effect host on the node's content, if that's here. As on Figma's
    /// canvas, they run once, at a pixel a unit whatever the zoom, and what
    /// they draw covers the box they ran over
    fn custom_effect(&mut self, id: u32) -> bool {
        let Some(effect) = self.tree.custom_effect(id) else {
            return false;
        };
        self.canvas.save();
        self.canvas.concat(&effect.to);
        let drawn = self.effect_drawn(&effect).is_some_and(|(shader, at)| {
            let mut paint = Paint::default();
            paint.set_shader(shader);
            self.canvas.draw_rect(at, &paint);
            super::emit::fill_rect(self.canvas, &at, Color4f::new(0.5, 0.5, 0.5, 1.0));
            true
        });
        self.canvas.restore();
        if drawn {
            self.counts.native += 1;
        }
        drawn
    }

    /// What `effect` drew, as a shader over the box it covers in the space
    /// drawn in now, or till it's run again, what it drew before. Asks for
    /// it to run where it hasn't, or for a sharper copy
    fn effect_drawn(&mut self, effect: &CustomEffect) -> Option<(skia_safe::Shader, Rect)> {
        let shown = (effect.area.width().max(effect.area.height()) * self.device_scale() * 1.42) as f64;
        // Till its effects have run, what they drew for it before Figma sent
        // it again as another node, if they did
        let own = self.images.get(&effect.key);
        let stand_in_key = if own.is_none() && !self.images.contains_key(&effect.stand_in) { effect.last_drawn.clone() } else { effect.stand_in.clone() };
        let stand_in = if own.is_none() { self.images.get(&stand_in_key) } else { None };
        if stand_in.is_some() {
            self.missing_images.push((effect.key.clone(), shown));
            self.used_images.push((stand_in_key, shown));
        }
        let Some(img) = own.or(stand_in) else {
            self.missing_images.push((effect.key.clone(), shown));
            return None;
        };
        // Kept about as big as it shows, in steps of halves of what the
        // effects drew, as the effects thread sizes it
        let (fw, fh) = img.original;
        let longest = fw.max(fh);
        let fits = longest >> super::run::halvings(longest, longest as f64 * shown * 1.25 / fw.max(1) as f64);
        if stand_in.is_some() {
        } else if img.stale {
            self.missing_images.push((effect.key.clone(), shown));
        } else {
            self.used_images.push((effect.key.clone(), shown));
            if (img.image.width().max(img.image.height()) as u32) < fits {
                self.sharper_images.push((effect.key.clone(), shown));
            }
        }
        let area = img.area?;
        let at = Rect::from_xywh(effect.area.left, effect.area.top, area.width(), area.height());
        let ctm = self.ctm();
        Some((draw::effect_shader(self.kit, &img.image, at, &ctm, self.px, self.aa)?, at))
    }

    /// Shader fill `paint` of `node` as the effect host drew it
    fn custom_fill(&mut self, node: &Node, paint: &rt::Paint) -> Option<skia_safe::Shader> {
        let index = custom_fills(node).position(|fill| std::ptr::eq(&**fill, paint))?;
        let effect = self.tree.custom_fill(node.id, index)?;
        self.effect_drawn(&effect).map(|(shader, _)| shader)
    }

    /// Whether edges are smoothed
    fn smooth(&self) -> bool {
        self.aa && !self.hard
    }

    /// Node `id` is one shape with one paint, drawn in one go
    fn single_draw(&self, id: u32) -> bool {
        single_draw(self.tree, id)
    }

    /// Draws what casts a silhouette, in `shade` if there's one
    pub(super) fn casting(&mut self, shade: Option<Color4f>) {
        self.cast = true;
        self.shade = shade.and_then(|shade| color_filters::blend(shade.to_color(), BlendMode::SrcIn));
    }

    fn cast_with(&mut self, id: u32) {
        let was = std::mem::replace(&mut self.cast, true);
        self.draw(id);
        self.cast = was;
    }

    /// How many of `nodes` after the first, a shape, are shadows inside it, or
    /// fills of its own that blend with an opaque one it has
    fn shaded_inside(&self, nodes: &[u32]) -> usize {
        let Some(Node { op: Op::Fill, geometry: Some(rt::Geometry { path: Some(path), paints, .. }), transform, .. }) = self.tree.node(nodes[0]).map(Arc::as_ref) else { return 0 };
        if !self.aa || self.cast || patterned(paints) || paints.iter().any(|paint| blends(paint.blend_mode)) {
            return 0;
        }
        let at = rt::to_matrix(&transform.unwrap_or(rt::IDENTITY));
        let opaque = paints.iter().any(|paint| paint.kind != Some(PaintType::Image) && !seen_through(self.images, paint));
        let inside = |&&id: &&u32| {
            if let Some(Node { op: Op::Blend, child: Some(fill), .. }) = self.tree.node(id).map(Arc::as_ref) {
                let Some(Node { op: Op::Fill, geometry: Some(rt::Geometry { path: Some(over), paints, .. }), transform, .. }) = self.tree.node(*fill).map(Arc::as_ref) else { return false };
                return opaque && !patterned(paints) && same_place(&rt::to_matrix(&transform.unwrap_or(rt::IDENTITY)), &at) && self.tree.skia_path(over) == self.tree.skia_path(path);
            }
            let Some(Node { op: Op::Mask, mask_op: Some(MaskOpType::InnerShadow), alpha_node: Some(alpha), .. }) = self.tree.node(id).map(Arc::as_ref) else { return false };
            self.tree.clip_of(*alpha, false).is_some_and(|(fill, by)| same_place(&by, &at) && self.tree.outline(fill) == Some(self.tree.skia_path(path)))
        };
        nodes[1..].iter().take_while(inside).count()
    }

    /// `nodes`, a shape and the shadows inside it, cut by its edge once, as
    /// each on its own would let those beneath show through there
    fn cut_as_one(&mut self, nodes: &[u32]) -> Option<()> {
        let bounds = self.tree.info(nodes[0]).bounds?;
        let shape = self.tree.node(nodes[0])?;
        let by = rt::to_matrix(&shape.transform.unwrap_or(rt::IDENTITY));
        let outline = self.tree.skia_path(shape.geometry.as_ref()?.path.as_ref()?);
        self.canvas.save();
        self.canvas.clip_path(&self.volatile(self.past_edge(outline.clone(), &by).with_transform(&by)), ClipOp::Intersect, self.smooth());
        super::emit::clip(self.canvas);
        let past = self.past(&bounds);
        let bounds = bounds.with_outset((past, past));
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
        super::emit::layer(self.canvas, Some(&bounds));
        let reaching = self.reaching(outline.clone(), &by);
        let edges = std::mem::replace(&mut self.edges, vec![reaching]);
        let fresh = std::mem::replace(&mut self.fresh, true);
        self.draw(nodes[0]);
        self.fresh = false;
        for &id in &nodes[1..] {
            let Some(shadow) = self.tree.node(id).cloned() else { continue };
            self.edges.clear();
            if shadow.op == Op::Blend {
                self.edges.push(self.reaching(outline.clone(), &by));
                self.draw(id);
                continue;
            }
            if let (Some(alpha), Some(color)) = (shadow.alpha_node, shadow.color_node) {
                self.shadow_inside(&shadow, alpha, color, bounds, false);
            }
        }
        self.fresh = fresh;
        self.edges = edges;
        self.canvas.restore();
        self.canvas.restore();
        Some(())
    }

    /// How far past `bounds` is past any pixel they're in
    fn past(&self, bounds: &Rect) -> f32 {
        // A pixel further off is more of the plane
        4.0 / self.device_scale().max(1e-6) + bounds.width().max(bounds.height()) * 0.02
    }

    /// What has `outline`, moved by `by`, to reach past it, as all of it's cut
    /// there at once
    fn reaching(&self, outline: Path, by: &Matrix) -> Edge {
        let past = self.past(outline.bounds());
        let instead = Path::rect(outline.bounds().with_outset((past, past)), None);
        Edge { outline, at: Matrix::concat(&self.canvas.local_to_device_as_3x3(), by), instead }
    }

    /// What's to be drawn of `path`, moved by `by`: past where it ends if
    /// something else cuts it there, see `Edge`
    fn past_edge(&self, path: Path, by: &Matrix) -> Path {
        if self.edges.is_empty() {
            return path;
        }
        let at = Matrix::concat(&self.canvas.local_to_device_as_3x3(), by);
        self.edges.iter().rev().find(|edge| same_place(&edge.at, &at) && edge.outline == path).map_or(path, |edge| edge.instead.clone())
    }

    /// The outline of `node`, moved by `by`, where it has an opaque border
    /// all around inside or outside it, and halfway under that. Vello, as
    /// Figma, has each sample of a pixel in a shape or not, so what's under a
    /// border doesn't show past it
    fn bordered(&self, node: &Node, by: &Matrix) -> Option<Edge> {
        if self.lens.is_none() || !self.aa || self.cast {
            return None;
        }
        let (outline, stroke, out) = framed(self.images, node)?;
        let (outline, stroke) = (self.tree.skia_path(outline), self.tree.skia_path(stroke));
        let scale = self.device_scale().max(1e-6).log2().ceil();
        let mut rings = self.tree.rings.lock().unwrap();
        if rings.len() > 256 {
            rings.clear();
        }
        let instead = rings.entry((outline.generation_id(), stroke.generation_id(), if out { Ring::Over } else { Ring::Under }, scale as i32)).or_insert_with(|| if out { over_ring(&outline, &stroke, scale.exp2()) } else { half_of_ring(&outline, &stroke).and_then(|by| under_ring(&outline, &stroke, by, scale.exp2())) }.map(rt::Outline::new)).as_deref().cloned()?;
        Some(Edge { outline, at: Matrix::concat(&self.canvas.local_to_device_as_3x3(), by), instead })
    }

    /// `geometry` of `node` with its paints
    fn painted(&mut self, node: &Node, geometry: &rt::Geometry) {
        let Some(path) = &geometry.path else { return };
        let mut path = self.tree.skia_path(path);
        if !patterned(&geometry.paints) {
            path = self.past_edge(path, &Matrix::default());
        }
        self.canvas.save();
        if let Some((stamp, back)) = self.stamp.filter(|_| laid(&geometry.paints)).and_then(|stamp| Some((stamp, stamp.invert()?))) {
            self.canvas.concat(&back);
            path = path.with_transform(&stamp);
        }
        self.paints(node, &geometry.paints, &path);
        self.canvas.restore();
    }

    /// `paints` of `node` over each other in `path`. On a layer turned in
    /// three dimensions they're cut by its edge once, where they come out the
    /// same on their own: each cut there, what's under them would show
    /// through all of them
    fn paints(&mut self, node: &Node, paints: &[Arc<rt::Paint>], path: &Path) {
        let alone = || paints.iter().all(|paint| !blends(paint.blend_mode)) || !matches!(paints[0].kind, Some(PaintType::Image)) && !seen_through(self.images, &paints[0]);
        if self.lens.is_none() || !self.aa || self.cast || paints.len() < 2 || patterned(paints) || !alone() {
            for paint in paints {
                self.paint(node, paint, path);
            }
            return;
        }
        let past = self.past(path.bounds());
        let bounds = path.bounds().with_outset((past, past));
        self.canvas.save();
        self.canvas.clip_path(&self.volatile(path.clone()), ClipOp::Intersect, true);
        super::emit::clip(self.canvas);
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
        super::emit::layer(self.canvas, Some(&bounds));
        let fresh = std::mem::replace(&mut self.fresh, true);
        for paint in paints {
            self.paint(node, paint, &Path::rect(bounds, None));
        }
        self.fresh = fresh;
        self.canvas.restore();
        self.canvas.restore();
    }

    /// The paints of brush stroke `node` over all its stamps at once
    fn stamped(&mut self, node: &Node, geometry: &rt::Geometry, stamps: &[Matrix]) {
        let Some(path) = &geometry.path else { return };
        let stamp = self.tree.skia_path(path);
        let bounds = stamps.iter().map(|by| by.map_rect(*stamp.bounds()).0).reduce(Rect::join2).unwrap_or_default();
        self.canvas.save();
        self.canvas.concat(&rt::to_matrix(&node.transform.unwrap_or(rt::IDENTITY)));
        let mut solid = Paint::default();
        solid.set_anti_alias(self.smooth());
        for paints in sharing_an_edge(&geometry.paints) {
            let mut over = Paint::default();
            self.set_blend(&mut over, paints[0].blend_mode);
            self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&over));
            for by in stamps {
                self.canvas.draw_path(&self.volatile(stamp.with_transform(by)), &solid);
            }
            let mut within = Paint::default();
            within.set_blend_mode(skia_safe::BlendMode::SrcIn);
            self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&within));
            for paint in paints {
                let plain = rt::Paint { blend_mode: None, ..paint.as_ref().clone() };
                self.paint(node, &plain, &Path::rect(bounds.with_outset((1.0, 1.0)), None));
            }
            self.canvas.restore();
            self.canvas.restore();
        }
        self.canvas.restore();
    }

    fn fill_stroke(&mut self, node: &Node) {
        let border = self.bordered(node, &Matrix::default());
        if self.lens.is_some() && self.aa {
            let done = match node.stroke_mode {
                Some(rt::StrokeMask::Outside) => self.outlined(node),
                Some(rt::StrokeMask::Inside) if border.is_none() => self.lined(node),
                _ => None,
            };
            if done.is_some() {
                return;
            }
        }
        let edges = self.edges.len();
        self.edges.extend(border);
        for geometry in &node.fill_geometries {
            self.painted(node, geometry);
        }
        self.edges.truncate(edges);
        if node.stroke_geometries.iter().all(|g| g.paints.is_empty()) {
            return;
        }
        let outlines: Vec<Path> = node.fill_geometries.iter().filter_map(|g| g.path.as_ref()).map(|path| self.tree.skia_path(path)).collect();
        let outline = match outlines.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            [first, rest @ ..] => Some(rest.iter().fold(first.clone(), |all, path| all.op(path, skia_safe::PathOp::Union).unwrap_or(all))),
        };
        self.canvas.save();
        match (node.stroke_mode, outline) {
            (Some(rt::StrokeMask::Inside), Some(outline)) => {
                self.canvas.clip_path(&self.volatile(outline), ClipOp::Intersect, self.smooth());
                super::emit::clip(self.canvas);
            }
            (Some(rt::StrokeMask::Outside), Some(outline)) => {
                self.canvas.clip_path(&self.volatile(outline), ClipOp::Difference, self.smooth());
                super::emit::clip(self.canvas);
            }
            _ => {}
        }
        for geometry in &node.stroke_geometries {
            self.painted(node, geometry);
        }
        self.canvas.restore();
    }

    /// `node` with a border outside it, on a layer turned in three
    /// dimensions: drawn first, with what's over it in its place where the
    /// shape is, as next to each other what's under both shows between them
    fn outlined(&mut self, node: &Node) -> Option<()> {
        let (fills, strokes) = (&node.fill_geometries, &node.stroke_geometries);
        let paints = || fills.iter().chain(strokes).flat_map(|geometry| &geometry.paints);
        if fills.is_empty() || strokes.iter().all(|geometry| geometry.paints.is_empty()) || patterned(&paints().cloned().collect::<Vec<_>>()) {
            return None;
        }
        let hides = |geometry: &rt::Geometry| geometry.paints.iter().any(|paint| paint.kind != Some(PaintType::Image) && !seen_through(self.images, paint));
        if fills.iter().all(hides) {
            for geometry in strokes.iter().chain(fills) {
                self.painted(node, geometry);
            }
            return Some(());
        }
        if fills.iter().any(|geometry| geometry.paints.is_empty()) || paints().any(|paint| blends(paint.blend_mode)) {
            return None;
        }
        let bounds = strokes.iter().chain(fills).filter_map(|geometry| Some(*self.tree.skia_path(geometry.path.as_ref()?).bounds())).reduce(Rect::join2)?;
        let past = self.past(&bounds);
        let bounds = bounds.with_outset((past, past));
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
        super::emit::layer(self.canvas, Some(&bounds));
        let fresh = std::mem::replace(&mut self.fresh, true);
        for geometry in strokes {
            self.painted(node, geometry);
        }
        for geometry in fills {
            let Some(path) = &geometry.path else { continue };
            let mut out = Paint::default();
            out.set_blend_mode(BlendMode::DstOut);
            out.set_anti_alias(true);
            self.canvas.draw_path(&self.volatile(self.tree.skia_path(path)), &out);
            let mut with = Paint::default();
            with.set_blend_mode(BlendMode::Plus);
            self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&with));
            super::emit::layer(self.canvas, Some(&bounds));
            self.painted(node, geometry);
            self.canvas.restore();
        }
        self.fresh = fresh;
        self.canvas.restore();
        Some(())
    }

    /// `node` with a border inside it, on a layer turned in three dimensions,
    /// both cut by its edge at once, as `cut_as_one`
    fn lined(&mut self, node: &Node) -> Option<()> {
        let [fill] = &node.fill_geometries[..] else { return None };
        let paints = || node.stroke_geometries.iter().chain([fill]).flat_map(|geometry| &geometry.paints);
        let hides = fill.paints.iter().any(|paint| paint.kind != Some(PaintType::Image) && !seen_through(self.images, paint));
        if self.cast || fill.paints.is_empty() || paints().any(|paint| paint.kind == Some(PaintType::Pattern) || !hides && blends(paint.blend_mode)) {
            return None;
        }
        let outline = self.tree.skia_path(fill.path.as_ref()?);
        let past = self.past(outline.bounds());
        let bounds = outline.bounds().with_outset((past, past));
        self.canvas.save();
        self.canvas.clip_path(&self.volatile(outline.clone()), ClipOp::Intersect, true);
        super::emit::clip(self.canvas);
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
        super::emit::layer(self.canvas, Some(&bounds));
        let reaching = self.reaching(outline, &Matrix::default());
        let edges = std::mem::replace(&mut self.edges, vec![reaching]);
        let fresh = std::mem::replace(&mut self.fresh, true);
        self.painted(node, fill);
        self.fresh = false;
        self.edges.clear();
        for geometry in &node.stroke_geometries {
            self.painted(node, geometry);
        }
        self.fresh = fresh;
        self.edges = edges;
        self.canvas.restore();
        self.canvas.restore();
        Some(())
    }

    fn draw_layered(&mut self, id: u32) {
        let layered = std::mem::replace(&mut self.layered, true);
        self.draw(id);
        self.layered = layered;
    }

    fn mask(&mut self, node: &Node, bounds: Rect) {
        let within = self.within;
        // Not under a perspective, where a box isn't one on screen
        let shown = node.alpha_node.filter(|_| self.lens.is_none()).and_then(|alpha| self.tree.info(alpha).bounds);
        if let (Some(shown), false) = (shown, matches!(node.mask_op, Some(MaskOpType::KnockoutShadow) | Some(MaskOpType::InnerShadow))) {
            let shown = self.canvas.local_to_device_as_3x3().map_rect(shown).0.with_outset((2.0, 2.0));
            self.within = Some(match within {
                Some(mut within) => {
                    if !within.intersect(shown) {
                        within = Rect::default();
                    }
                    within
                }
                None => shown,
            });
        }
        self.on_page = node.mask_op == Some(MaskOpType::BackgroundBlur);
        let layered = self.layered;
        self.layered |= !matches!(node.mask_op, Some(MaskOpType::BackgroundBlur | MaskOpType::Glass));
        self.masked(node, bounds);
        self.layered = layered;
        self.on_page = false;
        self.within = within;
    }

    /// The color of `node`, a shadow inside `alpha`, where `color`, that moved
    /// and blurred, isn't, `kept` inside `alpha`
    fn shadow_inside(&mut self, node: &Node, alpha: u32, color: u32, bounds: Rect, kept: bool) {
        let ext = node.ext();
        // Figma's own mistake, which its exports have too: in a pattern
        // that's scaled, a box's shadow is as round and as blurred as if it
        // weren't, though as far away and as spread as it should be
        if self.factor != 1.0 && self.tree.boxed_shadow(alpha, color, &self.canvas.local_to_device_as_3x3()) {
            self.swollen = 1.0 / self.factor;
        }
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
        super::emit::layer(self.canvas, Some(&bounds));
        if !self.cast {
            let fill = ext.inner_shadow_fill.unwrap_or_default();
            let mut paint = Paint::new(draw::solid_color(rgba(fill), 1.0), None);
            paint.set_anti_alias(false);
            self.canvas.draw_rect(bounds, &paint);
            super::emit::fill_rect(self.canvas, &bounds, Color4f::new(0.5, 0.5, 0.5, 1.0));
        } else {
            self.canvas.draw_rect(bounds, &Paint::new(Color4f::new(0.0, 0.0, 0.0, 1.0), None));
            super::emit::fill_rect(self.canvas, &bounds, Color4f::new(0.5, 0.5, 0.5, 1.0));
        }
        let mut out = Paint::default();
        out.set_blend_mode(BlendMode::DstOut);
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&out));
        super::emit::layer(self.canvas, Some(&bounds));
        self.draw(color);
        self.canvas.restore();
        if kept {
            let mut keep = Paint::default();
            keep.set_blend_mode(BlendMode::DstIn);
            self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&keep));
            super::emit::layer(self.canvas, Some(&bounds));
            if ext.inner_shadow_alpha_requires_hard_mask {
                self.whole = self.tree.boxed_shadow(alpha, color, &self.canvas.local_to_device_as_3x3());
                self.cast_with(alpha);
                self.whole = false;
            } else {
                self.draw(alpha);
            }
            self.canvas.restore();
        }
        self.canvas.restore();
        self.swollen = 1.0;
    }

    fn masked(&mut self, node: &Node, mut bounds: Rect) {
        let (Some(alpha), Some(color)) = (node.alpha_node, node.color_node) else {
            return;
        };
        let op = node.mask_op.unwrap_or(MaskOpType::Normal);
        match op {
            MaskOpType::KnockoutShadow => {
                // One that blends does with what's under it once the shape's
                // taken out
                let mut paint = Paint::default();
                let color = match self.tree.node(color).filter(|_| !self.cast).map(Arc::as_ref) {
                    Some(Node { op: Op::Blend, blend_mode, opacity, child: Some(child), .. }) if blends(*blend_mode) => {
                        paint.set_alpha_f(opacity.unwrap_or(1.0).clamp(0.0, 1.0));
                        self.set_blend(&mut paint, *blend_mode);
                        *child
                    }
                    _ => color,
                };
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&paint));
                super::emit::layer(self.canvas, Some(&bounds));
                self.draw(color);
                let mut out = Paint::default();
                out.set_blend_mode(BlendMode::DstOut);
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&out));
                super::emit::layer(self.canvas, Some(&bounds));
                self.cast_with(alpha);
                self.canvas.restore();
                self.canvas.restore();
            }
            MaskOpType::InnerShadow => self.shadow_inside(node, alpha, color, bounds, true),
            _ => {
                if matches!(op, MaskOpType::Unknown(_)) {
                    self.counts.approximate += 1;
                }
                // A mask that's an opaque shape is a clip, where that comes
                // out the same: clipped with smoothed edges, each shape
                // under it is cut on its own, so at the edge those beneath
                // show through those over them, and blends add to what's
                // already mixed with what's outside. Masked as Figma does,
                // what's under the mask is cut once, as one
                // A background blur or glass is put in place of what's under
                // it, see `Drawer::replaced` in vello.rs
                let replaces = matches!(op, MaskOpType::BackgroundBlur | MaskOpType::Glass) && !self.cast;
                if replaces && self.tree.node(color).zip(self.behind.as_ref()).is_some_and(|(node, behind)| behind.clear(node)) {
                    return;
                }
                // With nothing under it, it's the page
                let page = self.page.filter(|_| replaces);
                let blurred = self.tree.node(color).filter(|node| replaces && self.composited(node).is_some()).cloned();
                let idle = replaces && blurred.is_none() && self.tree.idle(alpha, color, self.faint, &self.canvas.local_to_device_as_3x3());
                if idle && !self.fresh && !self.tree.info(color).bounds.is_some_and(|under| bounds.intersect(under)) {
                    return;
                }
                self.glass_of = Some(alpha).filter(|_| op == MaskOpType::Glass);
                // One with nothing under it but other planes has no bounds
                let draw = |this: &mut Self| match &blurred {
                    Some(node) => this.op(node, bounds),
                    None => this.draw(color),
                };
                let alone = op == MaskOpType::Normal && !self.cast && !self.tree.clips_as_box(alpha);
                // In a pattern's tile no edge is, and Figma cuts at whole texels
                let one = !self.aa || self.hard || replaces || (self.single_draw(color) && !self.tree.info(color).blends);
                let edges = self.edges.len();
                let cut = (self.lens.is_some() && self.aa && !self.cast && op == MaskOpType::Normal).then(|| self.tree.clip_of(alpha, false)).flatten();
                let cut = cut.and_then(|(fill, by)| Some(self.reaching(self.tree.outline(fill)?, &by)));
                if one && matches!(op, MaskOpType::Normal | MaskOpType::Pattern | MaskOpType::BackgroundBlur | MaskOpType::Glass) {
                    if let Some((fill, at)) = self.tree.clip_of(alpha, op == MaskOpType::Pattern) {
                        if let Some(outline) = self.tree.outline(fill) {
                            // What's well inside it, as a frame's content
                            // mostly is, it doesn't cut
                            let pixel = (1.0 / self.device_scale().max(1e-6)).min(2.0);
                            if !replaces && self.tree.info(color).bounds.is_some_and(|inside| outline.with_transform(&at).conservatively_contains_rect(inside.with_outset((pixel, pixel)))) {
                                let fresh = self.fresh;
                                self.fresh |= alone;
                                self.draw(color);
                                self.fresh = fresh;
                                return;
                            }
                            count(1, 1);
                            self.canvas.save();
                            self.canvas.clip_path(&self.cutting(self.past_edge(outline, &at).with_transform(&at)), ClipOp::Intersect, self.smooth());
                            super::emit::clip(self.canvas);
                            self.edges.extend(cut);
                            if replaces {
                                let mut place = Paint::default();
                                place.set_blend_mode(BlendMode::Src);
                                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&place));
                                super::emit::layer(self.canvas, Some(&bounds));
                                if let Some(page) = page {
                                    self.canvas.draw_rect(bounds, &Paint::new(page, None));
                                }
                                draw(self);
                                self.canvas.restore();
                            } else {
                                let fresh = self.fresh;
                                self.fresh |= alone;
                                self.draw(color);
                                self.fresh = fresh;
                            }
                            self.edges.truncate(edges);
                            self.canvas.restore();
                            return;
                        }
                    }
                }
                // What's masked blends with what's under the mask, as
                // masks don't isolate it in Figma: it's drawn over a copy of
                // that, then the copy is kept only where the mask is
                count(0, 1);
                let solid = self.tree.solid_mask(op, color, self.layered);
                let mut plus = Paint::default();
                plus.set_blend_mode(BlendMode::Plus);
                let mut rec = SaveLayerRec::default().bounds(&bounds);
                let mut copied = false;
                if replaces {
                    // Cut out of what's under it, then added
                    let mut out = Paint::default();
                    out.set_blend_mode(BlendMode::DstOut);
                    self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&out));
                    super::emit::layer(self.canvas, Some(&bounds));
                    if solid {
                        self.cast_with(alpha);
                    } else {
                        self.draw(alpha);
                    }
                    self.canvas.restore();
                    rec = rec.paint(&plus);
                } else if !self.cast && self.tree.info(color).blends {
                    rec = rec.flags(SaveLayerFlags::INIT_WITH_PREVIOUS);
                    copied = true;
                }
                self.canvas.save_layer(&rec);
                super::emit::layer(self.canvas, None);
                if let Some(page) = page {
                    self.canvas.draw_rect(bounds, &Paint::new(page, None));
                }
                let fresh = self.fresh;
                self.fresh |= alone || !copied;
                self.edges.extend(cut);
                draw(self);
                self.edges.truncate(edges);
                self.fresh = fresh;
                let mut keep = Paint::default();
                keep.set_blend_mode(BlendMode::DstIn);
                if op == MaskOpType::Luminance {
                    keep.set_color_filter(self.kit.luminance.clone().unwrap_or_else(skia_safe::luma_color_filter::new));
                }
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&keep));
                super::emit::layer(self.canvas, Some(&bounds));
                // A pattern's as see-through as its shape already
                let lit = std::mem::replace(&mut self.lit, op == MaskOpType::Luminance && self.cast);
                if solid {
                    self.cast_with(alpha);
                } else {
                    self.draw(alpha);
                }
                self.lit = lit;
                self.canvas.restore();
                self.canvas.restore();
            }
        }
    }

    fn set_blend(&self, paint: &mut Paint, mode: Option<rt::BlendMode>) {
        let Some(name) = mode.and_then(blend_name) else {
            return;
        };
        if let Some(blender) = self.kit.blenders.get(name) {
            paint.set_blender(blender.clone());
        } else if let Some(mode) = draw::blend(name) {
            paint.set_blend_mode(mode);
        }
    }

    /// One paint over `path`, in the node's own coordinates
    pub(super) fn paint(&mut self, node: &Node, paint: &rt::Paint, path: &Path) {
        let size = node.paint_size.unwrap_or([1.0, 1.0]);
        let (w, h) = (size[0].max(1e-3), size[1].max(1e-3));
        let opacity = paint.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
        let mut out = Paint::default();
        out.set_anti_alias(self.smooth());
        if self.whole {
            out.set_color4f(Color4f::new(0.0, 0.0, 0.0, 1.0), None);
            out.set_color_filter(draw::silhouette());
            super::emit::path(self.canvas, path, out.color4f());
            self.canvas.draw_path(&self.volatile(path.clone()), &out);
            return;
        }
        let kind = paint.kind.unwrap_or(PaintType::Solid);
        if self.cast {
            let lit = self.lit && kind != PaintType::Solid;
            if kind != PaintType::Image {
                let shown = self.kit.luminance.as_ref().filter(|_| lit).and_then(|luminance| draw::silhouette().composed(luminance.clone()));
                out.set_color_filter(shown.unwrap_or_else(draw::silhouette));
            }
            let light = lit.then(|| color_filters::blend(skia_safe::Color::WHITE, BlendMode::SrcIn)).flatten();
            if let Some(shade) = light.as_ref().or(self.shade.as_ref()) {
                let filter = match out.color_filter() {
                    Some(inner) => shade.composed(inner),
                    None => Some(shade.clone()),
                };
                out.set_color_filter(filter);
            }
        } else {
            self.set_blend(&mut out, paint.blend_mode);
        }
        match kind {
            PaintType::Solid => {
                let color = paint.color.unwrap_or_default();
                out.set_color4f(draw::solid_color(rgba(color), opacity), None);
            }
            PaintType::GradientLinear | PaintType::GradientRadial | PaintType::GradientAngular | PaintType::GradientDiamond => {
                let Some(shader) = gradient(self.kit, paint, kind, w, h) else { return };
                out.set_shader(shader);
            }
            PaintType::Image | PaintType::Video => {
                if kind == PaintType::Video {
                    self.counts.approximate += 1;
                }
                let Some(shader) = self.image(paint, w, h) else { return };
                out.set_shader(shader);
                out.set_alpha_f(if self.cast { 1.0 } else { opacity });
            }
            PaintType::Pattern => {
                let cast = (self.cast && !self.lit).then_some(opacity);
                let Some((shader, cut)) = self.pattern(paint, painted_box(path), cast) else { return };
                out.set_shader(shader);
                out.set_alpha_f(opacity);
                if cut {
                    out.set_alpha_f(1.0);
                    out.set_color_filter(self.shade.clone());
                }
            }
            PaintType::CustomEffect => {
                let Some(shader) = self.custom_fill(node, paint) else { return };
                out.set_shader(shader);
                out.set_alpha_f(opacity);
            }
            _ => {
                self.counts.approximate += 1;
                return;
            }
        }
        if skip(32) {
            return;
        }
        if skip(16) {
            out.set_anti_alias(false);
        }
        let path = if skip(64) {
            coarse(path, 0.2 / self.device_scale().max(1e-6))
        } else {
            path.clone()
        };
        count(5, 1);
        count(6, path.count_points() as u64);
        super::emit::path(self.canvas, &path, out.color4f());
        self.canvas.draw_path(&self.volatile(path), &out);
    }

    fn image(&mut self, paint: &rt::Paint, w: f32, h: f32) -> Option<skia_safe::Shader> {
        let key = image_key(paint)?;
        let ctm = self.ctm();
        let node_scale = ctm.scale_x().hypot(ctm.skew_y());
        // How big it's asked for: `run::fitted` has it 1.25 times that at
        // least, and one asked for within 5% before isn't asked for again
        let fitted = self.fitted.filter(|_| self.lens.is_none());
        let asks = if fitted.is_some() { EFFECT_TEXELS / 1.25 * 1.06 } else { 1.42 };
        // One in a sheet comes in a texture of its own, as if it's yet to
        let Some(mut img) = self.images.get(&key).filter(|img| img.cell.is_none() || {
            super::sheets::wants_alone(&key);
            false
        }) else {
            let asks = (image_width(paint, w, h) * node_scale * self.px * asks) as f64;
            match self.missing_images.iter_mut().find(|(missing, _)| *missing == key) {
                Some((_, wide)) => *wide = wide.max(asks),
                None => self.missing_images.push((key, asks)),
            }
            return None;
        };
        let (to_node, tile) = image_layout(paint, w, h, img.original)?;
        let iw = img.original.0 as f32;
        let shown = draw::image_scale(&to_node) * node_scale * iw * self.px;
        let kept = img.image.width() as f32;
        self.used_images.push((key.clone(), (shown * asks) as f64));
        if let Some(fitted) = fitted {
            let longest = img.image.width().max(img.image.height()) as u32;
            // Over it, as what's just under twice that is as close
            let fits = super::run::fitted(img.original, (shown * EFFECT_TEXELS / 1.25) as f64 * 1.0001);
            if longest < fits {
                self.sharper_images.push((key, (shown * asks) as f64));
            } else if longest >= fits * 2 {
                let size = (key, fits);
                match fitted.get(&size) {
                    Some(small) => img = small,
                    None => self.bigger_images.push(size),
                }
            }
        } else if kept < shown * 1.42 && iw > kept && kept < 4096.0 {
            self.sharper_images.push((key, (shown * 1.42) as f64));
        }
        // Under a perspective a pixel covers more texels the further off
        // it is, which mipmaps follow and a footprint worked out once can't
        let shown = if self.lens.is_some() { 0.0 } else { shown };
        // Figma takes one texel of it for each of a pattern's
        let shown = (!self.hard).then_some(shown);
        let placed = self.phase.filter(|_| self.patterns == 0 && self.lens.is_none());
        self.phased |= placed.is_some();
        draw::image_shader(self.kit, img, to_node, tile, &ctm, self.px, shown, self.aa, placed, self.cast.then_some(paint.opacity.unwrap_or(1.0)))
    }

    /// A pattern fill of what's in `area`: its source drawn into a tile, which
    /// repeats. Seen through the opacity in `cast`, its silhouette where it
    /// can be, and whether it is
    pub(super) fn pattern(&mut self, paint: &rt::Paint, area: Rect, cast: Option<f32>) -> Option<(skia_safe::Shader, bool)> {
        let laid = Pattern::laid(paint, self.tree)?;
        let ctm = self.ctm();
        let px = self.px * ctm.scale_x().hypot(ctm.skew_y()) * laid.factor;
        // Seen in perspective Figma's tiles are finer: at twice the texels
        // what's drawn is as near to Figma's as at any more
        let (ctm, px) = if self.lens.is_some() { (self.canvas.local_to_device_as_3x3(), px * 2.0) } else { (ctm, px) };
        let (picture, image) = self.pattern_tile(&laid, px)?;
        let whole = image.is_none();
        let local = laid.local(paint, area);
        if let Some((image, gap)) = image {
            let (mut texel, tile) = (local, laid.tile);
            texel.pre_scale((tile.width() / image.width() as f32, tile.height() / image.height() as f32), None);
            if let Some(shader) = draw::pattern_shader(self.kit, &image, gap, laid.moved(), !laid.past, &texel, &ctm, self.px, self.aa, cast) {
                return Some((shader, cast.is_some()));
            }
        }
        Some((picture.to_shader((TileMode::Repeat, TileMode::Repeat), FilterMode::Linear, &local, &if whole { laid.whole } else { laid.tile }), false))
    }

    /// Pattern `laid`'s tile, for where it's drawn at `px` pixels a unit of
    /// its source: as a picture, and as an image, see `draw::tile_image`,
    /// unless that's too big
    pub(super) fn pattern_tile(&mut self, laid: &Pattern, px: f32) -> Option<(Picture, Option<(skia_safe::Image, [f32; 2])>)> {
        if self.patterns >= 3 {
            return None;
        }
        let &Pattern { source, frame, .. } = laid;
        let images = self.tree.info(source).images;
        // A tile's drawn into an image as Figma does: at 2 texels a pixel,
        // each of what's at its middle, with no edge smoothed, which each
        // pixel averages the texels under. As a picture Skia draws it at a
        // pixel a pixel, smoothed out where its size isn't whole
        let hard = laid.texels(px);
        let fine = hard.and_then(|scale| if laid.past { laid.fine(px).map(|(fine, _)| fine) } else { Some(scale) });
        let scale = hard.unwrap_or_else(|| px.log2().round().clamp(-12.0, 8.0).exp2());
        // Skia has a tiny one as a pixel or few. What's in it's smoothed over
        // those, and drawn though it's too small to see alone, or all of the
        // pattern would be what's in the middle of each
        let least = 16.0 / laid.cell.0.min(laid.cell.1);
        let tiny = hard.is_none() && scale < least;
        let scale = if tiny { least } else { scale };
        let tile = if hard.is_some() { laid.tile } else { laid.whole };
        let mut hasher = rt::Mixer::new();
        (format!("{:?}", laid.kind), laid.spacing[0].to_bits(), laid.spacing[1].to_bits(), frame.left.to_bits(), frame.top.to_bits(), fine.map(f32::to_bits), tiny, (self.factor * laid.factor).to_bits()).hash(&mut hasher);
        let key = (source, hasher.finish(), scale.to_bits());
        let cached = self.tree.patterns.lock().unwrap().get_mut(&key).map(|tile| {
            tile.used = std::time::Instant::now();
            tile.clone()
        });
        match cached {
            Some(PatternTile { picture, missing, image, .. }) => {
                for hash in missing {
                    if !self.missing_images.iter().any(|(m, _)| *m == hash) {
                        self.missing_images.push((hash, 0.0));
                    }
                }
                Some((picture, image))
            }
            None => {
                // Figma has one that reaches past its cell in an image of its
                // own, which it draws everywhere it is
                let own = laid.past && hard.is_some();
                let drawn = if own { laid.all() } else { tile };
                let mut recorder = PictureRecorder::new();
                let canvas = recorder.begin_recording(Rect::from_size(drawn.size()), false);
                let mut inner = Drawer::new(self.tree, self.images, self.kit, canvas, scale);
                inner.patterns = self.patterns + 1;
                inner.factor = self.factor * laid.factor;
                inner.aa = self.aa || tiny || hard.is_some();
                inner.hard = hard.is_some();
                let start = laid.start;
                for (x, y) in if own { vec![(-drawn.left, -drawn.top)] } else { laid.copies(tile.with_offset(start)) } {
                    canvas.save();
                    canvas.translate((x - frame.left - start.0, y - frame.top - start.1));
                    inner.draw(source);
                    canvas.restore();
                }
                let missing: Vec<String> = inner.missing_images.iter().map(|(hash, _)| hash.clone()).collect();
                self.missing_images.append(&mut inner.missing_images);
                self.sharper_images.append(&mut inner.sharper_images);
                self.used_images.append(&mut inner.used_images);
                self.counts += inner.counts;
                let slow = inner.slow;
                drop(inner);
                let mut picture = recorder.finish_recording_as_picture(Some(&Rect::from_size(drawn.size())))?;
                if own {
                    picture = laid.spread(&picture, scale, images, slow)?;
                }
                let image = fine.and_then(|scale| draw::tile_image(&picture, tile, scale, images, slow));
                let mut patterns = self.tree.patterns.lock().unwrap();
                // Images of it at other scales go, but the last few used, as a
                // zoom's soon back to them, or other nodes have it at those
                let mut others: Vec<_> = patterns.iter().filter(|(other, _)| (other.0, other.1) == (key.0, key.1)).filter_map(|(other, tile)| Some((tile.used, tile.image.as_ref().map(|(image, _)| image.width() * image.height())?, *other))).collect();
                others.sort_unstable_by_key(|&(used, ..)| std::cmp::Reverse(used));
                let mut kept = 0;
                for (nth, (_, texels, other)) in others.into_iter().enumerate() {
                    kept += texels;
                    if nth >= 16 || kept > 1 << 20 {
                        patterns.remove(&other);
                    }
                }
                patterns.insert(key, PatternTile { picture: picture.clone(), missing, image: image.clone(), used: std::time::Instant::now() });
                Some((picture, image))
            }
        }
    }

    /// What's in `node` blurred by `sigma`, within the box of its layer where
    /// it's clamped to that, as background blurs are. Figma gives it in the
    /// layer's own space, which may be turned
    fn blur(&mut self, node: &Node, sigma: f32, bounds: Rect) {
        let device = self.device_scale();
        let on_page = std::mem::take(&mut self.on_page);
        let page = if on_page { self.page } else { None };
        let space = Self::effect_space(node);
        let clamp = node.clamped().and_then(|clamp| Some((clamp, space.invert()?)));
        // What's in a layer's blur is alone
        let fresh = std::mem::replace(&mut self.fresh, !on_page);
        if sigma <= 0.0 {
            self.canvas.save();
            if let Some((area, back)) = &clamp {
                self.canvas.concat(&space);
                // Past the pixels its edge is in, which the shape it shows in
                // cuts: cut here too, what's under them would show through
                let pixel = 1.0 / device.max(1e-6);
                self.canvas.clip_rect(area.with_outset((pixel, pixel)), ClipOp::Intersect, self.smooth());
                self.canvas.concat(back);
            }
            super::emit::clip(self.canvas);
            if let Some(page) = page {
                self.canvas.draw_rect(bounds, &Paint::new(page, None));
                // So nothing in it blends with the page
                self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
            }
            self.blurred(node);
            if page.is_some() {
                self.canvas.restore();
            }
            self.canvas.restore();
            self.fresh = fresh;
            return;
        }
        // Under it once it's blurred, so nothing in it blends with the page
        if let Some(page) = page {
            self.canvas.draw_rect(bounds, &Paint::new(page, None));
        }
        self.canvas.save();
        let mut within = bounds;
        let back = clamp.map(|(_, back)| back).or_else(|| leaning(node)?.invert());
        if let Some(back) = &back {
            self.canvas.concat(&space);
            within = back.map_rect(bounds).0;
        }
        // Without anti-aliasing 16 samples a pixel are taken, more than it has
        if self.aa && draw::tent_layer(self.canvas, self.kit, sigma * 6f32.sqrt(), device, &within, clamp.map(|(area, _)| area)).is_some() {
            if let Some(back) = &back {
                self.canvas.concat(back);
            }
            self.blurred(node);
            for _ in 0..3 {
                self.canvas.restore();
            }
            self.fresh = fresh;
            return;
        }
        let filter = match clamp {
            // Figma blurs only what's inside, each pixel the weighted mean of
            // the part of the kernel inside it: the blur of what's inside
            // over the blur of the area itself
            Some((area, _)) => {
                let inside = draw::wide_blur(sigma, device, image_filters::crop(area, TileMode::Decal, None), None);
                let weight = draw::wide_blur_box(area, sigma, device);
                self.kit.divide.clone().and_then(|divide| image_filters::blend(divide, weight, inside, None))
            }
            None => draw::wide_blur(sigma, device, None, None),
        };
        let mut paint = Paint::default();
        paint.set_image_filter(filter);
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&within).paint(&paint));
        super::emit::layer(self.canvas, Some(&within));
        if let Some(back) = &back {
            self.canvas.concat(back);
        }
        self.blurred(node);
        self.canvas.restore();
        self.canvas.restore();
        self.fresh = fresh;
    }

    /// What's under glass `node`, blurred, bent and lit along its edge
    fn glass(&mut self, node: &Node, bounds: Rect) {
        if self.bent(node, bounds).is_none() && self.bent_as_filter(node, bounds).is_none() {
            self.counts.approximate += 1;
            let sigma = draw::tent_sigma(finite(node.ext().blur_radius) as f64);
            match sigma > 0.0 {
                true => self.blur(node, sigma, bounds.with_outset((3.0 * sigma, 3.0 * sigma))),
                false => self.blurred(node),
            }
        }
    }

    /// What `draw` draws over `area` of the plane, blurred by `sigma`, as
    /// Figma blurs or by a Gaussian, on `base`, in an image as `like` is, and
    /// what places that in the plane's space
    fn apart(&mut self, like: (Rect, f32), (sigma, gaussian): (f32, bool), base: Color4f, draw: impl FnOnce(&mut Drawer)) -> Option<(skia_safe::Image, Matrix)> {
        let (area, scale) = like;
        let size = ((area.width() * scale).ceil() as i32 + 1, (area.height() * scale).ceil() as i32 + 1);
        // What's recorded, as a pattern's tile is, has none of its own
        let plain = skia_safe::ImageInfo::new(size, skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
        let mut surface = if self.patterns > 0 { skia_safe::surfaces::raster(&plain, None, None) } else { self.canvas.new_surface(&self.canvas.image_info().with_dimensions(size), None) }?;
        let mut to_image = Matrix::scale((scale, scale));
        to_image.pre_translate((-area.left, -area.top));
        let canvas = surface.canvas();
        canvas.clear(base);
        canvas.concat(&to_image);
        let as_figma = if sigma > 0.0 && !gaussian && self.aa { draw::tent_layer(canvas, self.kit, sigma * 6f32.sqrt(), scale, &area, None) } else { None };
        if as_figma.is_none() {
            let mut paint = Paint::default();
            if sigma > 0.0 {
                paint.set_image_filter(draw::wide_blur(sigma, scale, None, None));
            }
            canvas.save_layer(&SaveLayerRec::default().bounds(&area).paint(&paint));
        }
        let from_screen = self.canvas.local_to_device_as_3x3().invert()?;
        let mut inner = Drawer::new(self.tree, self.images, self.kit, canvas, self.px);
        (inner.aa, inner.hard, inner.draft, inner.page) = (self.aa, self.hard, self.draft, self.page);
        (inner.depth, inner.patterns, inner.factor, inner.facing, inner.fitted) = (self.depth, self.patterns, self.factor, self.facing, self.fitted);
        inner.behind = self.behind.clone().map(|behind| spatial::Behind { m: Matrix::concat(&Matrix::concat(&to_image, &from_screen), &behind.m), ..behind });
        draw(&mut inner);
        self.missing_images.append(&mut inner.missing_images);
        self.sharper_images.append(&mut inner.sharper_images);
        self.used_images.append(&mut inner.used_images);
        self.bigger_images.append(&mut inner.bigger_images);
        self.counts += inner.counts;
        self.slow |= inner.slow;
        drop(inner);
        canvas.restore_to_count(1);
        Some((surface.image_snapshot(), to_image.invert()?))
    }

    /// Glass `node`: what's under it's drawn into an image as sharp as it
    /// shows, blurred, and each of the screen's pixels takes from that what's
    /// seen there. Drawn in a layer of the plane it's in, which Skia then
    /// stretches over the screen, its edge would be jagged
    fn bent(&mut self, node: &Node, bounds: Rect) -> Option<()> {
        self.slow |= self.patterns > 0;
        let look = GlassLook::of(node);
        let masked = self.glass_of.take();
        let shape = match glass_shaped(node) {
            true => Some(node.ext().fill_index.or(masked)?),
            false => None,
        };
        let effect = self.kit.glass(shape.is_none().then(|| look.even() && look.smoothings[0] <= 0.0), false)?;
        let sigma = draw::tent_sigma(finite(node.ext().blur_radius) as f64);
        let space = Self::effect_space(node);
        let back = space.invert()?;
        let m = self.canvas.local_to_device_as_3x3();
        let from_screen = m.invert()?;
        let stretch = space.scale_x().hypot(space.skew_y()).max(space.skew_x().hypot(space.scale_y()));
        let aside = shape.map_or(0.0, |_| look.slope_step());
        let reach = (look.distance * look.intensity.abs().max(1.0) * (1.0 + look.dispersion) + aside) * stretch + 3.0 * sigma;
        let Some(clip) = self.canvas.device_clip_bounds() else { return Some(()) };
        let mut area = from_screen.map_rect(Rect::from(clip).with_outset((2.0, 2.0))).0;
        if !area.is_finite() {
            area = bounds;
        } else if !area.intersect(bounds) {
            return Some(());
        }
        let area = area.with_outset((reach, reach));
        let scale = self.device_scale().min(MOST_UNDER_GLASS / area.width().max(area.height()));
        // Under what a composition's drawn so far Figma has the page already,
        // so its colors are split there too
        let clear = Color4f::new(0.0, 0.0, 0.0, 0.0);
        let base = self.page.filter(|_| self.composited(node).is_some()).unwrap_or(clear);
        let seen = |(image, local): (skia_safe::Image, Matrix)| image.to_shader((TileMode::Decal, TileMode::Decal), SamplingOptions::new(FilterMode::Linear, MipmapMode::None), &local);
        let mut from = vec![seen(self.apart((area, scale), (sigma, false), base, |inner| inner.blurred(node))?)?.into()];
        if let Some(shape) = shape {
            // How high it is, and its bevel
            for reach in [look.distance * 0.5, look.bevel] {
                let sigma = draw::tent_sigma((reach * stretch) as f64);
                from.push(seen(self.apart((area, scale), (sigma, true), clear, |inner| inner.cast_with(shape))?)?.into());
            }
        }

        let uniforms = self.glass_uniforms(node, &look, &space, &back, &m, &from_screen);
        let mut data = vec![0u8; effect.uniform_size()];
        for (name, values) in &uniforms {
            // One the shader has no use for isn't there
            let Some(uniform) = effect.uniforms().iter().find(|uniform| uniform.name() == *name) else { continue };
            for (i, value) in values.iter().enumerate() {
                data.get_mut(uniform.offset() + 4 * i..uniform.offset() + 4 * i + 4)?.copy_from_slice(&value.to_le_bytes());
            }
        }
        let shader = effect.make_shader(Data::new_copy(&data), &from, None)?;
        let mut paint = Paint::default();
        paint.set_anti_alias(false);
        paint.set_shader(shader);
        let pixel = 1.0 / self.device_scale().max(1e-6);
        self.canvas.draw_rect(bounds.with_outset((pixel, pixel)), &paint);
        super::emit::fill_rect(self.canvas, &bounds, Color4f::new(0.5, 0.5, 0.5, 1.0));
        Some(())
    }

    /// `bent` where what's drawn is recorded, which has no images of what's
    /// under it: as a filter of that, for the pixels it's to be drawn at. One
    /// of another shape is only blurred, as a filter takes just the one thing,
    /// and only in perspective, where Skia leaves holes in `blur`'s
    fn bent_as_filter(&mut self, node: &Node, bounds: Rect) -> Option<()> {
        let shaped = glass_shaped(node);
        self.phase.filter(|_| self.patterns == 0 && (!shaped || self.lens.is_some()))?;
        if shaped {
            self.counts.approximate += 1;
        }
        let look = GlassLook::of(node);
        let effect = self.kit.glass(Some(look.even() && look.smoothings[0] <= 0.0), true)?.clone();
        let space = Self::effect_space(node);
        // From the plane it's in to the samples it's drawn at, the first of a
        // pixel at 0. Each of the pixels has the one color, and sees what's
        // under it as sharp as it's shown
        let phase = self.phase.filter(|_| !self.aa).unwrap_or_default();
        self.phased |= !self.aa;
        let a_pixel = if self.aa { 1.0 } else { draw::SAMPLES };
        let mut placed = Matrix::scale((self.px, self.px));
        placed.post_translate((-phase.0, -phase.1));
        let plane = self.canvas.local_to_device_as_3x3();
        let to_pixels = Matrix::concat(&placed, &plane);
        placed.post_scale((a_pixel, a_pixel), None);
        let to_samples = Matrix::concat(&placed, &plane);
        let stretch = space.scale_x().hypot(space.skew_y()).max(space.skew_x().hypot(space.scale_y())) * self.device_scale();
        let sigma = draw::tent_sigma(finite(node.ext().blur_radius) as f64) * self.px;
        // Turned, it's blurred less the way it's narrower
        let near = self.ctm();
        let sigmas = (sigma * near.scale_x().hypot(near.skew_x()), sigma * near.scale_y().hypot(near.skew_y()));
        let reach = look.distance * look.intensity.abs().max(1.0) * (1.0 + look.dispersion) * stretch;
        let mut builder = skia_safe::runtime_effect::RuntimeShaderBuilder::new(effect.clone());
        for (name, values) in self.glass_uniforms(node, &look, &space, &space.invert()?, &to_pixels, &to_pixels.invert()?) {
            if effect.find_uniform(name).is_some() {
                builder.set_uniform_float(name, &values).ok()?;
            }
        }
        let mut under = None;
        if !self.aa {
            // All of a pixel's samples, as two of these are between their
            // middles both ways
            let every_other = skia_safe::runtime_effect::RuntimeShaderBuilder::new(self.kit.every_other.clone()?);
            let some = image_filters::runtime_shader_with_options(&every_other, 1.0, "content", None, false)?;
            under = Some(image_filters::matrix_transform(&Matrix::scale((1.0 / a_pixel, 1.0 / a_pixel)), SamplingOptions::new(FilterMode::Linear, MipmapMode::None), some)?);
        }
        if sigma > 0.0 {
            let widest = sigmas.0.max(sigmas.1);
            let blurred = if widest <= draw::MAX_SIGMA { image_filters::blur(sigmas, TileMode::Decal, under, image_filters::CropRect::default()) } else { draw::wide_blur(widest, 1.0, under, None) };
            under = Some(blurred?);
        }
        let mut glass = if shaped { image_filters::offset((0.0, 0.0), under, image_filters::CropRect::default())? } else { image_filters::runtime_shader_with_options(&builder, reach + 1.0, "under", under, false)? };
        if !self.aa {
            glass = image_filters::matrix_transform(&Matrix::scale((a_pixel, a_pixel)), SamplingOptions::new(FilterMode::Nearest, MipmapMode::None), glass)?;
        }
        let mut paint = Paint::default();
        paint.set_image_filter(glass);
        let area = to_samples.map_rect(bounds).0.with_outset((a_pixel, a_pixel));
        self.canvas.save();
        // Skia draws what a filter's own shader takes at a pixel a unit
        self.canvas.set_matrix(&skia_safe::M44::from(&placed.invert()?));
        // Not the filter cropped, see `tent_layer`
        self.canvas.clip_rect(area, ClipOp::Intersect, false);
        self.canvas.save_layer(&SaveLayerRec::default().paint(&paint));
        super::emit::layer(self.canvas, None);
        // As in `bent`
        if let Some(page) = self.page.filter(|_| self.composited(node).is_some()) {
            self.canvas.clear(page);
        }
        self.canvas.concat(&to_samples);
        self.blurred(node);
        self.canvas.restore();
        self.canvas.restore();
        Some(())
    }

    /// What glass's shader takes, by name: `look`, in `space`, which `back`
    /// takes what it's drawn in to, seen by `to_screen`
    fn glass_uniforms(&self, node: &Node, look: &GlassLook, space: &Matrix, back: &Matrix, to_screen: &Matrix, from_screen: &Matrix) -> Vec<(&'static str, Vec<f32>)> {
        // One turned in three dimensions Figma lights as it is flat
        let shown = if self.lens.is_some() { *space } else { Matrix::concat(&self.ctm(), space) };
        let light = node.ext().light_angle.filter(|angle| angle.is_finite()).unwrap_or(0.0).to_radians() - shown.skew_y().atan2(shown.scale_x()) + std::f32::consts::FRAC_PI_2;
        let values = |m: &Matrix| {
            let mut values = [0.0f32; 9];
            m.get_9(&mut values);
            values
        };
        // Column by column, as shaders have them
        let columns = |m: &Matrix| {
            let v = values(m);
            vec![v[0], v[3], v[6], v[1], v[4], v[7], v[2], v[5], v[8]]
        };
        let to_layer = values(back);
        vec![
            ("to_layer", vec![to_layer[0], to_layer[3], to_layer[1], to_layer[4]]),
            ("to_layer_at", vec![to_layer[2] - look.half_size[0], to_layer[5] - look.half_size[1]]),
            ("half_size", look.half_size.to_vec()),
            ("radii", look.radii.to_vec()),
            ("smoothings", look.smoothings.to_vec()),
            ("light", vec![light.cos(), light.sin()]),
            ("strength", vec![look.strength]),
            ("splay", vec![look.splay]),
            ("far", vec![look.distance]),
            ("intensity", vec![look.intensity]),
            ("bevel", vec![look.bevel]),
            ("dispersion", vec![look.dispersion]),
            ("even", vec![look.even() as u8 as f32]),
            ("alone", vec![self.page.is_none() as u8 as f32]),
            ("to_screen", columns(to_screen)),
            ("from_screen", columns(from_screen)),
        ]
    }

    /// The node's effect space: where its source node is in the node's own
    pub fn effect_space(node: &Node) -> Matrix {
        node.ext()
            .node_to_canvas_space_transform
            .filter(|t| t.iter().all(|v| v.is_finite()))
            .map(|t| rt::to_matrix(&t))
            .unwrap_or_default()
    }

    /// Noise over what the layer drew, only where it drew
    fn noise(&mut self, node: &Node, bounds: Rect) {
        let ext = node.ext();
        // Without anti-aliasing 16 samples a pixel are taken already
        let turned = self.lens.is_some() && self.aa;
        let noise = match () {
            _ if self.patterns > 0 => {
                self.slow = true;
                self.kit.noise_by_hand()
            }
            _ if turned => self.kit.noise_seen(),
            _ => self.kit.noise.as_ref(),
        };
        let (Some(noise), Some(over)) = (noise, &self.kit.noise_over) else {
            return;
        };
        let octaves = self.tree.octaves_of(ext.seed.unwrap_or(0) as i32);
        let color = ext.noise_color.unwrap_or(rt::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.25 });
        let secondary = ext.secondary_noise_color.unwrap_or(rt::Color { r: 1.0, g: 1.0, b: 1.0, a: 0.25 });
        let size = ext.noise_size.unwrap_or([1.0, 1.0]);
        let center = ext.center_point.unwrap_or([0.0, 0.0]);
        let kind = match ext.noise_type {
            Some(rt::NoiseType::Multitone) => 0.0,
            Some(rt::NoiseType::Duotone) => 2.0,
            _ => 1.0,
        };
        let values = [
            draw::LEAST,
            1.0 / size[0].max(1e-3),
            1.0 / size[1].max(1e-3),
            center[0],
            center[1],
            kind,
            ext.density.unwrap_or(0.5).clamp(0.0, 1.0),
            color.r,
            color.g,
            color.b,
            color.a,
            secondary.r,
            secondary.g,
            secondary.b,
            secondary.a,
        ];
        let mut uniforms = Vec::with_capacity((values.len() + 36) * 4);
        let space = Self::effect_space(node);
        let shown = turned.then(|| {
            let mut shown = Matrix::concat(&self.canvas.local_to_device_as_3x3(), &space);
            shown.post_scale((self.px, self.px), None);
            shown
        });
        for value in values.into_iter().chain(octaves).chain(draw::columns(shown.as_ref())) {
            uniforms.extend_from_slice(&value.to_le_bytes());
        }
        let Some(shader) = noise.make_shader(Data::new_copy(&uniforms), &[], None) else {
            return;
        };
        let Some(inverse) = space.invert() else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_shader(shader);
        paint.set_blender(over.clone());
        self.canvas.save();
        self.canvas.concat(&space);
        self.canvas.draw_rect(inverse.map_rect(bounds.with_outset((1.0, 1.0))).0, &paint);
        super::emit::fill_rect(self.canvas, &inverse.map_rect(bounds.with_outset((1.0, 1.0))).0, Color4f::new(0.5, 0.5, 0.5, 1.0));
        self.canvas.restore();
    }

    /// `grain` on a layer turned in three dimensions, which Figma draws flat
    /// first at two texels a pixel, then takes what shows from that
    fn grain_between(&mut self, node: &Node, child: u32, bounds: Rect) -> Option<()> {
        let filter = self.grain(node)?;
        let m = self.canvas.local_to_device_as_3x3();
        let Some(clip) = self.canvas.device_clip_bounds() else { return Some(()) };
        let mut area = m.invert()?.map_rect(Rect::from(clip).with_outset((2.0, 2.0))).0;
        if !area.is_finite() {
            area = bounds;
        } else if !area.intersect(bounds) {
            return Some(());
        }
        let scale = (2.0 * self.device_scale()).min(MOST_UNDER_GLASS / area.width().max(area.height()));
        let clear = Color4f::new(0.0, 0.0, 0.0, 0.0);
        let (image, local) = self.apart((area, scale), (0.0, false), clear, |inner| {
            let mut paint = Paint::default();
            paint.set_image_filter(filter);
            inner.canvas.save_layer(&SaveLayerRec::default().paint(&paint));
            inner.fresh = true;
            inner.draw(child);
            inner.canvas.restore();
        })?;
        let mut to_device = m;
        to_device.post_scale((self.px, self.px), None);
        let mut paint = Paint::default();
        paint.set_anti_alias(false);
        paint.set_shader(draw::seen_shader(self.kit, &image, &local, &to_device)?);
        self.canvas.draw_rect(bounds, &paint);
        super::emit::fill_rect(self.canvas, &bounds, Color4f::new(0.5, 0.5, 0.5, 1.0));
        Some(())
    }

    /// Figma's texture effect: what the layer drew, moved about by noise
    fn grain(&mut self, node: &Node) -> Option<skia_safe::ImageFilter> {
        let ext = node.ext();
        self.slow |= self.patterns > 0;
        let texture = if self.patterns > 0 { self.kit.texture_by_hand()? } else { self.kit.texture.as_ref()? };
        let octaves = self.tree.octaves_of(ext.seed.unwrap_or(0) as i32);
        let size = ext.noise_size.unwrap_or([1.0, 1.0]);
        let center = ext.center_point.unwrap_or([0.0, 0.0]);
        let space = Self::effect_space(node);
        let scale = space.scale_x().hypot(space.skew_y());
        // Moved along the effect's own axes
        let [right, down] = [(1.0, 0.0), (0.0, 1.0)].map(|way| space.map_vector(way) * scale.max(1e-6).recip());
        let values = [draw::LEAST, 1.0 / size[0].max(1e-3), 1.0 / size[1].max(1e-3), center[0], center[1], right.x, right.y, down.x, down.y];
        let mut uniforms = Vec::with_capacity((values.len() + 18) * 4);
        for value in values.into_iter().chain(octaves.into_iter().take(18)) {
            uniforms.extend_from_slice(&value.to_le_bytes());
        }
        let shader = texture.make_shader(Data::new_copy(&uniforms), &[], Some(&space))?;
        let field = image_filters::shader(shader, None);
        let moved = image_filters::displacement_map((ColorChannel::R, ColorChannel::G), 4.0 * finite(node.radius) * scale, field, None, None)?;
        if !ext.clip_to_shape {
            return Some(moved);
        }
        // Kept to what's drawn at all: what's moved there, or what's there
        // already where that's from outside. What's soft isn't seen through
        // what's moved over it
        let solid = |of: Option<skia_safe::ImageFilter>| image_filters::color_filter(draw::silhouette(), of, None);
        let inside = image_filters::blend(BlendMode::DstIn, moved.clone(), solid(None), None)?;
        let rest = image_filters::blend(BlendMode::DstOut, None, solid(Some(moved)), None)?;
        image_filters::merge([Some(inside), Some(rest)], None)
    }

    /// A progressive blur, more from its start to its end: blurs of radii
    /// `progressive_levels` gives, each shown about where the radius is its own
    fn progressive(&mut self, node: &Node, bounds: Rect) {
        let ext = node.ext();
        let space = Self::effect_space(node);
        let point = |offset: Option<rt::Vector>, default: [f32; 2]| {
            // Figma sends them in the space the layer's drawn in already
            match offset.filter(|p| p[0].is_finite() && p[1].is_finite()) {
                Some([x, y]) => Point::new(x, y),
                None => space.map_point((default[0], default[1])),
            }
        };
        let (p0, p1) = faded_along(node, point(ext.start_offset, [0.0, 0.0]), point(ext.end_offset, [0.0, 1.0]));
        let (start, end) = (finite(ext.start_radius), finite(node.radius));
        let levels = progressive_levels(start, end, self.device_scale());
        let pixel = 2.0 / self.device_scale().max(1e-6);
        let mut plus = Paint::default();
        plus.set_blend_mode(BlendMode::Plus);
        let mut dest_in = Paint::default();
        dest_in.set_blend_mode(BlendMode::DstIn);
        let on_page = std::mem::take(&mut self.on_page) && self.page.is_some();
        self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
        super::emit::layer(self.canvas, Some(&bounds));
        for (level, &(at, radius)) in levels.iter().enumerate() {
            let (colors, positions): (Vec<Color4f>, Vec<f32>) = progressive_ramp(&levels, level, at)
                .into_iter()
                .map(|(position, alpha)| (Color4f::new(0.0, 0.0, 0.0, alpha), position))
                .unzip();
            let ramp = Gradient::new(Colors::new(&colors, Some(&positions), TileMode::Clamp, None), Interpolation::default());
            dest_in.set_shader(gradients::linear_gradient((p0, p1), &ramp, None));
            self.canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&plus));
            super::emit::layer(self.canvas, Some(&bounds));
            let sigma = draw::tent_sigma(radius as f64);
            if sigma > 0.0 || on_page {
                self.on_page = on_page;
                self.blur(node, sigma, bounds);
            } else {
                self.blurred(node);
            }
            // All of the pixels its edge is in: one left out would have all of
            // each blur there, which add up to white
            self.canvas.draw_rect(bounds.with_outset((pixel, pixel)), &dest_in);
            super::emit::fill_rect(self.canvas, &bounds, Color4f::new(0.5, 0.5, 0.5, 1.0));
            self.canvas.restore();
        }
        self.canvas.restore();
        let _ = MAX_SIGMA;
    }
}

/// The space of blur `node`'s layer where that leans. Its blur's as round as
/// any in there, so it leans with it, which a shadow's doesn't: Figma gives
/// those no space
pub(super) fn leaning(node: &Node) -> Option<Matrix> {
    let space = Drawer::effect_space(node);
    let (a, b, c, d) = (space.scale_x(), space.skew_y(), space.skew_x(), space.scale_y());
    let size = a * a + b * b + c * c + d * d;
    let even = (a * c + b * d).abs() < 1e-3 * size && (a * a + b * b - c * c - d * d).abs() < 1e-3 * size;
    (!even).then_some(space).filter(|space| space.invert().is_some())
}

/// The start and end of a progressive blur such that it's the same all along
/// what's at right angles to that in its layer, which isn't square to it
/// where the layer leans
pub(super) fn faded_along(node: &Node, start: Point, end: Point) -> (Point, Point) {
    let along = || {
        let space = leaning(node)?;
        let back = space.invert()?;
        let way = back.map_vector((end.x - start.x, end.y - start.y));
        let same = space.map_vector((-way.y, way.x));
        let across = (end.x - start.x) * same.y - (end.y - start.y) * same.x;
        let part = across / (same.x * same.x + same.y * same.y);
        Some(Point::new(start.x + same.y * part, start.y - same.x * part)).filter(|end| end.x.is_finite() && end.y.is_finite())
    };
    (start, along().unwrap_or(end))
}

/// Where along a progressive blur its blurs are shown, from 0 to 1, with
/// their radii: closer together where they're small, as blurs a little apart
/// look alike only where they're big, so the radius a pixel's shown with
/// changes about as smoothly as Figma's, which works one out for each pixel
pub(super) fn progressive_levels(start: f32, end: f32, device: f32) -> Vec<(f32, f32)> {
    let device = device.max(1e-6);
    let (low, high) = (start.min(end) * device, start.max(end) * device);
    if high - low < 1e-3 {
        return vec![(0.0, start), (1.0, end)];
    }
    let mut apart = 1.0f32;
    let radii = loop {
        let mut radii = vec![low];
        while let Some(&r) = radii.last().filter(|&&r| r < high) {
            radii.push((r + apart * (0.35 * r).max(1.0)).min(high));
        }
        if radii.len() <= 12 {
            break radii;
        }
        apart *= 1.5;
    };
    let along = |r: f32| if start <= end { (r - low) / (high - low) } else { (high - r) / (high - low) };
    let mut levels: Vec<(f32, f32)> = radii.into_iter().map(|r| (along(r), r / device)).collect();
    levels.sort_by(|a, b| a.0.total_cmp(&b.0));
    levels
}

/// How much of level `level` of `levels` shows from 0 to 1 along its
/// progressive blur: all of it at its own place, none at its neighbors'
pub(super) fn progressive_ramp(levels: &[(f32, f32)], level: usize, at: f32) -> Vec<(f32, f32)> {
    let mut ramp = Vec::with_capacity(3);
    if let Some(&(before, _)) = level.checked_sub(1).and_then(|before| levels.get(before)) {
        ramp.push((before, 0.0));
    }
    ramp.push((at, 1.0));
    if let Some(&(after, _)) = levels.get(level + 1) {
        ramp.push((after, 0.0));
    }
    ramp
}

/// A pattern's tile as it's drawn, with the images it was waiting for
#[derive(Clone)]
struct PatternTile {
    picture: Picture,
    missing: Vec<String>,
    /// See `draw::tile_image`
    image: Option<(skia_safe::Image, [f32; 2])>,
    used: std::time::Instant,
}

/// The box Figma places a pattern filling `path` in, its curves' handles and
/// all. Not where contours of no segments are, as the one text starts with
pub(super) fn painted_box(path: &Path) -> Rect {
    use skia_safe::PathVerb;
    let segments = path.iter().filter(|rec| !matches!(rec.verb(), PathVerb::Move | PathVerb::Close));
    let points: Vec<Point> = segments.flat_map(|rec| rec.points().to_vec()).collect();
    let mut area = Rect::default();
    area.set_bounds(&points);
    area
}

/// A pattern fill's tile, and where in it its source is drawn
pub(super) struct Pattern {
    pub source: u32,
    frame: Rect,
    kind: rt::PatternTileType,
    spacing: [f32; 2],
    /// How far apart its source is drawn across and down, and how far it
    /// reaches from the corner of its frame
    cell: (f32, f32),
    reach: Rect,
    /// Whether it reaches past its cell, over others
    pub past: bool,
    /// Where its tile starts, from the corner of its frame: where what's
    /// drawn in it does, as Figma has only that in its image
    start: (f32, f32),
    /// What repeats: a cell, with every other row or column moved, or two of
    /// them where it's `past`, as what's moved isn't then the same
    pub tile: Rect,
    /// What repeats with none of it moved
    whole: Rect,
    pub factor: f32,
}

impl Pattern {
    pub fn laid(paint: &rt::Paint, tree: &Tree) -> Option<Pattern> {
        let source = paint.pattern_source_node_id?;
        let frame = paint.pattern_source_absolute_bounds?.to_skia();
        let (sw, sh) = (frame.width().max(1e-3), frame.height().max(1e-3));
        let factor = paint.pattern_scale.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(1.0);
        let spacing = paint.pattern_spacing.unwrap_or([0.0, 0.0]);
        let (cw, ch) = (sw * (1.0 + spacing[0]).max(0.01), sh * (1.0 + spacing[1]).max(0.01));
        let kind = paint.pattern_tile_type.unwrap_or(rt::PatternTileType::Rectangular);
        let tile = Rect::from_wh(cw, ch);
        let whole = match kind {
            rt::PatternTileType::HorizontalHexagonal => Rect::from_wh(cw, ch * 2.0),
            rt::PatternTileType::VerticalHexagonal => Rect::from_wh(cw * 2.0, ch),
            _ => tile,
        };
        let reach = tree.info(source).bounds.map_or(Rect::from_wh(sw, sh), |bounds| bounds.with_offset((-frame.left, -frame.top)));
        let past = !skia_safe::Contains::contains(&tile.with_outset((0.01, 0.01)), reach);
        let start = if past { (0.0, 0.0) } else { (reach.left, reach.top) };
        Some(Pattern { source, frame, kind, spacing, cell: (cw, ch), reach, past, start, tile: if past { whole } else { tile }, whole, factor })
    }

    /// Where the source is drawn to fill `area`, in the order Figma does: row
    /// by row, each from left to right, over what's reached there from before
    fn copies(&self, area: Rect) -> Vec<(f32, f32)> {
        // Closer than this, what's under the last few isn't drawn
        const MOST: f32 = 8.0;
        let (cw, ch) = self.cell;
        // Half a cell more, as some are moved by that
        let first = |from: f32, cell: f32| (-from / cell - 1.5).ceil().max(-MOST) as i32;
        let last = |to: f32, cell: f32| (to / cell + 0.5).floor().min(MOST) as i32;
        let [across, down] = self.staggered();
        let mut out = Vec::new();
        for row in first(self.reach.bottom, ch)..=last(area.bottom - self.reach.top, ch) {
            for column in first(self.reach.right, cw)..=last(area.right - self.reach.left, cw) {
                let half = |moved: bool, nth: i32, cell: f32| if moved && nth & 1 != 0 { cell / 2.0 } else { 0.0 };
                let at = (column as f32 * cw + half(across, row, cw), row as f32 * ch + half(down, column, ch));
                // One that only touches the edge isn't in it
                if Rect::intersects2(&self.reach.with_offset(at), &area.with_inset((0.01, 0.01))) {
                    out.push(at);
                }
            }
        }
        out
    }

    /// Whether every other row is moved by half a tile, and column
    pub fn moved(&self) -> [bool; 2] {
        self.staggered().map(|moved| moved && !self.past)
    }

    fn staggered(&self) -> [bool; 2] {
        [self.kind == rt::PatternTileType::HorizontalHexagonal, self.kind == rt::PatternTileType::VerticalHexagonal]
    }

    /// Texels a unit of the image `tile` is drawn into where it's shown at
    /// `px` pixels a unit: 2 a pixel but 16 along the longer side
    /// of all that's drawn of its source at least, as Figma's, or fewer where
    /// that's too big, or None where that's still too big
    pub fn texels(&self, px: f32) -> Option<f32> {
        // Zooms a hair apart have the same
        let scale = (((px * 2.0).log2() * 4096.0).round() / 4096.0).exp2();
        let all = self.all();
        let area = |rect: &Rect| rect.width() * rect.height();
        let biggest = if self.past && area(&all) > area(&self.tile) { all } else { self.tile };
        let least = 16.0 / all.width().max(all.height()).max(1e-3);
        draw::tile_scale(biggest, scale.max(least)).or_else(|| draw::tile_scale(biggest, scale))
    }

    /// Texels a unit of its tile's image where it's `past`, shown at `px`
    /// pixels a unit, and whether they're smoothed when taken. Figma draws
    /// each of its source from the source's own first texel, which in the
    /// tile is within one where they aren't whole texels apart, so there it
    /// has more. And exact tiles average all the texels under a pixel, not
    /// the ones at the 16 places Figma has where those are fewer, unless
    /// they're smoothed, which ones this many times as big don't look
    pub fn fine(&self, px: f32) -> Option<(f32, bool)> {
        let scale = self.texels(px)?;
        let [across, down] = self.staggered().map(|moved| if moved { 0.5 } else { 1.0 });
        let whole = |scale: f32| [self.cell.0 * across, self.cell.1 * down].iter().all(|apart| (apart * scale - (apart * scale).round()).abs() < 0.01);
        let most: f32 = match () {
            _ if scale > px * 3.5 => 8.0,
            _ if whole(scale) => 1.0,
            _ if whole(scale * 2.0) => 2.0,
            _ => 4.0,
        };
        let (w, h) = (self.tile.width() * scale, self.tile.height() * scale);
        let fits = |times: &f32| w * h * times * times <= (1 << 18) as f32 && w.max(h) * times <= 4096.0;
        let times = [8.0, 4.0, 2.0].into_iter().filter(|&times| times <= most).find(fits).unwrap_or(1.0);
        Some((scale * times, times > 2.0))
    }

    /// All that's drawn of its source, from the corner of its frame
    fn all(&self) -> Rect {
        self.reach
    }

    /// Its source, `picture`, drawn into an image at `scale` texels a unit and
    /// that into its tile
    fn spread(&self, picture: &Picture, scale: f32, images: bool, slow: bool) -> Option<Picture> {
        let all = self.all();
        let (image, _) = draw::tile_image(picture, Rect::from_size(all.size()), scale, images, slow)?;
        let mut recorder = PictureRecorder::new();
        let canvas = recorder.begin_recording(self.tile, false);
        for (x, y) in self.copies(self.tile) {
            canvas.save();
            canvas.translate((x + all.left, y + all.top));
            canvas.scale((1.0 / scale, 1.0 / scale));
            canvas.draw_image_with_sampling_options(&image, (0, 0), SamplingOptions::new(FilterMode::Nearest, MipmapMode::None), None);
            canvas.restore();
        }
        recorder.finish_recording_as_picture(Some(&self.tile))
    }

    /// Places the tile, from its corner, over `area`, see `painted_box`
    pub fn local(&self, paint: &rt::Paint, area: Rect) -> Matrix {
        let along = |alignment: Option<rt::PatternAlignment>, size: f32, tile: f32| match alignment {
            Some(rt::PatternAlignment::Center) => (size - tile) / 2.0,
            Some(rt::PatternAlignment::End) => size - tile,
            _ => 0.0,
        };
        let (sw, sh) = (self.frame.width().max(1e-3), self.frame.height().max(1e-3));
        let x = area.left + along(paint.pattern_horizontal_alignment, area.width(), sw * self.factor);
        let y = area.top + along(paint.pattern_vertical_alignment, area.height(), sh * self.factor);
        let mut local = Matrix::translate((x, y));
        local.pre_scale((self.factor, self.factor), None);
        local.pre_translate(self.start);
        local
    }
}

/// A gradient as a shader in the node's own coordinates, as draw.rs's, from
/// the tree's paint: its transform is the plugin API's `gradientTransform`,
/// and an angular one comes with stops either side of its seam
fn gradient(kit: &Kit, paint: &rt::Paint, kind: PaintType, w: f32, h: f32) -> Option<skia_safe::Shader> {
    let t = rt::to_matrix(&paint.transform.unwrap_or(rt::IDENTITY));
    let mut local = Matrix::scale((w, h));
    local.pre_concat(&t.invert()?);
    let ramp = paint.gradient.as_ref()?;
    if ramp.stops.is_empty() {
        return None;
    }
    let opacity = paint.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
    let colors: Vec<Color4f> = ramp.stops.iter().map(|stop| draw::color(rgba(stop.color), opacity)).collect();
    let positions: Vec<f32> = ramp.stops.iter().map(|stop| stop.position).collect();
    let tile = if ramp.kind == Some(rt::GradientType::Wrap) { TileMode::Repeat } else { TileMode::Clamp };
    let spec = Gradient::new(Colors::new(&colors, Some(&positions), tile, None), interpolation(paint));
    let center = Point::new(0.5, 0.5);
    match kind {
        PaintType::GradientLinear => gradients::linear_gradient((Point::new(0.0, 0.5), Point::new(1.0, 0.5)), &spec, &local),
        PaintType::GradientRadial => gradients::radial_gradient((center, 0.5), &spec, &local),
        PaintType::GradientDiamond => {
            let ramp = gradients::linear_gradient((Point::new(0.0, 0.5), Point::new(1.0, 0.5)), &spec, None)?;
            kit.diamond.as_ref()?.make_shader(Data::new_copy(&[]), &[ramp.into()], Some(&local))
        }
        _ => gradients::sweep_gradient(center, (0.0, 360.0), &spec, &local),
    }
}

/// How the gradient mixes its colors. Figma's default mixes them as they
/// are, not premultiplied
fn interpolation(paint: &rt::Paint) -> Interpolation {
    use skia_safe::gradient::interpolation::{ColorSpace, HueMethod};
    let mut out = Interpolation::default();
    out.color_space = match paint.interpolation_color_space {
        Some(rt::InterpolationColorSpace::Oklab) => ColorSpace::OKLab,
        Some(rt::InterpolationColorSpace::Oklch) => ColorSpace::OKLCH,
        Some(rt::InterpolationColorSpace::Hsl) => ColorSpace::HSL,
        Some(rt::InterpolationColorSpace::SrgbLinear) => ColorSpace::SRGBLinear,
        _ => return out,
    };
    out.hue_method = match paint.interpolation_hue_method {
        Some(rt::InterpolationHueMethod::Longer) => HueMethod::Longer,
        Some(rt::InterpolationHueMethod::Increasing) => HueMethod::Increasing,
        Some(rt::InterpolationHueMethod::Decreasing) => HueMethod::Decreasing,
        _ => HueMethod::Shorter,
    };
    out
}

/// The key of the image `paint` fills with, adjusted ones kept apart
pub(super) fn image_key(paint: &rt::Paint) -> Option<String> {
    if let Some(emoji) = &paint.emoji_id {
        return Some(emoji.key());
    }
    let image = paint.image.as_ref().or(paint.thumbnail.as_ref())?;
    let hash = image.hex();
    Some(match paint.filter_color_adjust {
        Some(adjust) => {
            let adjust = Adjust::sent(|name| match name {
                "exposure" => adjust.exposure,
                "contrast" => adjust.contrast,
                "vibrance" => adjust.vibrance,
                "temperature" => adjust.temperature,
                "tint" => adjust.tint,
                "highlights" => adjust.highlights,
                _ => adjust.shadows,
            });
            if adjust == Adjust::default() { hash } else { format!("{hash}#{}", adjust.key()) }
        }
        None => hash,
    })
}

/// Where image fill `paint` of a `w` by `h` node goes: all over it, but an
/// emoji's, which goes in its place in the text
pub(super) fn image_place(paint: &rt::Paint, w: f32, h: f32) -> Rect {
    let emoji = paint.emoji_id.as_ref().and(paint.transform).and_then(|t| rt::to_matrix(&t).invert());
    let mut at = Matrix::scale((w, h));
    at.pre_concat(&emoji.unwrap_or_default());
    at.map_rect(Rect::from_wh(1.0, 1.0)).0
}

/// How wide all of image fill `paint` is in a `w` by `h` node before it's come,
/// by the size Figma says it has, for one that's cropped or tiled to be asked
/// for as big as it's needed at once, not again once it has. As big as where
/// it goes if it doesn't say. Figma says it's twice as big as it is, turned as
/// its file says, which only a tiled one's size goes by
pub(super) fn image_width(paint: &rt::Paint, w: f32, h: f32) -> f32 {
    let side = |side: Option<i32>| side.and_then(|side| u32::try_from(side).ok()).map(|side| side / 2).filter(|side| *side > 0);
    let original = side(paint.original_image_width).zip(side(paint.original_image_height)).filter(|_| paint.emoji_id.is_none());
    let laid = original.and_then(|original| Some(draw::image_scale(&image_layout(paint, w, h, original)?.0) * original.0 as f32));
    laid.filter(|wide| wide.is_finite() && *wide > 0.0).unwrap_or_else(|| {
        let place = image_place(paint, w, h);
        place.width().max(place.height())
    })
}

/// How image fill `paint` lays an image `original` big in a `w` by `h` node:
/// what maps the original's pixels to the node's coordinates, and how it tiles
pub(super) fn image_layout(paint: &rt::Paint, w: f32, h: f32, original: (u32, u32)) -> Option<(Matrix, TileMode)> {
    let (iw, ih) = (original.0 as f32, original.1 as f32);
    let mode = paint.image_scale_mode.unwrap_or(rt::ImageScaleMode::Fill);
    let (to_node, tile) = match mode {
        rt::ImageScaleMode::Tile => {
            // Turned as FILL turns it, the grid from the box's corner
            let s = paint.image_scaling_factor.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(1.0);
            let turns = ((paint.image_rotation_deg.unwrap_or(0.0) / 90.0).round() as i64).rem_euclid(4);
            let (rw, rh) = if turns % 2 == 1 { (ih, iw) } else { (iw, ih) };
            let mut m = Matrix::translate((rw * s / 2.0, rh * s / 2.0));
            m.pre_rotate(turns as f32 * 90.0, None);
            m.pre_scale((s, s), None);
            m.pre_translate((-iw / 2.0, -ih / 2.0));
            (m, TileMode::Repeat)
        }
        rt::ImageScaleMode::Stretch => {
            let t = rt::to_matrix(&paint.transform.unwrap_or(rt::IDENTITY));
            let mut m = Matrix::scale((w, h));
            m.pre_concat(&t.invert()?);
            m.pre_scale((1.0 / iw, 1.0 / ih), None);
            (m, TileMode::Decal)
        }
        _ => {
            // FILL covers the box, FIT fits in it, both centered, turned
            // in quarter turns
            let turns = ((paint.image_rotation_deg.unwrap_or(0.0) / 90.0).round() as i64).rem_euclid(4);
            let (rw, rh) = if turns % 2 == 1 { (ih, iw) } else { (iw, ih) };
            let s = if mode == rt::ImageScaleMode::Fit { (w / rw).min(h / rh) } else { (w / rw).max(h / rh) };
            let mut m = Matrix::translate((w / 2.0, h / 2.0));
            m.pre_rotate(turns as f32 * 90.0, None);
            m.pre_scale((s, s), None);
            m.pre_translate((-iw / 2.0, -ih / 2.0));
            (m, TileMode::Decal)
        }
    };
    Some((to_node, tile))
}

/// What `id` is within transforms and groups of one, up to eight deep
pub(super) fn alone(tree: &Tree, mut id: u32) -> Option<&Node> {
    for _ in 0..8 {
        let node = tree.node(id)?;
        match node.op {
            Op::StaticTransformBinding => id = node.child?,
            Op::Group if node.children.len() == 1 => id = node.children[0],
            _ => return Some(node),
        }
    }
    None
}

/// Whether `id` draws one paint over one path, and nothing else
pub(super) fn single_draw(tree: &Tree, id: u32) -> bool {
    alone(tree, id).is_some_and(|node| match node.op {
        Op::Fill => node.geometry.as_ref().is_some_and(|g| g.path.is_some() && g.paints.len() == 1),
        Op::FillGlyphs => node.ext().painted_glyph_geometry.as_ref().is_some_and(|g| g.paints.len() == 1),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A photo's asked for as wide before it's here as once it is, however
    /// it's laid. Where Figma says nothing of its size, as wide as its node
    #[test]
    fn as_wide_before_it_comes() {
        use rt::{ImageScaleMode, Paint};
        let modes = [ImageScaleMode::Fill, ImageScaleMode::Fit, ImageScaleMode::Tile, ImageScaleMode::Stretch];
        // A third of it across and half of it down
        let crop = Some([1.0 / 3.0, 0.0, 0.2, 0.0, 0.5, 0.1]);
        for (mode, degrees, size) in modes.into_iter().flat_map(|mode| [0.0, 90.0].into_iter().flat_map(move |degrees| [(4000, 3000), (300, 900)].map(|size| (mode, degrees, size)))) {
            let paint = |width, height| Paint {
                image_scale_mode: Some(mode),
                image_rotation_deg: Some(degrees),
                image_scaling_factor: Some(0.5),
                transform: crop,
                original_image_width: width,
                original_image_height: height,
                ..Paint::default()
            };
            let told = (size.0 * 2, size.1 * 2);
            let said = paint(Some(told.0), Some(told.1));
            let (to_node, _) = image_layout(&said, 200.0, 100.0, (size.0 as u32, size.1 as u32)).unwrap();
            let here = draw::image_scale(&to_node) * size.0 as f32;
            assert_eq!(image_width(&said, 200.0, 100.0), here, "{size:?} turned {degrees}");
            for unsaid in [paint(None, None), paint(Some(0), Some(told.1)), paint(Some(told.0), Some(-1)), paint(Some(told.0), None)] {
                assert_eq!(image_width(&unsaid, 200.0, 100.0), 200.0);
            }
        }
        // Squeezed to nothing, there's no telling
        let flat = Paint { image_scale_mode: Some(ImageScaleMode::Stretch), transform: Some([0.0; 6]), original_image_width: Some(40), original_image_height: Some(30), ..Paint::default() };
        assert_eq!(image_width(&flat, 200.0, 100.0), 200.0);
    }

    /// Written out as text, what thousands of nodes draw took longer to hash
    /// than all else of a change to them
    #[test]
    fn hashes_what_nodes_draw_by_its_bits() {
        use rt::{Color, Geometry, NodeExt, Paint, Rect, WRITTEN};
        let color = Color { r: 0.1, g: 0.2, b: 0.3, a: 1.0 };
        let paint = Paint { kind: Some(PaintType::Solid), opacity: Some(0.5), color: Some(color), ..Paint::default() };
        let path = |values: &[f32], x: f32| {
            let metadata = rt::PathMetadata { values: values.to_vec(), bounds: Some(Rect { x, y: 0.0, w: 10.0, h: 10.0 }), ..Default::default() };
            Some(Arc::new(rt::Path { metadata: Some(metadata), ..Default::default() }))
        };
        let shape = |paints: &[Paint]| Some(Geometry { path: path(&[1.0], 0.0), paints: paints.iter().cloned().map(Arc::new).collect(), ..Geometry::default() });
        let node = Node { op: Op::Fill, transform: Some(rt::IDENTITY), paint_size: Some([10.0, 10.0]), geometry: shape(&[paint.clone()]), ..Node::default() };
        WRITTEN.set(0);
        let (all, free) = own_hash(&node);
        assert_eq!(own_hash(&Node { id: 7, ..node.clone() }), (all, free));

        // Whatever of it changes, it's another
        let with = |change: &dyn Fn(&mut Node)| {
            let mut node = node.clone();
            change(&mut node);
            own_hash(&node)
        };
        let painted = |change: &dyn Fn(&mut Paint)| {
            let mut paint = paint.clone();
            change(&mut paint);
            with(&|node| node.geometry = shape(&[paint.clone()]))
        };
        let stop = |position| rt::ColorStop { color, position };
        let moved = with(&|node| node.transform = Some([1.0, 0.0, 0.5, 0.0, 1.0, 0.0]));
        assert_eq!(moved.1, free);
        let mut hashes = vec![(all, free), moved, with(&|node| node.transform = None)];
        hashes.extend([
            with(&|node| node.op = Op::Blend),
            with(&|node| node.paint_size = Some([10.0, 10.5])),
            with(&|node| node.paint_size = None),
            with(&|node| node.opacity = Some(0.5)),
            with(&|node| node.radius = Some(0.5)),
            with(&|node| node.bg_blur_expansion_for_frame_fill = Some(0.5)),
            with(&|node| node.is_created_from_brush = true),
            with(&|node| node.blend_mode = Some(rt::BlendMode::Multiply)),
            with(&|node| node.color = Some(color)),
            with(&|node| node.ext = Some(Box::default())),
            with(&|node| node.ext = Some(Box::new(NodeExt { offset: Some([1.0, 0.0]), ..NodeExt::default() }))),
            with(&|node| node.child = Some(1)),
            with(&|node| node.geometry = None),
            with(&|node| node.geometry = shape(&[])),
            with(&|node| node.geometry = shape(&[paint.clone(), paint.clone()])),
            with(&|node| node.geometry.as_mut().unwrap().glyphs = 1),
            with(&|node| node.geometry.as_mut().unwrap().path = path(&[2.0], 0.0)),
            with(&|node| node.geometry.as_mut().unwrap().path = path(&[1.0], 1.0)),
            with(&|node| node.fill_geometries = node.geometry.take().into_iter().collect()),
            with(&|node| node.stroke_geometries = node.geometry.take().into_iter().collect()),
            painted(&|paint| paint.kind = None),
            painted(&|paint| paint.blend_mode = Some(rt::BlendMode::Multiply)),
            painted(&|paint| paint.opacity = Some(0.25)),
            painted(&|paint| paint.color = Some(Color { a: 0.5, ..color })),
            painted(&|paint| paint.transform = Some(rt::IDENTITY)),
            painted(&|paint| paint.image_scaling_factor = Some(0.5)),
            painted(&|paint| paint.pattern_source_node_id = Some(1)),
            painted(&|paint| paint.gradient = Some(rt::Gradient { stops: vec![stop(0.0), stop(1.0)], ..Default::default() })),
            painted(&|paint| paint.gradient = Some(rt::Gradient { stops: vec![stop(0.0), stop(0.5)], ..Default::default() })),
            painted(&|paint| paint.image = Some(rt::Image { hash: vec![1; 20], ..Default::default() })),
            painted(&|paint| paint.thumbnail = Some(rt::Image { hash: vec![1; 20], ..Default::default() })),
            painted(&|paint| paint.custom_effect_texture = Some(rt::EffectTexture { intra_layer_chain: vec![rt::ChainEntry { params_json: Some("{}".into()), ..Default::default() }], ..Default::default() })),
            with(&|node| node.ext = Some(Box::new(NodeExt { instance_transforms: vec![rt::IDENTITY; 2], ..NodeExt::default() }))),
            with(&|node| node.ext = Some(Box::new(NodeExt { spatial_transform: vec![1.0; 12], ..NodeExt::default() }))),
        ]);
        assert_eq!(WRITTEN.get(), 0, "bytes written out as text");
        let all: crate::native_renderer::fast::HashSet<_> = hashes.iter().map(|(all, _)| all).collect();
        assert_eq!(all.len(), hashes.len(), "some hash the same");
    }

    /// A page of 100,000 layers has room for 65,536 or more of them
    #[test]
    fn whats_worked_out_for_a_node_is_small() {
        assert!(size_of::<(u32, Info)>() <= 64, "{} bytes", size_of::<(u32, Info)>());
    }

    /// Several threads each hash some of many nodes
    #[test]
    fn hashes_go_to_the_nodes_they_are_of() {
        let mut tree = Tree::new(Schema::bundled());
        let ids = 0..HASHED_ALONE as u32 * 2 + 100;
        for id in ids.clone() {
            tree.forest.nodes.insert(id, Arc::new(Node { id, op: Op::Group, opacity: Some(id as f32), ..Node::default() }));
        }
        tree.renew(&rt::Applied { new_nodes: ids.clone().collect(), ..Default::default() }, None, &[]);
        assert!(ids.into_iter().all(|id| tree.owns[&id] == own_hash(&tree.forest.nodes[&id])));
    }

    #[test]
    fn draws_parts_over_the_scene() {
        let mut tree = Tree::new(Schema::bundled());
        for id in 1..=4 {
            tree.forest.nodes.insert(id, Arc::new(Node { id, op: Op::Group, ..Node::default() }));
        }
        let part = |root, x, masks: &[u32]| Layer { root, x, y: 0.0, opacity: 1.0, masks: masks.to_vec() };
        let mut new = Vec::new();
        tree.layer(&[part(2, 5.0, &[4]), part(3, 0.0, &[])], &mut new);
        // Moved, then clipped where it was. What's over it is as it came
        let [moved, clipped] = new[..] else { panic!("{new:?}") };
        assert_eq!(tree.roots, [clipped, 3]);
        assert_eq!(tree.node(clipped).map(|node| (node.op, node.alpha_node, node.color_node)), Some((Op::Mask, Some(4), Some(moved))));
        assert_eq!(tree.node(moved).map(|node| (node.child, node.transform)), Some((Some(2), Some([1.0, 0.0, 5.0, 0.0, 1.0, 0.0]))));
        // One that stays where it is keeps its nodes, one that moves doesn't
        tree.roots.clear();
        new.clear();
        tree.layer(&[part(2, 5.0, &[4]), part(3, 1.0, &[])], &mut new);
        assert_eq!(new.len(), 1);
        assert!(![moved, clipped].contains(&new[0]));
        assert_eq!(tree.roots, [clipped, new[0]]);
    }

    /// What stays while the rest of what's drawn with it moves isn't moved
    /// with it, though it's at the page's origin or says where only its
    /// effect is
    #[test]
    fn moved_apart() {
        let look = |x: f32, still: f32, clamp: bool| {
            let mut tree = Tree::new(Schema::bundled());
            let mut put = |id, node| tree.forest.nodes.insert(id, Arc::new(Node { id, ..node }));
            for (id, x) in [(1, still), (2, x), (3, x)] {
                put(id, Node { op: Op::Fill, transform: Some([1.0, 0.0, x, 0.0, 1.0, 0.0]), ..Node::default() });
            }
            let ext = clamp.then(|| Box::new(rt::NodeExt { clamp: Some(rt::Rect { x: 0.0, y: 0.0, w: 9.0, h: 9.0 }), ..Default::default() }));
            put(4, Node { op: Op::Blur, child: Some(3), ext, ..Node::default() });
            put(5, Node { op: Op::Group, children: [1, 2, 4].into(), ..Node::default() });
            tree.look(&Place { id: 5, at: Matrix::default(), clips: Clips::of(&[]) })
        };
        let by = |to: Look, from: Look| to.moved(&from).map(|((x, _), _)| x);
        assert_eq!(by(look(23.0, 3.0, false), look(20.0, 0.0, false)), Some(3.0), "all of it");
        assert_eq!(by(look(23.0, 0.0, false), look(20.0, 0.0, false)), None, "but what's at the origin");
        assert_eq!(by(look(23.0, 3.0, true), look(20.0, 0.0, true)), None, "but the box it's blurred in");
        assert!(look(20.0, 0.0, true).same(&look(20.0, 0.0, true)));
    }

    /// What's placed nowhere, in groups that are split, is in no unit, and
    /// the rest is where it was
    #[test]
    fn placed_nowhere() {
        let mut tree = Tree::new(Schema::bundled());
        SPLIT_AT.set(2);
        let mut put = |id, node| tree.forest.nodes.insert(id, Arc::new(Node { id, ..node }));
        for id in [8, 9] {
            put(id, Node { op: Op::FillGlyphs, paint_size: Some([10.0, 10.0]), ..Node::default() });
        }
        put(2, Node { op: Op::Group, children: [8, 9].into(), ..Node::default() });
        let placed = |child, at| Node { op: Op::StaticTransformBinding, child: Some(child), transform: Some(at), ..Node::default() };
        put(3, placed(2, [f32::NAN, 0.0, 0.0, 0.0, 1.0, 0.0]));
        put(4, placed(2, [1.0, 0.0, f32::INFINITY, 0.0, 1.0, 0.0]));
        put(5, placed(2, [1e30, 0.0, 0.0, 0.0, 1e30, 0.0]));
        put(6, placed(5, [1e30, 0.0, 0.0, 0.0, 1e30, 0.0]));
        put(7, placed(2, [1.0, 0.0, 50.0, 0.0, 1.0, 0.0]));
        tree.roots = vec![3, 4, 6, 7];
        let units = tree.units().0;
        let at: Vec<Rect> = units.iter().map(|unit| unit.bounds).collect();
        assert_eq!(at, [Rect::from_xywh(40.0, -10.0, 30.0, 30.0); 2]);
    }
}
