// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT OR Unlicense

// This must be kept in sync with `ConfigUniform` in `research/vello_encoding/src/config.rs`
struct Config {
    width_in_tiles: u32,
    height_in_tiles: u32,

    target_width: u32,
    target_height: u32,

    // The initial color applied to the pixels in a tile during the fine stage.
    // The format is packed RGBA8 in MSB order.
    base_color: u32,

    n_drawobj: u32,
    n_path: u32,
    n_clip: u32,

    // To reduce the number of bindings, info and bin data are combined
    // into one buffer.
    bin_data_start: u32,

    // offsets within scene buffer (in u32 units)
    pathtag_base: u32,
    pathdata_base: u32,

    drawtag_base: u32,
    drawdata_base: u32,

    transform_base: u32,
    style_base: u32,

    // Sizes of bump allocated buffers (in element size units)
    lines_size: u32,
    binning_size: u32,
    tiles_size: u32,
    seg_counts_size: u32,
    segments_size: u32,
    blend_size: u32,
    ptcl_size: u32,
    // Ligma: where the scene is put in the target, after its own
    // transforms
    view_a: f32,
    view_b: f32,
    view_c: f32,
    view_d: f32,
    view_e: f32,
    view_f: f32,
    ablate: u32,
    // Ligma: whether the target's written premultiplied, as it's drawn,
    // so light added over nothing is kept, in the lowest bit. In the next,
    // whether 16 samples of each pixel are drawn
    premultiplied: u32,
    // Ligma: how fine's dealt out in rounds, see `PAUSE_NEVER` in fine.wgsl
    pause: u32,
    // Ligma: how many of binning's partitions coarse goes over at once, all
    // of them if 0, see `Kept` in coarse.wgsl
    coarse: u32,
    // Ligma: rectangles of the tiles drawn, the first across and down and
    // past the last, a byte each. All of them if the first's 0
    parts: array<vec4<u32>, 2>,
}

// Geometry of tiles and bins

const TILE_WIDTH = 16u;
const TILE_HEIGHT = 16u;
// Number of tiles per bin
// Ligma: 8 by 8, so coarse has four times the workgroups, as a busy part
// of the view is spread over more of them
const N_TILE_X = 8u;
const N_TILE_Y = 8u;
const N_TILE = N_TILE_X * N_TILE_Y;

// Ligma: bins' headers are laid out in blocks of this many, as binning
// covers them
const N_BIN_BLOCK = 256u;

// Not currently supporting non-square tiles
const TILE_SCALE = 0.0625;

// The "split" point between using local memory in fine for the blend stack and spilling to the blend_spill buffer.
// A higher value will increase vgpr ("register") pressure in fine, but decrease required dynamic memory allocation.
// If changing, also change in research/vello_shaders/src/cpu/coarse.rs.
const BLEND_STACK_SPLIT = 8u;

// The following are computed in draw_leaf from the generic gradient parameters
// encoded in the scene, and stored in the gradient's info struct, for
// consumption during fine rasterization.

// Radial gradient kinds
const RAD_GRAD_KIND_CIRCULAR = 1u;
const RAD_GRAD_KIND_STRIP = 2u;
const RAD_GRAD_KIND_FOCAL_ON_CIRCLE = 3u;
const RAD_GRAD_KIND_CONE = 4u;

// Radial gradient flags
const RAD_GRAD_SWAPPED = 1u;
