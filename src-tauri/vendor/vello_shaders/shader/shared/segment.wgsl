// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT OR Unlicense

// Segments laid out for contiguous storage
struct Segment {
    // Points are relative to tile origin
    point0: vec2<f32>,
    point1: vec2<f32>,
}

// Ligma: where a segment meets its tile's left edge, which path_tiling has
// only those that do start or end at, rather than kept in each, as only
// area antialiasing asks, and it took a third of their memory
fn left_edge(segment: Segment) -> f32 {
    return select(select(1e9, segment.point1.y, segment.point1.x == 0.0), segment.point0.y, segment.point0.x == 0.0);
}

// A line segment produced by flattening and ready for rasterization.
//
// The name is perhaps too playful, but reflects the fact that these
// lines are completely unordered. They will flow through coarse path
// rasterization, then the per-tile segments will be scatter-written into
// segment storage so that each (tile, path) tuple gets a contiguous
// slice of segments.
struct LineSoup {
    path_ix: u32,
    // Ligma: scalars, as points would leave a gap of a sixth of its memory
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

// An intermediate data structure for sorting tile segments.
struct SegmentCount {
    // Reference to element of LineSoup array
    line_ix: u32,
    // Two count values packed into a single u32
    // Lower 16 bits: index of segment within line
    // Upper 16 bits: index of segment within segment slice
    counts: u32,
}

// Ligma: how many columns a line has gone by the `i`th of the cells it
// crosses, of `cols` columns and `rows` rows past its first. Rounded, a line
// as good as level had its cells in the row above or below it, outside the
// path's own tiles, in those of whichever path is next to it in memory, which
// then had a strip of it missing or drawn that isn't there
fn line_z(a: f32, b: f32, i: f32, rows: f32, cols: f32) -> f32 {
    return clamp(floor(a * i + b), max(0.0, i - rows), min(i, cols));
}

// Ligma: a thousandth of a step of the mask tables, see where they're read in
// fine.wgsl
const MASK_NUDGE = 0.001;

// Ligma: the samples above `y` down a pixel, which are two to each eighth
// down it, see vello_encoding's mask.rs. One just on it isn't, nudged as the
// tables are, as an edge on a sixteenth, as glyphs' often are, is just on a
// row of them
fn rows16(y: f32) -> u32 {
    return 2u * u32(floor(8.0 * y + 0.5 - MASK_NUDGE));
}
