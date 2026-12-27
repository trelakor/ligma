// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT OR Unlicense

// The coarse rasterization stage.

#import config
#import bump
#import drawtag
#import ptcl
#import tile

@group(0) @binding(0)
var<uniform> config: Config;

@group(0) @binding(1)
var<storage> scene: array<u32>;

@group(0) @binding(2)
var<storage> draw_monoids: array<DrawMonoid>;

// TODO: dedup
struct BinHeader {
    element_count: u32,
    chunk_offset: u32,
}

@group(0) @binding(3)
var<storage> bin_headers: array<BinHeader>;

@group(0) @binding(4)
var<storage> info_bin_data: array<u32>;

@group(0) @binding(5)
var<storage> paths: array<Path>;

@group(0) @binding(6)
var<storage, read_write> tiles: array<Tile>;

@group(0) @binding(7)
var<storage, read_write> bump: BumpAllocators;

@group(0) @binding(8)
var<storage, read_write> ptcl: array<u32>;

// Ligma: a big scene's draw objects are gone over a round at a time, each a
// dispatch of its own, as a GPU doesn't stop partway through one for a frame
// to show. In between it's kept here how far each bin is, in partitions, and
// then what each tile's command list is up to
@group(0) @binding(9)
var<storage, read_write> kept: array<u32>;

// How much a tile keeps. Must be kept in sync with vello's render.rs
const KEPT_SIZE = 40u;
const KEPT_BEGINS = 8u;
const KEPT_EDGES = 24u;
var<workgroup> sh_from: u32;

// Much of this code assumes WG_SIZE == N_TILE. If these diverge, then
// a fair amount of fixup is needed.
const WG_SIZE = N_TILE;
// Draw objects in each of binning's partitions
const PART_SIZE = 256u;
const N_SLICE = WG_SIZE / 32u;

var<workgroup> sh_bitmaps: array<array<atomic<u32>, N_TILE>, N_SLICE>;
var<workgroup> sh_part_count: array<u32, WG_SIZE>;
var<workgroup> sh_part_offsets: array<u32, WG_SIZE>;
var<workgroup> sh_drawobj_ix: array<u32, WG_SIZE>;
var<workgroup> sh_tile_stride: array<u32, WG_SIZE>;
var<workgroup> sh_tile_width: array<u32, WG_SIZE>;
var<workgroup> sh_tile_x0y0: array<u32, WG_SIZE>;
var<workgroup> sh_tile_count: array<u32, WG_SIZE>;
var<workgroup> sh_tile_base: array<u32, WG_SIZE>;
var<workgroup> sh_tile_counts: array<u32, WG_SIZE / 16u>;
// Ligma: what each tile needs to know of a draw object, read once for all of
// them, as each read is a wait
var<workgroup> sh_tag: array<u32, WG_SIZE>;
var<workgroup> sh_drawdata: array<u32, WG_SIZE>;
var<workgroup> sh_first: array<u32, WG_SIZE>;
var<workgroup> sh_info: array<u32, WG_SIZE>;
var<workgroup> sh_flags: array<u32, WG_SIZE>;

// helper functions for writing ptcl

var<private> cmd_offset: u32;
var<private> cmd_limit: u32;

// Ligma: where each layer open in the tile began, to take it back out where
// nothing's drawn in it and it'd leave what's under it as it is, as a layer
// a blend mode or opacity puts over a shape far from the tile does
const EMPTY_DEPTHS = 16u;
var<private> layer_begins: array<u32, EMPTY_DEPTHS>;
// Ligma: how many edges were in the tile as each began, and in the top bit
// whether it starts as a copy of what's under it
var<private> layer_edges: array<u32, EMPTY_DEPTHS>;
const LAYER_COPIES = 0x80000000u;
const LAYER_EDGES = 0x7fffffffu;

// Ligma: a bit for each layer open, whether something in it takes more of what's
// drawn in it so far than to be drawn over it
var<private> layers_mix: u32;

// Ligma: whether what's in a layer ended with `blend` is drawn over what's under
// it as it is
fn goes_over(blend: u32) -> bool {
    return blend == 3u || blend == 0x8003u;
}

// Whether a layer with nothing drawn in it, ended with `blend`, leaves what's
// under it as it is
fn leaves_under(blend: u32) -> bool {
    if blend >= 0x10000u {
        return false;
    }
    let compose = blend & 0xffu;
    // Linear dodge is normal with this compose's tag
    return compose == 2u || compose == 3u || compose == 4u || compose == 9u || compose == 11u || compose == 12u || compose == 13u || blend == 10u;
}

// Ligma: in a layer's blend mode, that it covers all that's drawn in it
const BLEND_COVERS = 0x20000u;

// Ligma: whether what's blended by `blend` isn't on average as its average
// blended, unlike by those that are straight lines from what's over
fn uneven(blend: u32) -> bool {
    let mixed = blend >> 8u;
    return (blend & 0xffu) == 3u && mixed >= 4u && mixed <= 15u && mixed != 11u;
}

// Ligma: has the image that's all there is in the layer that began at `begin`
// blend by itself, and tells whether it could
fn blend_image(begin: u32, blend: u32, alpha: f32) -> bool {
    if cmd_offset < begin + 4u {
        return false;
    }
    let cover = cmd_offset - begin - 3u;
    if ptcl[cmd_offset - 2u] != CMD_IMAGE || !(cover == 1u && ptcl[begin + 1u] == CMD_SOLID || cover == 4u && ptcl[begin + 1u] == CMD_FILL) {
        return false;
    }
    let image = ptcl[cmd_offset - 1u];
    // Only as Figma samples images, by `IMAGE_QUALITY_HIGH`
    if ((info_bin_data[image + 8u] >> 12u) & 0x23u) != 2u {
        return false;
    }
    for (var i = begin; i < begin + cover; i += 1u) {
        ptcl[i] = ptcl[i + 1u];
    }
    ptcl[begin + cover] = CMD_IMAGE_BLENDED;
    ptcl[begin + cover + 1u] = image;
    ptcl[begin + cover + 2u] = blend;
    ptcl[begin + cover + 3u] = bitcast<u32>(alpha);
    cmd_offset = begin + cover + 4u;
    return true;
}

// Ligma: has all there is in the layer that began at `begin`, if it's one shape
// of a color, gradient or shadow, kept to what `tile` covers by itself, and
// tells whether it could. Images are taken by what's shown of their own shape
fn draw_within(begin: u32, tile: Tile, tile_ix: u32, draw_flags: u32) -> bool {
    let shape = select(select(0u, 4u, ptcl[begin + 1u] == CMD_FILL), 1u, ptcl[begin + 1u] == CMD_SOLID);
    let brush_at = begin + 1u + shape;
    let brush = ptcl[brush_at];
    var size = 0u;
    if brush == CMD_COLOR {
        size = 2u;
    } else if brush == CMD_LIN_GRAD || brush == CMD_RAD_GRAD || brush == CMD_SWEEP_GRAD || brush == CMD_BLUR_RECT {
        size = 3u;
    }
    if shape == 0u || size == 0u || cmd_offset != brush_at + size || (config.premultiplied & 2u) == 0u || (config.ablate & 16384u) != 0u {
        return false;
    }
    let was_at = cmd_offset;
    alloc_cmd(8u);
    if cmd_offset != was_at {
        return false;
    }
    let places = vec2(ptcl[brush_at + 1u], ptcl[brush_at + 2u]);
    ptcl[begin] = CMD_NOTHING;
    cmd_offset = select(brush_at, begin + 1u, shape == 1u);
    let at = cmd_offset;
    write_path(tile, tile_ix, draw_flags);
    if shape != 1u {
        ptcl[at] = CMD_FILL_WITHIN;
    }
    ptcl[cmd_offset] = brush;
    ptcl[cmd_offset + 1u] = places.x;
    if size == 3u {
        ptcl[cmd_offset + 2u] = places.y;
    }
    cmd_offset += size;
    return true;
}

// Make sure there is space for a command of given size, plus a jump if needed
fn alloc_cmd(size: u32) {
    if cmd_offset + size >= cmd_limit {
        // We might be able to save a little bit of computation here
        // by setting the initial value of the bump allocator.
        let ptcl_dyn_start = config.width_in_tiles * config.height_in_tiles * PTCL_INITIAL_ALLOC;
        var new_cmd = ptcl_dyn_start + atomicAdd(&bump.ptcl, PTCL_INCREMENT);
        if new_cmd + PTCL_INCREMENT > config.ptcl_size {
            // This sets us up for technical UB, as lots of threads will be writing
            // to the same locations. But I think it's fine, and predicating the
            // writes would probably slow things down.
            new_cmd = 0u;
            atomicOr(&bump.failed, STAGE_COARSE);
        }
        ptcl[cmd_offset] = CMD_JUMP;
        ptcl[cmd_offset + 1u] = new_cmd;
        cmd_offset = new_cmd;
        cmd_limit = cmd_offset + (PTCL_INCREMENT - PTCL_HEADROOM);
    }
}

// Ligma: how many shapes have edges in the tile
var<private> edges: u32;
// Ligma: whether even one edge in it is each sample's, as a luminance mask
// ends in it, which keeps each sample by its own luminance, or a layer that
// mixes its colors with what's under it, which has an edge
var<private> by_samples: bool;
const LUMINANCE_MASK_TAG = 0x10000u;

// Whether a layer ended with `blend` makes other colors of what's under it
// than one over it does, which on average aren't what the average's are
fn mixes(blend: u32) -> bool {
    return blend < 0x10000u && (blend & 0x7f00u) != 0u || blend == LINEAR_BURN_TAG || blend == LINEAR_DODGE_TAG;
}

// Ligma: whether a path's edges touch `tile_ix`, those between its samples too,
// so which of fine's shaders draws the tile is the same with those left out
fn touches(tile_ix: u32) -> bool {
    return tiles[tile_ix].segment_count_or_ix != 0u;
}

// Ligma: `tile_ix`, with only what's counted in its count
fn read_tile(tile_ix: u32) -> Tile {
    let tile = tiles[tile_ix];
    return Tile(tile.backdrop, tile.segment_count_or_ix & ~TILE_CROSSED);
}

// Ligma: whether a path that only has edges between the samples of `tile_ix`,
// and covers none of them, is there. Drawn, it'd change nothing, but a layer
// it's all there is in would, as what's under one is kept in 8 bits
fn crossed_only(tile_ix: u32, draw_flags: u32) -> bool {
    let tile = tiles[tile_ix];
    return tile.segment_count_or_ix == TILE_CROSSED && covers_none(tile.backdrop, draw_flags);
}

// Whether a path with no edges in a tile covers none of it
fn covers_none(backdrop: i32, draw_flags: u32) -> bool {
    let even_odd = (draw_flags & DRAW_INFO_FLAGS_FILL_RULE_BIT) != 0u;
    let inverse = (draw_flags & DRAW_INFO_FLAGS_INVERSE_BIT) != 0u;
    return (select(backdrop, abs(backdrop) & 1, even_odd) == 0) != inverse;
}

fn write_path(tile: Tile, tile_ix: u32, draw_flags: u32) {
    // We overload the "segments" field to store both count (written by
    // path_count stage) and segment allocation (used by path_tiling and
    // fine).
    let n_segs = tile.segment_count_or_ix;
    let none = n_segs == 0u && crossed_only(tile_ix, draw_flags);
    edges += u32(touches(tile_ix));
    if n_segs != 0u || none {
        var seg_ix = 0u;
        if !none {
            seg_ix = atomicAdd(&bump.segments, n_segs);
            tiles[tile_ix].segment_count_or_ix = ~seg_ix;
        }
        alloc_cmd(4u);
        ptcl[cmd_offset] = CMD_FILL;
        let even_odd = (draw_flags & DRAW_INFO_FLAGS_FILL_RULE_BIT) != 0u;
        let inverse = (draw_flags & DRAW_INFO_FLAGS_INVERSE_BIT) != 0u;
        let size_and_rule = (n_segs << 2u) | (u32(inverse) << 1u) | u32(even_odd);
        let fill = CmdFill(size_and_rule, seg_ix, tile.backdrop);
        ptcl[cmd_offset + 1u] = fill.size_and_rule;
        ptcl[cmd_offset + 2u] = fill.seg_data;
        ptcl[cmd_offset + 3u] = u32(fill.backdrop);
        cmd_offset += 4u;
    } else {
        alloc_cmd(1u);
        ptcl[cmd_offset] = CMD_SOLID;
        cmd_offset += 1u;
    }
}

// Ligma: whether `rgba_color` over all of a tile hides all that's under it
fn hides_tile(tile: Tile, tile_ix: u32, draw_flags: u32, rgba_color: u32) -> bool {
    return rgba_color >= 0xff000000u && !touches(tile_ix) && !covers_none(tile.backdrop, draw_flags) && (config.ablate & 512u) == 0u;
}

// Ligma: takes back out what's drawn in the tile so far, or in the innermost
// layer open in it, as what's drawn next covers all of it
fn forget_hidden(tile_begin: u32, clip_depth: u32) {
    if clip_depth > EMPTY_DEPTHS {
        return;
    }
    var begin = tile_begin;
    if clip_depth == 0u {
        edges = 0u;
        by_samples = false;
    } else {
        begin = layer_begins[clip_depth - 1u];
        edges = layer_edges[clip_depth - 1u] & LAYER_EDGES;
    }
    // Where it began blocks back, all in this one is taken out, and it goes on
    // here, as the block's the tile's already
    var block = tile_begin;
    if cmd_limit >= config.width_in_tiles * config.height_in_tiles * PTCL_INITIAL_ALLOC {
        block = cmd_limit - (PTCL_INCREMENT - PTCL_HEADROOM);
    }
    if begin >= block && begin < cmd_limit {
        cmd_offset = begin + 1u;
    } else {
        ptcl[begin + 1u] = CMD_JUMP;
        ptcl[begin + 2u] = block;
        cmd_offset = block;
    }
}

fn write_color(color: CmdColor) {
    alloc_cmd(2u);
    ptcl[cmd_offset] = CMD_COLOR;
    ptcl[cmd_offset + 1u] = color.rgba_color;
    cmd_offset += 2u;
}

fn write_grad(ty: u32, index: u32, info_offset: u32) {
    alloc_cmd(3u);
    ptcl[cmd_offset] = ty;
    ptcl[cmd_offset + 1u] = index;
    ptcl[cmd_offset + 2u] = info_offset;
    cmd_offset += 3u;
}

fn write_image(info_offset: u32) {
    alloc_cmd(2u);
    ptcl[cmd_offset] = CMD_IMAGE;
    ptcl[cmd_offset + 1u] = info_offset;
    cmd_offset += 2u;
}

fn write_begin_clip(blend: u32) {
    alloc_cmd(1u);
    ptcl[cmd_offset] = select(CMD_BEGIN_CLIP, CMD_BEGIN_CLIP_COPY, blend == BLEND_REPLACE_COPY_TAG);
    cmd_offset += 1u;
}

fn write_end_clip(end_clip: CmdEndClip) {
    alloc_cmd(3u);
    ptcl[cmd_offset] = CMD_END_CLIP;
    ptcl[cmd_offset + 1u] = end_clip.blend;
    ptcl[cmd_offset + 2u] = bitcast<u32>(end_clip.alpha);
    cmd_offset += 3u;
}

fn write_blurred_rounded_rect(color: CmdColor, info_offset: u32) {
    alloc_cmd(3u);
    ptcl[cmd_offset] = CMD_BLUR_RECT;
    ptcl[cmd_offset + 1u] = info_offset;
    ptcl[cmd_offset + 2u] = color.rgba_color;
    cmd_offset += 3u;
}

@compute @workgroup_size(WG_SIZE)
fn main(
    @builtin(local_invocation_id) local_id: vec3<u32>,
    @builtin(workgroup_id) wg_id: vec3<u32>,
) {
    // Exit early if prior stages failed, as we can't run this stage.
    // We need to check only prior stages, as if this stage has failed in another workgroup, 
    // we still want to know this workgroup's memory requirement.   
    if local_id.x == 0u {
        var failed = atomicLoad(&bump.failed) & (STAGE_BINNING | STAGE_TILE_ALLOC | STAGE_FLATTEN);
        if atomicLoad(&bump.seg_counts) > config.seg_counts_size {
            failed |= STAGE_PATH_COUNT;
        }
        // Reuse sh_part_count to hold failed flag, shmem is tight
        sh_part_count[0] = u32(failed);
    }
    let failed = workgroupUniformLoad(&sh_part_count[0]);
    if failed != 0u {
        if wg_id.x == 0u && local_id.x == 0u {
            // propagate PATH_COUNT failure to path_tiling_setup so it doesn't need to bind config
            atomicOr(&bump.failed, failed);
        }
        return;
    }
    let width_in_bins = (config.width_in_tiles + N_TILE_X - 1u) / N_TILE_X;
    let bin_ix = width_in_bins * wg_id.y + wg_id.x;
    let height_in_bins = (config.height_in_tiles + N_TILE_Y - 1u) / N_TILE_Y;
    let aligned_n_bins = (width_in_bins * height_in_bins + N_BIN_BLOCK - 1u) & ~(N_BIN_BLOCK - 1u);
    var n_partitions = (config.n_drawobj + PART_SIZE - 1u) / PART_SIZE;
    // Ligma: from where to where this round goes
    var from_partition = 0u;
    var is_last = true;
    if config.coarse != 0u {
        if local_id.x == 0u {
            sh_from = kept[bin_ix];
        }
        from_partition = workgroupUniformLoad(&sh_from);
        if from_partition >= n_partitions {
            return;
        }
        let till = from_partition + config.coarse;
        is_last = till >= n_partitions;
        n_partitions = min(till, n_partitions);
    }

    // Coordinates of the top left of this bin, in tiles.
    let bin_tile_x = N_TILE_X * wg_id.x;
    let bin_tile_y = N_TILE_Y * wg_id.y;

    // Ligma: of those, the ones drawn, see `config.parts`, a bit each, and
    // the rectangle around them
    var drawn = vec2(~0u);
    var around = vec4(0, 0, i32(N_TILE_X), i32(N_TILE_Y));
    if config.parts[0].x != 0u {
        drawn = vec2(0u);
        around = around.zwxy;
        let bin = vec4(i32(bin_tile_x), i32(bin_tile_y), i32(bin_tile_x), i32(bin_tile_y));
        for (var i = 0u; i < 8u; i += 1u) {
            let part = clamp(vec4<i32>(unpack4xU8(config.parts[i / 4u][i % 4u])) - bin, vec4(0), vec4(8));
            if part.x >= part.z || part.y >= part.w {
                continue;
            }
            around = vec4(min(around.xy, part.xy), max(around.zw, part.zw));
            let row = (1u << u32(part.z)) - (1u << u32(part.x));
            for (var y = u32(part.y); y < u32(part.w); y += 1u) {
                drawn[y / 4u] |= row << (8u * (y % 4u));
            }
        }
        around = vec4(min(around.xy, around.zw), around.zw);
    }

    let tile_x = local_id.x % N_TILE_X;
    let tile_y = local_id.x / N_TILE_X;
    let this_tile_ix = (bin_tile_y + tile_y) * config.width_in_tiles + bin_tile_x + tile_x;
    cmd_offset = this_tile_ix * PTCL_INITIAL_ALLOC;
    cmd_limit = cmd_offset + (PTCL_INITIAL_ALLOC - PTCL_HEADROOM);

    // clip state
    var clip_zero_depth = 0u;
    var clip_depth = 0u;

    var partition_ix = from_partition;
    var rd_ix = 0u;
    var wr_ix = 0u;
    var part_start_ix = 0u;
    var ready_ix = 0u;

    // blend state
    var render_blend_depth = 0u;
    var max_blend_depth = 0u;

    let blend_offset = cmd_offset;
    cmd_offset += 1u;
    let in_target = bin_tile_x + tile_x < config.width_in_tiles && bin_tile_y + tile_y < config.height_in_tiles;
    let kept_at = width_in_bins * height_in_bins + this_tile_ix * KEPT_SIZE;
    if from_partition != 0u && in_target {
        cmd_offset = kept[kept_at];
        cmd_limit = kept[kept_at + 1u];
        clip_zero_depth = kept[kept_at + 2u];
        clip_depth = kept[kept_at + 3u];
        render_blend_depth = kept[kept_at + 4u];
        max_blend_depth = kept[kept_at + 5u];
        edges = kept[kept_at + 6u];
        by_samples = (kept[kept_at + 7u] & 1u) != 0u;
        layers_mix = kept[kept_at + 7u] >> 1u;
        for (var i = 0u; i < min(clip_depth, EMPTY_DEPTHS); i += 1u) {
            layer_begins[i] = kept[kept_at + KEPT_BEGINS + i];
            layer_edges[i] = kept[kept_at + KEPT_EDGES + i];
        }
    }

    while true {
        for (var i = 0u; i < N_SLICE; i += 1u) {
            atomicStore(&sh_bitmaps[i][local_id.x], 0u);
        }

        while true {
            if ready_ix == wr_ix && partition_ix < n_partitions {
                part_start_ix = ready_ix;
                var count = 0u;
                if partition_ix + local_id.x < n_partitions {
                    let in_ix = (partition_ix + local_id.x) * aligned_n_bins + bin_ix;
                    let bin_header = bin_headers[in_ix];
                    count = bin_header.element_count;
                    sh_part_offsets[local_id.x] = bin_header.chunk_offset;
                }
                // prefix sum the element counts
                for (var i = 0u; i < firstTrailingBit(WG_SIZE); i += 1u) {
                    sh_part_count[local_id.x] = count;
                    workgroupBarrier();
                    if local_id.x >= (1u << i) {
                        count += sh_part_count[local_id.x - (1u << i)];
                    }
                    workgroupBarrier();
                }
                sh_part_count[local_id.x] = part_start_ix + count;
                ready_ix = workgroupUniformLoad(&sh_part_count[WG_SIZE - 1u]);
                partition_ix += WG_SIZE;
            }
            // use binary search to find draw object to read
            var ix = rd_ix + local_id.x;
            if ix >= wr_ix && ix < ready_ix {
                var part_ix = 0u;
                for (var i = 0u; i < firstTrailingBit(WG_SIZE); i += 1u) {
                    let probe = part_ix + ((N_TILE / 2u) >> i);
                    if ix >= sh_part_count[probe - 1u] {
                        part_ix = probe;
                    }
                }
                ix -= select(part_start_ix, sh_part_count[part_ix - 1u], part_ix > 0u);
                let offset = config.bin_data_start + sh_part_offsets[part_ix];
                sh_drawobj_ix[local_id.x] = info_bin_data[offset + ix];
            }
            wr_ix = min(rd_ix + N_TILE, ready_ix);
            if wr_ix - rd_ix >= N_TILE || (wr_ix >= ready_ix && partition_ix >= n_partitions) {
                break;
            }
            workgroupBarrier();
        }
        // At this point, sh_drawobj_ix[0.. wr_ix - rd_ix] contains merged binning results.
        var tag = DRAWTAG_NOP;
        var drawobj_ix: u32;
        if local_id.x + rd_ix < wr_ix {
            drawobj_ix = sh_drawobj_ix[local_id.x];
            tag = scene[config.drawtag_base + drawobj_ix];
        }

        var tile_count = 0u;
        // I think this predicate is the same as the last, maybe they can be combined
        if tag != DRAWTAG_NOP {
            let dm = draw_monoids[drawobj_ix];
            let path = paths[dm.path_ix];
            let dd = config.drawdata_base + dm.scene_offset;
            sh_tag[local_id.x] = tag;
            sh_drawdata[local_id.x] = dd;
            sh_first[local_id.x] = scene[dd];
            sh_info[local_id.x] = dm.info_offset;
            sh_flags[local_id.x] = info_bin_data[dm.info_offset];
            let stride = path.bbox.z - path.bbox.x;
            sh_tile_stride[local_id.x] = stride;
            let dx = i32(path.bbox.x) - i32(bin_tile_x);
            let dy = i32(path.bbox.y) - i32(bin_tile_y);
            let x0 = clamp(dx, around.x, around.z);
            let y0 = clamp(dy, around.y, around.w);
            let x1 = clamp(i32(path.bbox.z) - i32(bin_tile_x), around.x, around.z);
            let y1 = clamp(i32(path.bbox.w) - i32(bin_tile_y), around.y, around.w);
            sh_tile_width[local_id.x] = u32(x1 - x0);
            sh_tile_x0y0[local_id.x] = u32(x0) | u32(y0 << 16u);
            tile_count = u32(x1 - x0) * u32(y1 - y0);
            // base relative to bin
            let base = path.tiles - u32(dy * i32(stride) + dx);
            sh_tile_base[local_id.x] = base;
            // TODO: there's a write_tile_alloc here in the source, not sure what it's supposed to do
        }

        // Prefix sum of tile counts. Ligma: within 16 each and then of those,
        // as adding a few more up takes far less than waiting for one another
        // twice for each doubling
        sh_tile_count[local_id.x] = tile_count;
        workgroupBarrier();
        for (var i = local_id.x & ~15u; i < local_id.x; i += 1u) {
            tile_count += sh_tile_count[i];
        }
        if (local_id.x & 15u) == 15u {
            sh_tile_counts[local_id.x / 16u] = tile_count;
        }
        workgroupBarrier();
        for (var i = 0u; i < local_id.x / 16u; i += 1u) {
            tile_count += sh_tile_counts[i];
        }
        sh_tile_count[local_id.x] = tile_count;
        workgroupBarrier();
        let total_tile_count = sh_tile_count[N_TILE - 1u];
        // Parallel iteration over all tiles
        for (var ix = local_id.x; ix < total_tile_count; ix += N_TILE) {
            // Binary search to find draw object which contains this tile
            var el_ix = 0u;
            for (var i = 0u; i < firstTrailingBit(N_TILE); i += 1u) {
                let probe = el_ix + ((N_TILE / 2u) >> i);
                if ix >= sh_tile_count[probe - 1u] {
                    el_ix = probe;
                }
            }
            tag = sh_tag[el_ix];
            let seq_ix = ix - select(0u, sh_tile_count[el_ix - 1u], el_ix > 0u);
            let width = sh_tile_width[el_ix];
            let x0y0 = sh_tile_x0y0[el_ix];
            let x = (x0y0 & 0xffffu) + seq_ix % width;
            let y = (x0y0 >> 16u) + seq_ix / width;
            let at = y * N_TILE_X + x;
            if (drawn[at / 32u] & (1u << (at % 32u))) == 0u {
                continue;
            }
            let tile_ix = sh_tile_base[el_ix] + sh_tile_stride[el_ix] * y + x;
            let tile = read_tile(tile_ix);
            let is_clip = (tag & 1u) != 0u;
            var is_blend = false;
            if is_clip {
                let BLEND_CLIP = (128u << 8u) | 3u;
                is_blend = sh_first[el_ix] != BLEND_CLIP;
            }

            let draw_flags = sh_flags[el_ix];
            let n_segs = tile.segment_count_or_ix;

            // If this draw object represents an even-odd fill and we know that no line segment
            // crosses this tile and then this draw object should not contribute to the tile if its
            // backdrop (i.e. the winding number of its top-left corner) is even.
            let backdrop_clear = covers_none(tile.backdrop, draw_flags);
            let include_tile = n_segs != 0u || (backdrop_clear == is_clip) || is_blend || crossed_only(tile_ix, draw_flags);
            if include_tile {
                let el_slice = el_ix / 32u;
                let el_mask = 1u << (el_ix & 31u);
                atomicOr(&sh_bitmaps[el_slice][at], el_mask);
            }
        }
        workgroupBarrier();
        // At this point bit drawobj % 32 is set in sh_bitmaps[drawobj / 32][y * N_TILE_X + x]
        // if drawobj touches tile (x, y).

        // Write per-tile command list for this tile
        var slice_ix = 0u;
        var bitmap = atomicLoad(&sh_bitmaps[0u][local_id.x]);
        while true {
            if bitmap == 0u {
                slice_ix += 1u;
                // potential optimization: make iteration limit dynamic
                if slice_ix == N_SLICE {
                    break;
                }
                bitmap = atomicLoad(&sh_bitmaps[slice_ix][local_id.x]);
                if bitmap == 0u {
                    continue;
                }
            }

            let el_ix = slice_ix * 32u + firstTrailingBit(bitmap);
            // clear LSB of bitmap, using bit magic
            bitmap &= bitmap - 1u;
            let drawtag = sh_tag[el_ix];
            let dd = sh_drawdata[el_ix];
            let first = sh_first[el_ix];
            let di = sh_info[el_ix];
            let draw_flags = sh_flags[el_ix];
            if clip_zero_depth == 0u {
                let tile_ix = sh_tile_base[el_ix] + sh_tile_stride[el_ix] * tile_y + tile_x;
                let tile = read_tile(tile_ix);
                if (drawtag & 1u) == 0u && crossed_only(tile_ix, draw_flags) && (clip_depth == 0u || clip_depth <= EMPTY_DEPTHS && cmd_offset != layer_begins[clip_depth - 1u] + 1u) {
                    edges += 1u;
                    continue;
                }
                switch drawtag {
                    case DRAWTAG_FILL_COLOR: {
                        let rgba_color = first;
                        if hides_tile(tile, tile_ix, draw_flags, rgba_color) {
                            forget_hidden(blend_offset, clip_depth);
                        }
                        write_path(tile, tile_ix, draw_flags);
                        write_color(CmdColor(rgba_color));
                    }
                    case DRAWTAG_BLURRED_ROUNDED_RECT: {
                        write_path(tile, tile_ix, draw_flags);
                        let rgba_color = first;
                        let info_offset = di + 1u;
                        write_blurred_rounded_rect(CmdColor(rgba_color), info_offset);
                    }
                    case DRAWTAG_FILL_LIN_GRADIENT: {
                        write_path(tile, tile_ix, draw_flags);
                        let index = first;
                        let info_offset = di + 1u;
                        write_grad(CMD_LIN_GRAD, index, info_offset);
                    }
                    case DRAWTAG_FILL_RAD_GRADIENT: {
                        write_path(tile, tile_ix, draw_flags);
                        let index = first;
                        let info_offset = di + 1u;
                        write_grad(CMD_RAD_GRAD, index, info_offset);
                    }
                    case DRAWTAG_FILL_SWEEP_GRADIENT: {
                        write_path(tile, tile_ix, draw_flags);
                        let index = first;
                        let info_offset = di + 1u;
                        write_grad(CMD_SWEEP_GRAD, index, info_offset);
                    }                    
                    case DRAWTAG_FILL_IMAGE: {
                        write_path(tile, tile_ix, draw_flags);
                        write_image(di + 1u);
                    }
                    case DRAWTAG_BEGIN_CLIP: {
                        if tile.segment_count_or_ix == 0u && !crossed_only(tile_ix, draw_flags) && covers_none(tile.backdrop, draw_flags) {
                            clip_zero_depth = clip_depth + 1u;
                        } else {
                            let blend = first & ~BLEND_COVERS;
                            // Ligma: room for all `blend_image` looks at, so
                            // there's no jump in it
                            if (first & BLEND_COVERS) != 0u && uneven(blend) {
                                alloc_cmd(12u);
                            }
                            write_begin_clip(blend);
                            if clip_depth < EMPTY_DEPTHS {
                                let copies = blend == BLEND_REPLACE_COPY_TAG;
                                layer_edges[clip_depth] = edges | select(0u, LAYER_COPIES, copies);
                                layer_begins[clip_depth] = cmd_offset - 1u;
                                layers_mix &= ~(1u << clip_depth);
                            }
                            render_blend_depth += 1u;
                            max_blend_depth = max(max_blend_depth, render_blend_depth);
                        }
                        clip_depth += 1u;
                    }
                    case DRAWTAG_END_CLIP: {
                        clip_depth -= 1u;
                        let blend = first & ~BLEND_COVERS;
                        let alone = (first & BLEND_COVERS) != 0u && clip_depth < EMPTY_DEPTHS && uneven(blend);
                        let copies = clip_depth < EMPTY_DEPTHS && (layer_edges[clip_depth] & LAYER_COPIES) != 0u;
                        let holds = (first & BLEND_COVERS) != 0u && blend == 3u || tile.segment_count_or_ix == 0u && !covers_none(tile.backdrop, draw_flags);
                        let empty = clip_depth < EMPTY_DEPTHS && !copies && layer_begins[clip_depth] + 1u == cmd_offset && leaves_under(blend);
                        if !empty && !goes_over(blend) && clip_depth > 0u && clip_depth <= EMPTY_DEPTHS {
                            layers_mix |= 1u << (clip_depth - 1u);
                        }
                        if empty {
                            cmd_offset = layer_begins[clip_depth];
                        } else if holds && goes_over(blend) && scene[dd + 1u] == 0x3f800000u && clip_depth < EMPTY_DEPTHS && !copies && (layers_mix & (1u << clip_depth)) == 0u && (config.ablate & 8192u) == 0u {
                            // All of it's there and only drawn over, so it's as
                            // well drawn over what's under the layer
                            edges += u32(touches(tile_ix));
                            ptcl[layer_begins[clip_depth]] = CMD_NOTHING;
                        } else if !holds && goes_over(blend) && scene[dd + 1u] == 0x3f800000u && clip_depth < EMPTY_DEPTHS && !copies && draw_within(layer_begins[clip_depth], tile, tile_ix, draw_flags) {
                            // It's done
                        } else if alone && !copies && blend_image(layer_begins[clip_depth], blend, bitcast<f32>(scene[dd + 1u])) {
                            by_samples = by_samples || (layer_edges[clip_depth] & LAYER_EDGES) > 0u;
                        } else {
                            let alpha = bitcast<f32>(scene[dd + 1u]);
                            if blend == BLEND_KEEP_TAG || blend == BLEND_KEEP_COPY_TAG {
                                // A mask's layer is in one that's cut where it
                                // is, so its own edge would only be in the way
                                alloc_cmd(1u);
                                ptcl[cmd_offset] = CMD_SOLID;
                                cmd_offset += 1u;
                            } else if (first & BLEND_COVERS) != 0u && blend == 3u && (config.ablate & 256u) == 0u {
                                // Ligma: nothing's drawn past it, and over
                                // what's under it that leaves it as it is, so
                                // which pixels it covers needn't be worked out
                                edges += u32(touches(tile_ix));
                                alloc_cmd(1u);
                                ptcl[cmd_offset] = CMD_SOLID;
                                cmd_offset += 1u;
                            } else {
                                by_samples = by_samples || blend == LUMINANCE_MASK_TAG || mixes(blend) && (clip_depth >= EMPTY_DEPTHS || (layer_edges[clip_depth] & LAYER_EDGES) > 0u);
                                write_path(tile, tile_ix, draw_flags);
                            }
                            write_end_clip(CmdEndClip(blend, alpha));
                        }
                        render_blend_depth -= 1u;
                    }
                    default: {}
                }
            } else {
                // In "clip zero" state, suppress all drawing
                switch drawtag {
                    case DRAWTAG_BEGIN_CLIP: {
                        clip_depth += 1u;
                    }
                    case DRAWTAG_END_CLIP: {
                        if clip_depth == clip_zero_depth {
                            clip_zero_depth = 0u;
                        }
                        clip_depth -= 1u;
                    }
                    default: {}
                }
            }
        }

        rd_ix += N_TILE;
        if rd_ix >= ready_ix && partition_ix >= n_partitions {
            break;
        }
        workgroupBarrier();
    }
    if !is_last {
        if local_id.x == 0u {
            kept[bin_ix] = n_partitions;
        }
        if in_target {
            kept[kept_at] = cmd_offset;
            kept[kept_at + 1u] = cmd_limit;
            kept[kept_at + 2u] = clip_zero_depth;
            kept[kept_at + 3u] = clip_depth;
            kept[kept_at + 4u] = render_blend_depth;
            kept[kept_at + 5u] = max_blend_depth;
            kept[kept_at + 6u] = edges;
            kept[kept_at + 7u] = u32(by_samples) | (layers_mix << 1u);
            for (var i = 0u; i < min(clip_depth, EMPTY_DEPTHS); i += 1u) {
                kept[kept_at + KEPT_BEGINS + i] = layer_begins[i];
                kept[kept_at + KEPT_EDGES + i] = layer_edges[i];
            }
        }
    } else if in_target {
        ptcl[cmd_offset] = CMD_END;
        var blend_ix = 0u;
        if max_blend_depth > BLEND_STACK_SPLIT {
            let scratch_size = (max_blend_depth - BLEND_STACK_SPLIT) * TILE_WIDTH * TILE_HEIGHT;
            blend_ix = atomicAdd(&bump.blend, scratch_size);
            if blend_ix + scratch_size > config.blend_size {
                atomicOr(&bump.failed, STAGE_COARSE);
            }
        }
        ptcl[blend_offset] = blend_ix | select(0u, 0x80000000u, edges > 1u || by_samples && edges > 0u);
    }
}
