//! Figma's 3D layers. A layer turned in 3D is a plane: flat content placed
//! by a 4 by 4 matrix and flattened onto the plane it's in. A frame with a
//! perspective that keeps its layers in 3D is a composition, whose planes,
//! and those of compositions in it, hide one another by depth and are cut
//! where they cross
//!
//! Spatial nodes from flat content down are worked out once into a plan:
//! the planes back to front, each with the 3 by 3 matrix that draws its
//! content into the space they're in, and the lines it's cut along. So a
//! plane is drawn as flat content through a matrix, with a perspective only
//! where a frame has one, and never to a texture of its own

use super::rt::{self, MetadataType, Node, Op};
use super::tree::{Tree, DEPTH};
use skia_safe::{Matrix, Rect};

/// Row major, as Figma sends them: a point's a column
pub type M4 = [f64; 16];

pub const IDENTITY: M4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// How near the eye a plane's drawn up to, as its distance over the
/// perspective's: nearer it grows without end, and behind the eye there's
/// nothing to draw. Figma draws one as near as shows, and Skia this near
const NEAR: f64 = 1.0 / 16384.0;

/// How far from where a plan is a plane passing the eye counts as showing,
/// in units, as it shows without end, which what's drawn where can't go by
const FAR: f32 = 131072.0;

/// How far apart planes are told apart from, in units: nearer, they're in
/// one plane, drawn in the order they're painted
const THIN: f64 = 0.01;

/// Pieces a composition's planes are cut into at most, past which those
/// that cross are drawn whole, by where their middles are
const MOST: usize = 1024;

type P3 = [f64; 3];

/// A line a plane's cut along, in the space the plan's drawn in: what's
/// drawn is where `line[0] * x + line[1] * y + line[2]` isn't negative,
/// `line[0]` and `line[1]` a unit long
pub struct Cut {
    pub line: [f64; 3],
    /// Drawn before what cut it, which is drawn over its edge, so it
    /// reaches a pixel past the line: two smoothed edges that met along it
    /// would show what's behind through the seam
    pub under: bool,
}

/// A plane, or what's left of one cut by others, to draw
pub struct Layer {
    pub content: u32,
    /// Draws its content into the plan's space
    pub to: Matrix,
    /// No perspective in `to`
    pub affine: bool,
    /// Where it shows, in that space
    pub bounds: Rect,
    /// What shows of its content, corners in turn, in the content's space
    pub outline: Vec<(f32, f32)>,
    pub cuts: Vec<Cut>,
    /// What its content tells which way it faces by, see `faces_away`
    pub facing: M4,
    pub blend: Option<rt::BlendMode>,
}

pub struct Plan {
    /// Where the plan's space is in the space the plan's drawn in: its
    /// planes are placed from near where they are, as far from a page's
    /// corner a matrix with a perspective is too coarse to place them by
    pub origin: (f32, f32),
    /// Back to front
    pub layers: Vec<Layer>,
    /// Where any of its planes could show, whichever way they face
    pub reach: Option<Rect>,
    /// No perspective in any of it
    pub affine: bool,
    /// A plane of it blends with those under it and no further, as those
    /// of a composition do, so it's drawn apart from what's under it
    pub apart: bool,
}

/// Under a plane of a composition being drawn, the planes drawn before it:
/// what a background blur or glass in it has under it, besides what's under
/// the composition, which is all Figma sends it (see `composited`)
#[derive(Clone)]
pub struct Behind {
    pub plan: std::sync::Arc<Plan>,
    /// How many of its layers are drawn
    pub drawn: usize,
    /// What places the plan's space where it's drawn
    pub m: Matrix,
    /// What it's seen through, a background blur or glass, where they're
    /// drawn again under one
    pub through: Option<Through>,
    /// What's drawn before the blur or glass in its own plane, in the space
    /// that's drawn in. Figma leaves blurs and glass out of it
    pub local: Option<u32>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Through {
    Blur,
    Glass,
}

impl Behind {
    /// Under layer `drawn` of `plan`, drawn by `m` while under `was`
    pub fn under(plan: &std::sync::Arc<Plan>, drawn: usize, m: Matrix, was: Option<&Behind>) -> Option<Behind> {
        Some(Behind { plan: plan.clone(), drawn, m, through: was.and_then(|was| was.through), local: None })
    }

    /// Under layer `drawn` of these, as they're drawn again under another
    pub fn further(&self, drawn: usize) -> Option<Behind> {
        Some(Behind { drawn, local: None, ..self.clone() })
    }

    /// What `node`, a background blur or glass, has under it of these
    pub fn of(&self, node: &Node) -> Option<Behind> {
        let local = node.ext().local_backdrop;
        let through = if node.op == rt::Op::Glass { Through::Glass } else { Through::Blur };
        ((self.drawn > 0 || local.is_some()) && node.ext().uses_composited_backdrop && !self.clear(node)).then(|| Behind { through: Some(through), local, ..self.clone() })
    }

    /// Whether what's behind `node`, as in `of`, shows as it is, as Figma
    /// neither blurs nor bends it there: under another that does it itself,
    /// but for a blur seen through glass
    pub fn clear(&self, node: &Node) -> bool {
        node.ext().uses_composited_backdrop && self.through.is_some_and(|through| through == Through::Blur || node.op == rt::Op::Glass)
    }

    pub fn layers(&self) -> &[Layer] {
        &self.plan.layers[..self.drawn]
    }
}

pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [0.0; 16];
    for row in 0..4 {
        for column in 0..4 {
            out[row * 4 + column] = (0..4).map(|k| a[row * 4 + k] * b[k * 4 + column]).sum();
        }
    }
    out
}

/// A transform node's matrix
pub fn of(node: &Node) -> M4 {
    let m = &node.ext().spatial_transform;
    if m.len() != 16 || m.iter().any(|value| !value.is_finite()) {
        return IDENTITY;
    }
    std::array::from_fn(|i| m[i] as f64)
}

/// What `m` does to a plane's own points, which have no depth, as far as
/// where they show: x, y and w
fn flat(m: &M4) -> [f64; 9] {
    [m[0], m[1], m[3], m[4], m[5], m[7], m[12], m[13], m[15]]
}

fn det3(m: &[f64; 9]) -> f64 {
    m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6])
}

fn inverse3(m: &[f64; 9]) -> Option<[f64; 9]> {
    let det = det3(m);
    let scale = m.iter().fold(0.0f64, |most, value| most.max(value.abs()));
    if !det.is_finite() || det.abs() <= 1e-18 * scale.powi(3).max(1e-300) {
        return None;
    }
    let by = 1.0 / det;
    Some([
        (m[4] * m[8] - m[5] * m[7]) * by,
        (m[2] * m[7] - m[1] * m[8]) * by,
        (m[1] * m[5] - m[2] * m[4]) * by,
        (m[5] * m[6] - m[3] * m[8]) * by,
        (m[0] * m[8] - m[2] * m[6]) * by,
        (m[2] * m[3] - m[0] * m[5]) * by,
        (m[3] * m[7] - m[4] * m[6]) * by,
        (m[1] * m[6] - m[0] * m[7]) * by,
        (m[0] * m[4] - m[1] * m[3]) * by,
    ])
}

fn det4(m: &M4) -> f64 {
    let minor = |row: usize, column: usize| {
        let mut sub = [0.0; 9];
        let mut at = 0;
        for r in (0..4).filter(|&r| r != row) {
            for c in (0..4).filter(|&c| c != column) {
                sub[at] = m[r * 4 + c];
                at += 1;
            }
        }
        det3(&sub)
    };
    (0..4).map(|column| if column % 2 == 0 { 1.0 } else { -1.0 } * m[column] * minor(0, column)).sum()
}

/// Whether a plane placed by `facing`, all the matrices since facing was
/// last told afresh, shows its back: its points come out turning the other
/// way round on screen, unless the matrices mirror space itself, as a layer
/// flipped in its own plane does, which shows its front flipped
pub fn faces_away(facing: &M4) -> bool {
    det3(&flat(facing)) * det4(facing) < 0.0
}

/// Whether `node` is drawn only where the plane it's in shows its front
pub fn hides_back(node: &Node) -> bool {
    node.op == Op::Metadata && node.ext().metadata_type == Some(MetadataType::BackfaceHidden)
}

struct Leaf {
    content: u32,
    m: M4,
    facing: M4,
    blend: Option<rt::BlendMode>,
    hidden: bool,
}

fn gather(tree: &Tree, id: u32, m: &M4, facing: &M4, depth: u8, composed: &mut bool, out: &mut Vec<Leaf>) {
    let Some(node) = tree.node(id).filter(|_| depth < DEPTH) else {
        return;
    };
    let ext = node.ext();
    match node.op {
        Op::SpatialTransform => {
            if let Some(child) = ext.spatial_transform_child_id {
                let t = of(node);
                gather(tree, child, &mul(m, &t), &mul(facing, &t), depth + 1, composed, out);
            }
        }
        Op::SpatialComposition => {
            *composed = true;
            for &child in &ext.spatial_composition_child_ids {
                gather(tree, child, m, facing, depth + 1, composed, out);
            }
        }
        Op::SpatialPlane => {
            let Some(content) = ext.spatial_plane_content_id else { return };
            let facing = if ext.spatial_plane_resets_facing { IDENTITY } else { *facing };
            let hidden = tree.node(content).is_some_and(|content| hides_back(content)) && faces_away(&facing);
            out.push(Leaf { content, m: *m, facing, blend: ext.spatial_plane_blend_mode, hidden });
        }
        // Flat content with no plane around it is one as it is
        _ => out.push(Leaf { content: id, m: *m, facing: *facing, blend: None, hidden: false }),
    }
}

/// `bounds` of a plane placed by `m`, as far as it's in front of the eye,
/// where it shows and how deep, and whether any of it was too near
fn shape(m: &M4, bounds: Rect) -> (Vec<P3>, bool) {
    let corners = [(bounds.left, bounds.top), (bounds.right, bounds.top), (bounds.right, bounds.bottom), (bounds.left, bounds.bottom)];
    let placed: Vec<[f64; 4]> = corners
        .iter()
        .map(|&(u, v)| {
            let (u, v) = (u as f64, v as f64);
            [m[0] * u + m[1] * v + m[3], m[4] * u + m[5] * v + m[7], m[8] * u + m[9] * v + m[11], m[12] * u + m[13] * v + m[15]]
        })
        .collect();
    let near = placed.iter().any(|p| p[3] < NEAR);
    let kept: Vec<[f64; 4]> = if near {
        let mut kept = Vec::with_capacity(6);
        for (i, a) in placed.iter().enumerate() {
            let b = &placed[(i + 1) % placed.len()];
            let (da, db) = (a[3] - NEAR, b[3] - NEAR);
            if da >= 0.0 {
                kept.push(*a);
            }
            if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
                let t = da / (da - db);
                kept.push(std::array::from_fn(|k| a[k] + t * (b[k] - a[k])));
            }
        }
        kept
    } else {
        placed
    };
    (kept.iter().map(|p| [p[0] / p[3], p[1] / p[3], p[2] / p[3]]).collect(), near)
}

/// The plane `points` are in: its normal, a unit long, and how far along
/// it the plane is, and twice the area they show as
struct Flat {
    n: P3,
    d: f64,
    shown: f64,
}

fn flat_of(points: &[P3]) -> Option<Flat> {
    let first = *points.first()?;
    let mut n = [0.0; 3];
    let mut middle = [0.0; 3];
    for (i, a) in points.iter().enumerate() {
        let b = &points[(i + 1) % points.len()];
        // From the first of them, as they're far from the origin in a page
        let (a, b): (P3, P3) = (std::array::from_fn(|k| a[k] - first[k]), std::array::from_fn(|k| b[k] - first[k]));
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
        for k in 0..3 {
            middle[k] += a[k] / points.len() as f64;
        }
    }
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if !length.is_finite() || length <= 1e-12 {
        return None;
    }
    let shown = n[2].abs();
    let n = n.map(|value| value / length);
    let d = -(0..3).map(|k| n[k] * (middle[k] + first[k])).sum::<f64>();
    Some(Flat { n, d, shown })
}

struct Piece {
    leaf: usize,
    points: Vec<P3>,
    cuts: Vec<Cut>,
}

fn side(flat: &Flat, point: &P3) -> f64 {
    flat.n[0] * point[0] + flat.n[1] * point[1] + flat.n[2] * point[2] + flat.d
}

/// Which side of `flat` a piece is on: 1 or -1, 0 in it and 2 across it
fn across(flat: &Flat, points: &[P3]) -> i8 {
    let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
    for point in points {
        let at = side(flat, point);
        (least, most) = (least.min(at), most.max(at));
    }
    match (least >= -THIN, most <= THIN) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => -1,
        (false, false) => 2,
    }
}

/// `points` either side of `flat`
fn halves(flat: &Flat, points: &[P3]) -> (Vec<P3>, Vec<P3>) {
    let (mut front, mut back) = (Vec::with_capacity(points.len() + 1), Vec::with_capacity(points.len() + 1));
    for (i, a) in points.iter().enumerate() {
        let b = &points[(i + 1) % points.len()];
        let (da, db) = (side(flat, a), side(flat, b));
        if da >= -THIN {
            front.push(*a);
        }
        if da <= THIN {
            back.push(*a);
        }
        if (da > THIN && db < -THIN) || (da < -THIN && db > THIN) {
            let t = da / (da - db);
            let p: P3 = std::array::from_fn(|k| a[k] + t * (b[k] - a[k]));
            front.push(p);
            back.push(p);
        }
    }
    (front, back)
}

/// Where plane `of` meets `by`, as a line across where `of` shows, the
/// side of it in front of `by` kept
fn line(of: &Flat, by: &Flat) -> Option<[f64; 3]> {
    if of.n[2].abs() <= 1e-12 {
        return None;
    }
    let k = by.n[2] / of.n[2];
    let line = [by.n[0] - k * of.n[0], by.n[1] - k * of.n[1], by.d - k * of.d];
    let length = line[0].hypot(line[1]);
    (length.is_finite() && length > 1e-12).then(|| line.map(|value| value / length))
}

/// Pieces back to front: the one painted first is taken, as Figma does, those
/// in its plane with it in the order they're painted, and the rest go either
/// side of it, those across it cut in two. Which one cuts the other shows
/// where one blurs what's behind it: that's cut or whole
fn order(pieces: Vec<Piece>, flats: &[Flat], made: &mut usize, out: &mut Vec<Piece>) {
    if pieces.len() <= 1 {
        out.extend(pieces);
        return;
    }
    let by = &flats[pieces[0].leaf];
    let (mut front, mut back, mut level) = (Vec::new(), Vec::new(), Vec::new());
    for (i, piece) in pieces.into_iter().enumerate() {
        let which = if i == 0 { 0 } else { across(by, &piece.points) };
        match which {
            0 => level.push(piece),
            1 => front.push(piece),
            -1 => back.push(piece),
            _ => {
                let cut = line(&flats[piece.leaf], by).filter(|_| *made < MOST);
                let Some(cut) = cut else {
                    // Whole, on the side its middle is
                    let middle: P3 = std::array::from_fn(|k| piece.points.iter().map(|p| p[k]).sum::<f64>() / piece.points.len() as f64);
                    if side(by, &middle) >= 0.0 { front.push(piece) } else { back.push(piece) }
                    continue;
                };
                *made += 1;
                let (ahead, behind) = halves(by, &piece.points);
                // The one drawn first is the one further from the eye
                let ahead_first = by.n[2] < 0.0;
                let mut cuts_ahead: Vec<Cut> = piece.cuts.iter().map(|cut| Cut { line: cut.line, under: cut.under }).collect();
                let mut cuts_behind = piece.cuts;
                cuts_ahead.push(Cut { line: cut, under: ahead_first });
                cuts_behind.push(Cut { line: cut.map(|value| -value), under: !ahead_first });
                if ahead.len() >= 3 {
                    front.push(Piece { leaf: piece.leaf, points: ahead, cuts: cuts_ahead });
                }
                if behind.len() >= 3 {
                    back.push(Piece { leaf: piece.leaf, points: behind, cuts: cuts_behind });
                }
            }
        }
    }
    level.sort_by_key(|piece| piece.leaf);
    // The eye looks down the depths, so what's the way the normal points is
    // nearer when it points up them
    let (first, last) = if by.n[2] >= 0.0 { (back, front) } else { (front, back) };
    order(first, flats, made, out);
    out.extend(level);
    order(last, flats, made, out);
}

/// The plan of spatial node `id`, reached from flat content, where facing
/// is told afresh, whatever plane that content's in
pub fn plan(tree: &Tree, id: u32) -> Plan {
    let mut leaves = Vec::new();
    let mut composed = false;
    gather(tree, id, &IDENTITY, &IDENTITY, 0, &mut composed, &mut leaves);
    let origin = leaves.iter().find_map(|leaf| corner(&leaf.m, tree.info(leaf.content).bounds?)).unwrap_or((0.0, 0.0));
    let around = Rect::new(-FAR, -FAR, FAR, FAR);
    let mut reach: Option<Rect> = None;
    let mut pieces = Vec::new();
    let mut flats = Vec::with_capacity(leaves.len());
    // Each leaf's own matrix back, and the cuts that keep it in front of
    // the eye
    let mut backs = Vec::with_capacity(leaves.len());
    for (index, leaf) in leaves.iter().enumerate() {
        flats.push(Flat { n: [0.0, 0.0, 1.0], d: 0.0, shown: 0.0 });
        backs.push(None);
        let Some(bounds) = tree.info(leaf.content).bounds else { continue };
        let m = from(&leaf.m, origin);
        let h = flat(&m);
        let Some(back) = inverse3(&h) else { continue };
        let (points, near) = shape(&m, bounds);
        let Some(flat) = flat_of(&points).filter(|flat| points.len() >= 3 && flat.shown > 1e-9 && flat.n[2].abs() > 1e-9) else { continue };
        let Some(mut shown) = bounds_of(&points) else { continue };
        if !shown.intersect(around) {
            continue;
        }
        reach = Some(reach.map_or(shown, |reach| Rect::join2(reach, shown)));
        flats[index] = flat;
        if leaf.hidden {
            continue;
        }
        // One over w is the bottom row of the matrix back, of where a
        // point shows
        let mut cuts = Vec::new();
        if near {
            let scale = back[6].hypot(back[7]);
            if scale > 1e-300 {
                cuts.push(Cut { line: [-back[6] / scale, -back[7] / scale, (1.0 / NEAR - back[8]) / scale], under: false });
                cuts.push(Cut { line: [back[6] / scale, back[7] / scale, back[8] / scale], under: false });
            }
        }
        backs[index] = Some((h, back));
        pieces.push(Piece { leaf: index, points, cuts });
    }
    let ordered = if composed && pieces.len() > 1 {
        let mut out = Vec::with_capacity(pieces.len());
        let mut made = 0;
        order(pieces, &flats, &mut made, &mut out);
        out
    } else {
        pieces
    };
    let mut layers = Vec::with_capacity(ordered.len());
    for piece in ordered {
        let leaf = &leaves[piece.leaf];
        let (Some((h, back)), Some(bounds)) = (backs[piece.leaf], bounds_of(&piece.points)) else { continue };
        let affine = h[6].abs() <= 1e-12 && h[7].abs() <= 1e-12 && h[8] > 0.0;
        let h = if affine { [h[0] / h[8], h[1] / h[8], h[2] / h[8], h[3] / h[8], h[4] / h[8], h[5] / h[8], 0.0, 0.0, 1.0] } else { h };
        layers.push(Layer {
            content: leaf.content,
            to: Matrix::new_all(h[0] as f32, h[1] as f32, h[2] as f32, h[3] as f32, h[4] as f32, h[5] as f32, h[6] as f32, h[7] as f32, h[8] as f32),
            affine,
            bounds,
            outline: piece
                .points
                .iter()
                .map(|p| {
                    let w = back[6] * p[0] + back[7] * p[1] + back[8];
                    (((back[0] * p[0] + back[1] * p[1] + back[2]) / w) as f32, ((back[3] * p[0] + back[4] * p[1] + back[5]) / w) as f32)
                })
                .collect(),
            cuts: piece.cuts,
            facing: leaf.facing,
            blend: leaf.blend,
        });
    }
    let affine = layers.iter().all(|layer| layer.affine);
    let apart = composed && layers.iter().any(|layer| super::tree::blends(layer.blend));
    Plan { origin, layers, reach: reach.map(|reach| reach.with_offset(origin)), affine, apart }
}

/// `m` placing into the space that's at `origin` of the one it places into
fn from(m: &M4, origin: (f32, f32)) -> M4 {
    let mut m = *m;
    for column in 0..4 {
        m[column] -= origin.0 as f64 * m[12 + column];
        m[4 + column] -= origin.1 as f64 * m[12 + column];
    }
    m
}

/// Where the corner of `bounds` furthest from the eye shows, placed by `m`,
/// to whole units: near where the plane is, and not where it passes the eye
fn corner(m: &M4, bounds: Rect) -> Option<(f32, f32)> {
    [(bounds.left, bounds.top), (bounds.right, bounds.top), (bounds.right, bounds.bottom), (bounds.left, bounds.bottom)]
        .iter()
        .map(|&(u, v)| {
            let (u, v) = (u as f64, v as f64);
            (m[0] * u + m[1] * v + m[3], m[4] * u + m[5] * v + m[7], m[12] * u + m[13] * v + m[15])
        })
        .filter(|&(x, y, w)| w >= NEAR && (x / w).is_finite() && (y / w).is_finite())
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(x, y, w)| ((x / w).round() as f32, (y / w).round() as f32))
}

fn bounds_of(points: &[P3]) -> Option<Rect> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for p in points {
        bounds = Some(match bounds {
            Some((left, top, right, bottom)) => (left.min(p[0]), top.min(p[1]), right.max(p[0]), bottom.max(p[1])),
            None => (p[0], p[1], p[0], p[1]),
        });
    }
    let (left, top, right, bottom) = bounds?;
    let rect = Rect::new(left as f32, top as f32, right as f32, bottom as f32);
    rect.is_finite().then_some(rect)
}

/// What's left of `points`, corners in turn, on the side of `line` kept
fn kept(points: &[(f64, f64)], [a, b, c]: [f64; 3]) -> Vec<(f64, f64)> {
    let mut kept = Vec::with_capacity(points.len() + 1);
    for (i, &p) in points.iter().enumerate() {
        let q = points[(i + 1) % points.len()];
        let (dp, dq) = (a * p.0 + b * p.1 + c, a * q.0 + b * q.1 + c);
        if dp >= 0.0 {
            kept.push(p);
        }
        if (dp > 0.0 && dq < 0.0) || (dp < 0.0 && dq > 0.0) {
            let t = dp / (dp - dq);
            kept.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
        }
    }
    kept
}

/// What's left of `rect` inside `cuts`, its corners in turn, those drawn
/// under what cut them reaching `past` further
pub fn cut(rect: Rect, cuts: &[Cut], past: f64) -> Option<Vec<(f32, f32)>> {
    let mut points: Vec<(f64, f64)> =
        vec![(rect.left as f64, rect.top as f64), (rect.right as f64, rect.top as f64), (rect.right as f64, rect.bottom as f64), (rect.left as f64, rect.bottom as f64)];
    for cut in cuts {
        let [a, b, c] = cut.line;
        points = kept(&points, [a, b, if cut.under { c + past } else { c }]);
        if points.len() < 3 {
            return None;
        }
    }
    Some(points.into_iter().map(|(x, y)| (x as f32, y as f32)).collect())
}

/// `to`, which draws a plane's content with a perspective, as the matrix
/// without one that's nearest it where the plane shows biggest: what tells
/// how sharp to draw by, which goes by a matrix's scale. `outline` is what
/// shows of the content and `clip` where anything does, where `to` draws
/// to, and the scale's at most `most`. None where none of the plane shows
pub fn lens(to: &Matrix, outline: &[(f32, f32)], clip: Rect, most: f32) -> Option<Matrix> {
    let mut values = [0.0f32; 9];
    to.get_9(&mut values);
    let h = values.map(|value| value as f64);
    // Inside each side of `clip`, and in front of the eye, as lines across
    // the content
    let inside = |row: usize, at: f32, sign: f64| {
        let at = at as f64;
        [sign * (h[row] - at * h[6]), sign * (h[row + 1] - at * h[7]), sign * (h[row + 2] - at * h[8])]
    };
    let mut points: Vec<(f64, f64)> = outline.iter().map(|&(u, v)| (u as f64, v as f64)).collect();
    for line in [[h[6], h[7], h[8]], inside(0, clip.left, 1.0), inside(0, clip.right, -1.0), inside(3, clip.top, 1.0), inside(3, clip.bottom, -1.0)] {
        points = kept(&points, line);
        if points.len() < 3 {
            return None;
        }
    }
    let mut best: Option<(f64, [f64; 6])> = None;
    for (u, v) in points {
        let w = h[6] * u + h[7] * v + h[8];
        let (x, y) = ((h[0] * u + h[1] * v + h[2]) / w, (h[3] * u + h[4] * v + h[5]) / w);
        let (a, b, c, d) = ((h[0] - x * h[6]) / w, (h[1] - x * h[7]) / w, (h[3] - y * h[6]) / w, (h[4] - y * h[7]) / w);
        let scale = a.hypot(c).max(b.hypot(d));
        if w > 0.0 && scale.is_finite() && scale > 0.0 && best.as_ref().is_none_or(|(most, _)| scale > *most) {
            let by = (most as f64 / scale).min(1.0);
            let (a, b, c, d) = (a * by, b * by, c * by, d * by);
            best = Some((scale, [a, b, x - a * u - b * v, c, d, y - c * u - d * v]));
        }
    }
    best.map(|(_, [a, b, x, c, d, y])| Matrix::new_all(a as f32, b as f32, x as f32, c as f32, d as f32, y as f32, 0.0, 0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn_y(degrees: f64, x: f64, z: f64) -> M4 {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [cos, 0.0, sin, x, 0.0, 1.0, 0.0, 0.0, -sin, 0.0, cos, z, 0.0, 0.0, 0.0, 1.0]
    }

    fn perspective(cx: f64, cy: f64, d: f64) -> M4 {
        [1.0, 0.0, -cx / d, 0.0, 0.0, 1.0, -cy / d, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0 / d, 1.0]
    }

    #[test]
    fn facing() {
        assert!(!faces_away(&IDENTITY));
        assert!(faces_away(&turn_y(180.0, 0.0, 0.0)));
        assert!(!faces_away(&turn_y(60.0, 0.0, 0.0)));
        assert!(faces_away(&turn_y(120.0, 0.0, 0.0)));
        // Flipped in its own plane, it still shows its front
        let mut flipped = IDENTITY;
        flipped[0] = -1.0;
        assert!(!faces_away(&flipped));
        // Turned 75 degrees, a layer right of the eye shows its back and
        // one left of it its front, as Figma draws them
        let p = perspective(180.0, 130.0, 200.0);
        let mut right = turn_y(75.0, 287.059, 48.296);
        right[7] = 75.0;
        let mut left = turn_y(75.0, 47.059, 48.296);
        left[7] = 75.0;
        assert!(faces_away(&mul(&p, &right)));
        assert!(!faces_away(&mul(&p, &left)));
    }

    #[test]
    fn crossing() {
        // Two planes that cross in the middle: each is cut in two there,
        // or one is, and what's drawn last is nearest
        let a = turn_y(45.0, 0.0, 0.0);
        let b = turn_y(-45.0, 0.0, 0.0);
        let bounds = Rect::new(-50.0, -50.0, 50.0, 50.0);
        let shapes: Vec<Vec<P3>> = [a, b].iter().map(|m| shape(m, bounds).0).collect();
        let flats: Vec<Flat> = shapes.iter().map(|points| flat_of(points).unwrap()).collect();
        let pieces = shapes.into_iter().enumerate().map(|(leaf, points)| Piece { leaf, points, cuts: Vec::new() }).collect();
        let (mut out, mut made) = (Vec::new(), 0);
        order(pieces, &flats, &mut made, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(made, 1);
        let depth = |piece: &Piece| piece.points.iter().map(|p| p[2]).sum::<f64>() / piece.points.len() as f64;
        assert!(depth(&out[0]) < depth(&out[2]));
        assert!(out[0].cuts.iter().all(|cut| cut.under) && out[2].cuts.iter().all(|cut| !cut.under));
    }

    #[test]
    fn level() {
        // Planes at one depth keep the order they're painted in, and one
        // behind them is drawn first
        let bounds = Rect::new(0.0, 0.0, 10.0, 10.0);
        let depths = [5.0, 5.0, -3.0];
        let shapes: Vec<Vec<P3>> = depths.iter().map(|&z| shape(&turn_y(0.0, 0.0, z), bounds).0).collect();
        let flats: Vec<Flat> = shapes.iter().map(|points| flat_of(points).unwrap()).collect();
        let pieces = shapes.into_iter().enumerate().map(|(leaf, points)| Piece { leaf, points, cuts: Vec::new() }).collect();
        let (mut out, mut made) = (Vec::new(), 0);
        order(pieces, &flats, &mut made, &mut out);
        assert_eq!(out.iter().map(|piece| piece.leaf).collect::<Vec<_>>(), [2, 0, 1]);
        assert_eq!(made, 0);
    }

    #[test]
    fn near() {
        // A plane that passes the eye is kept only in front of it
        let m = mul(&perspective(0.0, 0.0, 100.0), &turn_y(80.0, 0.0, 0.0));
        let (points, near) = shape(&m, Rect::new(-150.0, -10.0, 150.0, 10.0));
        assert!(near);
        assert!(points.iter().all(|p| p[0].is_finite() && p[0].abs() < 150.0 / NEAR));
    }

    #[test]
    fn far() {
        // A card turned through the eye of a frame a long way down a page:
        // placed from near where it is, it's as it'd be at the page's
        // corner, where from the corner it's lost
        let card = turn_y(40.0, 100.0, 50.0);
        let bounds = Rect::new(0.0, 0.0, 160.0, 110.0);
        let mut down = IDENTITY;
        (down[3], down[7]) = (4000.0, 120000.0);
        let here = mul(&perspective(180.0, 130.0, 1.0), &card);
        let there = mul(&down, &here);
        let origin = corner(&there, bounds).unwrap();
        assert!((origin.0 - 4000.0).abs() < 400.0 && (origin.1 - 120000.0).abs() < 400.0);
        let moved = from(&there, origin);
        let back = inverse3(&flat(&moved)).unwrap();
        let (points, near) = shape(&moved, bounds);
        assert!(near && points.len() >= 3);
        let (at, _) = shape(&here, bounds);
        for (p, q) in points.iter().zip(&at) {
            let scale = q[0].abs().max(q[1].abs()).max(1.0);
            assert!((p[0] + origin.0 as f64 - 4000.0 - q[0]).abs() < 1e-6 * scale && (p[1] + origin.1 as f64 - 120000.0 - q[1]).abs() < 1e-6 * scale);
        }
        // And back to its content from where it shows
        for p in &points {
            let w = back[6] * p[0] + back[7] * p[1] + back[8];
            let (u, v) = ((back[0] * p[0] + back[1] * p[1] + back[2]) / w, (back[3] * p[0] + back[4] * p[1] + back[5]) / w);
            assert!((-0.01..=160.01).contains(&u) && (-0.01..=110.01).contains(&v), "{u} {v}");
        }
    }

    #[test]
    fn lensed() {
        // A plane that goes on to the eye, seen through a window: what
        // draws it is as big as the plane is at its biggest in the window,
        // and there's nothing to draw in a window it isn't in
        let m = flat(&mul(&perspective(0.0, 0.0, 100.0), &turn_y(80.0, 0.0, 0.0)));
        let to = Matrix::new_all(m[0] as f32, m[1] as f32, m[2] as f32, m[3] as f32, m[4] as f32, m[5] as f32, m[6] as f32, m[7] as f32, m[8] as f32);
        let outline = [(-150.0, -10.0), (100.0, -10.0), (100.0, 10.0), (-150.0, 10.0)];
        let scale = |lens: &Matrix| lens.scale_x().hypot(lens.skew_y()).max(lens.skew_x().hypot(lens.scale_y()));
        let near = lens(&to, &outline, Rect::new(-40.0, -40.0, 40.0, 40.0), 1e6).unwrap();
        let wide = lens(&to, &outline, Rect::new(-4000.0, -4000.0, 4000.0, 4000.0), 1e6).unwrap();
        assert!(scale(&near) > 1.0 && scale(&wide) > 4.0 * scale(&near));
        assert!((scale(&lens(&to, &outline, Rect::new(-4000.0, -4000.0, 4000.0, 4000.0), 8.0).unwrap()) - 8.0).abs() < 1e-3);
        assert!(lens(&to, &outline, Rect::new(500.0, 500.0, 600.0, 600.0), 1e6).is_none());
    }

    #[test]
    fn nested() {
        // A frame with a perspective turned in another's, and a card
        // turned in it: the card's nearer edge is in front of both
        let outer = perspective(180.0, 130.0, 600.0);
        let inner = mul(&[0.8660254, 0.0, 0.5, 76.07695, 0.0, 1.0, 0.0, 40.0, -0.5, 0.0, 0.8660254, 60.0, 0.0, 0.0, 0.0, 1.0], &perspective(120.0, 90.0, 500.0));
        let card = [1.0, 0.0, 0.0, 40.0, 0.0, 0.76604444, -0.6427876, 47.867558, 0.0, 0.6427876, 0.76604444, -5.3533173, 0.0, 0.0, 0.0, 1.0];
        let ms = [outer, mul(&outer, &inner), mul(&mul(&outer, &inner), &card)];
        let bounds = [Rect::new(0.0, 0.0, 360.0, 260.0), Rect::new(0.0, 0.0, 240.0, 180.0), Rect::new(-2.0, -2.0, 162.0, 112.0)];
        let shapes: Vec<Vec<P3>> = ms.iter().zip(bounds).map(|(m, bounds)| shape(m, bounds).0).collect();
        let flats: Vec<Flat> = shapes.iter().map(|points| flat_of(points).unwrap()).collect();
        let pieces = shapes.into_iter().enumerate().map(|(leaf, points)| Piece { leaf, points, cuts: Vec::new() }).collect();
        let (mut out, mut made) = (Vec::new(), 0);
        order(pieces, &flats, &mut made, &mut out);
        assert_eq!(out.last().map(|piece| piece.leaf), Some(2));
    }

    #[test]
    fn cutting() {
        let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
        let half = cut(rect, &[Cut { line: [1.0, 0.0, -5.0], under: false }], 1.0).unwrap();
        assert!(half.iter().all(|p| p.0 >= 5.0));
        let under = cut(rect, &[Cut { line: [1.0, 0.0, -5.0], under: true }], 1.0).unwrap();
        assert!(under.iter().any(|p| p.0 == 4.0));
        assert!(cut(rect, &[Cut { line: [1.0, 0.0, -20.0], under: false }], 1.0).is_none());
    }
}
