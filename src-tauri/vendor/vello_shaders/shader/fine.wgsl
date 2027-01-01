// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT OR Unlicense

// Fine rasterizer.
//
// To enable multisampled rendering, turn on both the msaa ifdef and one of msaa8
// or msaa16.

struct Tile {
    backdrop: i32,
    segments: u32,
}

#import segment
#import config

@group(0) @binding(0)
var<uniform> config: Config;

@group(0) @binding(1)
var<storage> segments: array<Segment>;

#import blend
#import ptcl

const GRADIENT_WIDTH = 1024;

const IMAGE_QUALITY_LOW = 0u;
const IMAGE_QUALITY_MEDIUM = 1u;
const IMAGE_QUALITY_HIGH = 2u;
// Ligma: high, each texel at least as solid as the image's alpha solid
// white, the rest clear, for silhouettes
const IMAGE_QUALITY_SILHOUETTE = 3u;
// Ligma: high, of texels smoothed into each other, for patterns
const IMAGE_QUALITY_SMOOTHED = 6u;
// Ligma: and with every other row or column of it moved by half of it
const IMAGE_QUALITY_SMOOTHED_ROWS = 4u;
const IMAGE_QUALITY_SMOOTHED_COLUMNS = 5u;

const LUMINANCE_MASK_LAYER = 0x10000u;

// Ligma: `bg` kept by the luminance of `top` as Figma takes it, of the
// premultiplied color, or composed with it by `mode`
fn masked_by(bg: vec4<f32>, top: vec4<f32>, mode: u32) -> vec4<f32> {
    if mode == LUMINANCE_MASK_LAYER {
        return bg * clamp(sqrt(dot(top.rgb * top.rgb, vec3(0.299, 0.587, 0.114))) * top.a, 0.0, 1.0);
    }
    return blend_mix_compose(bg, top, mode);
}

@group(0) @binding(2)
var<storage> ptcl: array<u32>;

@group(0) @binding(3)
var<storage> info: array<u32>;

@group(0) @binding(4)
var<storage, read_write> blend_spill: array<u32>;

@group(0) @binding(5)
var output: texture_storage_2d<rgba8unorm, write>;

@group(0) @binding(6)
var gradients: texture_2d<u32>;

@group(0) @binding(7)
var image_atlas: texture_2d<f32>;

// MSAA-only bindings and utilities
#ifdef msaa

const MASK_LUT_INDEX: u32 = 8;

#ifdef msaa4
// Ligma: 4 samples a pixel where GPUs' standard pattern has them
const MASK_WIDTH = 64u;
const MASK_HEIGHT = 64u;
const SH_SAMPLES_SIZE = 256u;
const SAMPLE_WORDS_PER_PIXEL = 1u;
@group(0) @binding(MASK_LUT_INDEX)
var<storage> mask_lut: array<u32, 1024u>;
#endif

#ifdef msaa8
const MASK_WIDTH = 32u;
const MASK_HEIGHT = 32u;
const SH_SAMPLES_SIZE = 512u;
const SAMPLE_WORDS_PER_PIXEL = 2u;
// This might be better in uniform, but that has 16 byte alignment
@group(0) @binding(MASK_LUT_INDEX)
var<storage> mask_lut: array<u32, 256u>;
#endif

#ifdef msaa16
const MASK_WIDTH = 64u;
const MASK_HEIGHT = 64u;
const SH_SAMPLES_SIZE = 1024u;
const SAMPLE_WORDS_PER_PIXEL = 4u;
// Ligma: which of each pixel's samples the last fill covers, sample s of
// word s / 4 at bit 8 * (s % 4) + 7 - s / 4, as the non-zero rule's count
// leaves them
var<private> ms_mask: array<u32, PIXELS_PER_THREAD>;
const MS_ALL = 0xF0F0F0F0u;
#ifdef apart
// Ligma: a pixel's one color, in `rgba`, till something covers only some of
// its samples. Then it's apart, its bit set in `apart`: up to 4 colors, each
// with the samples it has, which together are all of them, and what's in
// `rgba` for it means nothing. What's drawn blends over each sample it
// covers, as Figma's does, so shapes that meet within a pixel show nothing
// of what's under them, and what's cut twice along the same edge is cut once.
// Only edges are, so it's kept in memory rather than registers, the tile's
// rather than each thread's, as a thread's is cleared before it starts. Those
// of what's under a clip or layer stay where they are, its own after them.
// Masks only use MS_ALL's bits, so each word holds two
const LEVELS = 3u;
var<workgroup> sh_part_mask: array<vec2<u32>, 768>;
var<workgroup> sh_part_color: array<vec4<u32>, 768>;
// From here on it's taken as opaque, as what's 8 bits and scaled may miss 1
const OPAQUE = 0.998;

// Ligma: a GPU only gets to a frame waiting to be shown between dispatches,
// and one tile thousands of shapes fall in took a dispatch tens of
// milliseconds on its own. So past so much work a tile's put down as it is,
// and taken up again by the next dispatch. The low bits of `config.pause` say
// which this is, those above how much work that is
const PAUSE_NEVER = 0u;
// Every tile, from its start
const PAUSE_FIRST = 1u;
// Those put down, by where they are in `paused`
const PAUSE_NEXT = 2u;
// Those still left, to their end
const PAUSE_LAST = 3u;
// Must be kept in sync with vello's render.rs. Tiles past as many are drawn
// to their end at once
const PAUSED_MOST = 64u;
// What a tile's put down as, after which come its threads' own
const PAUSED_THREADS = 256u;
const PAUSED_STACK = 384u;
const PAUSED_MASKS = 896u;
const PAUSED_COLORS = 1664u;
const PAUSED_SIZE = 2432u;
struct Paused {
    count: atomic<u32>,
    // The tile, from 1, and 0 once it's done, the command it's at and how
    // deep in clips and layers that is
    tiles: array<vec4<u32>, PAUSED_MOST>,
    state: array<vec4<u32>>,
}
@group(0) @binding(9)
var<storage, read_write> paused: Paused;
var<workgroup> sh_paused: vec4<u32>;
#endif

// Ligma: the eighth across of each of the top 8 samples, 4 bits each, which
// the bottom 8 have too, see vello_encoding's mask.rs
const COLUMNS16 = 0x62407351u;

// Ligma: the samples at `x` across a pixel or right of it, nudged as
// `rows16` is
fn right16(x: f32) -> u32 {
    let first = u32(clamp(ceil(8.0 * x - 0.5 - MASK_NUDGE), 0.0, 8.0));
    var mask = 0u;
    for (var i = 0u; i < 8u; i++) {
        if ((COLUMNS16 >> (4u * i)) & 0xfu) >= first {
            mask |= 1u << i;
        }
    }
    return mask | (mask << 8u);
}

// The even-odd rule's mask, a bit a sample in order, laid out as the
// non-zero rule's
fn ms_from_ordered(ordered: u32) -> u32 {
    var out = 0u;
    for (var w = 0u; w < 4u; w++) {
        out |= ((((ordered >> (w * 4u)) & 0xfu) * 0x204081u) & 0x1010101u) << (7u - w);
    }
    return out;
}
@group(0) @binding(MASK_LUT_INDEX)
var<storage> mask_lut: array<u32, 2048u>;
#endif

const WG_SIZE = 64u;

// This array contains the winding number of the top left corner of each
// 16 pixel wide row of pixels, relative to the top left corner of the row
// immediately above.
//
// The values are stored packed, as 4 8-bit subwords in a 32 bit word.
// The values are biased signed integers, with 0x80 representing a winding
// number of 0, so that the range of -128 to 127 (inclusive) can be stored
// without carry.
//
// For the even-odd case, the same storage is repurposed, so that a single
// word contains 16 one-bit winding parity values packed to the word.
var<workgroup> sh_winding_y: array<atomic<u32>, 4u>;
// This array contains the winding number of the top left corner of each
// 16 pixel wide row of pixels, relative to the top left corner of the tile.
// It is expanded from sh_winding_y by inclusive prefix sum.
var<workgroup> sh_winding_y_prefix: array<atomic<u32>, 4u>;
// This array contains winding numbers of the top left corner of each
// pixel, relative to the top left corner of the enclosing 16 pixel
// wide row.
//
// During winding number accumulation, it stores a delta (winding number
// relative to the pixel immediately to the left), then expanded using
// prefix sum and reusing the same storage.
//
// The encoding and packing is the same as `sh_winding_y`. For the even-odd
// case, only the first 16 values are used, and each word stores packed
// parity values for one row of pixels.
var<workgroup> sh_winding: array<atomic<u32>, 64u>;
// This array contains winding numbers of multiple sample points within
// a pixel, relative to the winding number of the top left corner of the
// pixel. The encoding and packing is the same as `sh_winding_y`.
var<workgroup> sh_samples: array<atomic<u32>, SH_SAMPLES_SIZE>;

// number of integer cells spanned by interval defined by a, b
fn span(a: f32, b: f32) -> u32 {
    return u32(max(ceil(max(a, b)) - floor(min(a, b)), 1.0));
}

const SEG_SIZE = 5u;

// See cpu_shaders/util.rs for explanation of these.
const ONE_MINUS_ULP: f32 = 0.99999994;
const ROBUST_EPSILON: f32 = 2e-7;

fn ms_nonzero_pixel(segment: Segment, sub_ix: u32, last_pixel: bool) {
    // Coordinates are relative to tile origin
    let xy0_in = segment.point0;
    let xy1_in = segment.point1;
    let is_down = xy1_in.y >= xy0_in.y;
    let xy0 = select(xy1_in, xy0_in, is_down);
    let xy1 = select(xy0_in, xy1_in, is_down);

    // Set up data for line rasterization
    // Note: this is duplicated work if total count exceeds a workgroup.
    // One alternative is to compute it in a separate dispatch.
    let dx = abs(xy1.x - xy0.x);
    let dy = xy1.y - xy0.y;
    let idxdy = 1.0 / (dx + dy);
    var a = dx * idxdy;
    // is_positive_slope is true for \ and | slopes, false for /. For
    // horizontal lines, it follows the original data.
    let is_positive_slope = xy1.x >= xy0.x;
    let x_sign = select(-1.0, 1.0, is_positive_slope);
    let xt0 = floor(xy0.x * x_sign);
    let c = xy0.x * x_sign - xt0;
    let y0i = floor(xy0.y);
    let ytop = y0i + 1.0;
    let b = min((dy * c + dx * (ytop - xy0.y)) * idxdy, ONE_MINUS_ULP);
    let count_x = span(xy0.x, xy1.x) - 1u;
    let count = count_x + span(xy0.y, xy1.y);
    let robust_err = floor(a * (f32(count) - 1.0) + b) - f32(count_x);
    if robust_err != 0.0 {
        a -= ROBUST_EPSILON * sign(robust_err);
    }
    let x0i = i32(xt0 * x_sign + 0.5 * (x_sign - 1.0));
    // Use line equation to plot pixel coordinates

    let cols = f32(count_x);
    let rows = f32(count - 1u) - cols;
    let zf = a * f32(sub_ix) + b;
    let z = line_z(a, b, f32(sub_ix), rows, cols);
    let x = x0i + i32(x_sign * z);
    let y = i32(y0i) + i32(sub_ix) - i32(z);
    // is_delta captures whether the line crosses the top edge of this
    // pixel. If so, then a delta is added to `sh_winding`, followed by
    // a prefix sum, so that a winding number delta is applied to all
    // pixels to the right of this one.
    var is_delta: bool;
    // is_bump captures whether x0 crosses the left edge of this pixel.
    var is_bump = false;
    let zp = line_z(a, b, f32(max(sub_ix, 1u) - 1u), rows, cols);
    if sub_ix == 0u {
        // The first (top-most) pixel in the line. It is considered to be
        // a line crossing when it touches the top of the pixel.
        //
        // Note: horizontal lines aligned to the pixel grid have already
        // been discarded.
        is_delta = y0i == xy0.y;
        // The pixel is counted as a left edge crossing only at the left
        // edge of the tile (and when it is not the top left corner,
        // using logic analogous to tiling).
        is_bump = xy0.x == 0.0 && y0i != xy0.y;
    } else {
        // Pixels other than the first are a crossing at the top or on
        // the side, based on the conservative line rasterization. When
        // positive slope, the crossing is on the left.
        is_delta = z == zp;
        is_bump = is_positive_slope && !is_delta;
    }
    let pix_ix = u32(y) * TILE_WIDTH + u32(x);
    if u32(x) < TILE_WIDTH - 1u && u32(y) < TILE_HEIGHT {
        let delta_pix = pix_ix + 1u;
        if is_delta {
            let delta = select(u32(-1i), 1u, is_down) << ((delta_pix & 3u) << 3u);
            atomicAdd(&sh_winding[delta_pix >> 2u], delta);
        }
    }
    // Apply sample mask
    let mask_block = u32(is_positive_slope) * (MASK_WIDTH * MASK_HEIGHT / 2u);
    let half_height = f32(MASK_HEIGHT / 2u);
    // Ligma: nudged, so a line exactly between two of the table's, as one
    // with a slope of 1 in 4 or through a pixel's middle, always takes the
    // same one, rather than whichever its distance from the tile's corner
    // rounds it to
    let mask_row = floor(min(a * half_height + MASK_NUDGE, half_height - 1.0)) * f32(MASK_WIDTH);
    let mask_col = floor(clamp((zf - z) * f32(MASK_WIDTH) + MASK_NUDGE, 0.0, f32(MASK_WIDTH) - MASK_NUDGE));
    let mask_ix = mask_block + u32(mask_row + mask_col);
#ifdef msaa8
    var mask = mask_lut[mask_ix / 4u] >> ((mask_ix % 4u) * 8u);
    mask &= 0xffu;
    // Intersect with y half-plane masks
    if sub_ix == 0u && !is_bump {
        let mask_shift = u32(round(8.0 * (xy0.y - f32(y))));
        mask &= 0xffu << mask_shift;
    }
    if last_pixel && xy1.x != 0.0 {
        let mask_shift = u32(round(8.0 * (xy1.y - f32(y))));
        mask &= ~(0xffu << mask_shift);
    }
    // Expand an 8 bit mask value to 8 1-bit values, packed 4 to a subword,
    // so that two words are used to represent the result. An efficient
    // technique is carry-less multiplication by 0b10_0000_0100_0000_1000_0001
    // followed by and-masking to extract bit in position 4 * k.
    //
    // See https://en.wikipedia.org/wiki/Carry-less_product
    let mask_a = mask ^ (mask << 7u);
    let mask_b = mask_a ^ (mask_a << 14u);
    let mask0_exp = mask_b & 0x1010101u;
    var mask0_signed = select(mask0_exp, u32(-i32(mask0_exp)), is_down);
    let mask1_exp = (mask_b >> 4u) & 0x1010101u;
    var mask1_signed = select(mask1_exp, u32(-i32(mask1_exp)), is_down);
    if is_bump {
        let bump_delta = select(u32(-0x1010101i), 0x1010101u, is_down);
        mask0_signed += bump_delta;
        mask1_signed += bump_delta;
    }
    atomicAdd(&sh_samples[pix_ix * 2u], mask0_signed);
    atomicAdd(&sh_samples[pix_ix * 2u + 1u], mask1_signed);
#endif
#ifdef msaa4
    var mask = mask_lut[mask_ix / 4u] >> ((mask_ix % 4u) * 8u);
    mask &= 0xfu;
    // Intersect with y half-plane masks
    if sub_ix == 0u && !is_bump {
        let mask_shift = u32(round(4.0 * (xy0.y - f32(y))));
        mask &= 0xfu << mask_shift;
    }
    if last_pixel && xy1.x != 0.0 {
        let mask_shift = u32(round(4.0 * (xy1.y - f32(y))));
        mask &= ~(0xfu << mask_shift);
    }
    // Each of the 4 bits to a byte of its own
    let mask_a = mask ^ (mask << 7u);
    let mask_b = mask_a ^ (mask_a << 14u);
    let mask0_exp = mask_b & 0x1010101u;
    var mask0_signed = select(mask0_exp, u32(-i32(mask0_exp)), is_down);
    if is_bump {
        mask0_signed += select(u32(-0x1010101i), 0x1010101u, is_down);
    }
    atomicAdd(&sh_samples[pix_ix], mask0_signed);
#endif
#ifdef msaa16
    var mask = mask_lut[mask_ix / 2u] >> ((mask_ix % 2u) * 16u);
    mask &= 0xffffu;
    // Ligma: what's level has every sample under it or none of a row's, where
    // the table's flattest still tilt, each the other way: the edges of two
    // shapes that meet there missed a sample between them
    if dy == 0.0 {
        mask = (0xffffu << rows16(xy0.y - f32(y))) & 0xffffu;
        if is_positive_slope {
            mask ^= 0xffffu;
        }
    }
    // Ligma: and what's upright every sample right of it or none of a
    // column's, where the table's steepest still tilt, so its samples half a
    // pixel apart in a column are both on one side of it
    if dx == 0.0 {
        mask = right16(zf - z);
    }
    // Intersect with y half-plane masks
    if sub_ix == 0u && !is_bump {
        let mask_shift = rows16(xy0.y - f32(y));
        mask &= 0xffffu << mask_shift;
    }
    if last_pixel && xy1.x != 0.0 {
        let mask_shift = rows16(xy1.y - f32(y));
        mask &= ~(0xffffu << mask_shift);
    }
    // Similar logic as above, only a 16 bit mask is divided into
    // two 8 bit halves first, then each is expanded as above.
    // Mask is 0bABCD_EFGH_IJKL_MNOP. Expand to 4 32 bit words
    // mask0_exp will be 0b0000_000M_0000_000N_0000_000O_0000_000P
    // mask3_exp will be 0b0000_000A_0000_000B_0000_000C_0000_000D
    let mask0 = mask & 0xffu;
    // mask0_a = 0b0IJK_LMNO_*JKL_MNOP
    let mask0_a = mask0 ^ (mask0 << 7u);
    // mask0_b = 0b000I_JKLM_NO*J_KLMN_O*K_LMNO_*JKL_MNOP
    //                ^    ^    ^    ^   ^    ^    ^    ^
    let mask0_b = mask0_a ^ (mask0_a << 14u);
    let mask0_exp = mask0_b & 0x1010101u;
    var mask0_signed = select(mask0_exp, u32(-i32(mask0_exp)), is_down);
    let mask1_exp = (mask0_b >> 4u) & 0x1010101u;
    var mask1_signed = select(mask1_exp, u32(-i32(mask1_exp)), is_down);
    let mask1 = (mask >> 8u) & 0xffu;
    let mask1_a = mask1 ^ (mask1 << 7u);
    // mask1_a = 0b0ABC_DEFG_*BCD_EFGH
    let mask1_b = mask1_a ^ (mask1_a << 14u);
    // mask1_b = 0b000A_BCDE_FG*B_CDEF_G*C_DEFG_*BCD_EFGH
    let mask2_exp = mask1_b & 0x1010101u;
    var mask2_signed = select(mask2_exp, u32(-i32(mask2_exp)), is_down);
    let mask3_exp = (mask1_b >> 4u) & 0x1010101u;
    var mask3_signed = select(mask3_exp, u32(-i32(mask3_exp)), is_down);
    if is_bump {
        let bump_delta = select(u32(-0x1010101i), 0x1010101u, is_down);
        mask0_signed += bump_delta;
        mask1_signed += bump_delta;
        mask2_signed += bump_delta;
        mask3_signed += bump_delta;
    }
    atomicAdd(&sh_samples[pix_ix * 4u], mask0_signed);
    atomicAdd(&sh_samples[pix_ix * 4u + 1u], mask1_signed);
    atomicAdd(&sh_samples[pix_ix * 4u + 2u], mask2_signed);
    atomicAdd(&sh_samples[pix_ix * 4u + 3u], mask3_signed);
#endif
}

fn ms_evenodd_pixel(segment: Segment, sub_ix: u32, last_pixel: bool) {
    let xy0_in = segment.point0;
    let xy1_in = segment.point1;
    let is_down = xy1_in.y >= xy0_in.y;
    let xy0 = select(xy1_in, xy0_in, is_down);
    let xy1 = select(xy0_in, xy1_in, is_down);

    // Set up data for line rasterization
    // Note: this is duplicated work if total count exceeds a workgroup.
    // One alternative is to compute it in a separate dispatch.
    let dx = abs(xy1.x - xy0.x);
    let dy = xy1.y - xy0.y;
    let idxdy = 1.0 / (dx + dy);
    var a = dx * idxdy;
    let is_positive_slope = xy1.x >= xy0.x;
    let x_sign = select(-1.0, 1.0, is_positive_slope);
    let xt0 = floor(xy0.x * x_sign);
    let c = xy0.x * x_sign - xt0;
    let y0i = floor(xy0.y);
    let ytop = y0i + 1.0;
    let b = min((dy * c + dx * (ytop - xy0.y)) * idxdy, ONE_MINUS_ULP);
    let count_x = span(xy0.x, xy1.x) - 1u;
    let count = count_x + span(xy0.y, xy1.y);
    let robust_err = floor(a * (f32(count) - 1.0) + b) - f32(count_x);
    if robust_err != 0.0 {
        a -= ROBUST_EPSILON * sign(robust_err);
    }
    let x0i = i32(xt0 * x_sign + 0.5 * (x_sign - 1.0));
    // Use line equation to plot pixel coordinates

    let cols = f32(count_x);
    let rows = f32(count - 1u) - cols;
    let zf = a * f32(sub_ix) + b;
    let z = line_z(a, b, f32(sub_ix), rows, cols);
    let x = x0i + i32(x_sign * z);
    let y = i32(y0i) + i32(sub_ix) - i32(z);
    var is_delta: bool;
    // See comments in nonzero case.
    var is_bump = false;
    let zp = line_z(a, b, f32(max(sub_ix, 1u) - 1u), rows, cols);
    if sub_ix == 0u {
        is_delta = y0i == xy0.y;
        // Ligma: not at the pixel's corner either, as in the nonzero case, where
        // the row's told of it already and the pixel came out the other way round
        is_bump = xy0.x == 0.0 && y0i != xy0.y;
    } else {
        is_delta = z == zp;
        is_bump = is_positive_slope && !is_delta;
    }
    if u32(x) < TILE_WIDTH - 1u && u32(y) < TILE_HEIGHT {
        if is_delta {
            atomicXor(&sh_winding[y], 2u << u32(x));
        }
    }
    // Apply sample mask
    let mask_block = u32(is_positive_slope) * (MASK_WIDTH * MASK_HEIGHT / 2u);
    let half_height = f32(MASK_HEIGHT / 2u);
    // Ligma: nudged, so a line exactly between two of the table's, as one
    // with a slope of 1 in 4 or through a pixel's middle, always takes the
    // same one, rather than whichever its distance from the tile's corner
    // rounds it to
    let mask_row = floor(min(a * half_height + MASK_NUDGE, half_height - 1.0)) * f32(MASK_WIDTH);
    let mask_col = floor(clamp((zf - z) * f32(MASK_WIDTH) + MASK_NUDGE, 0.0, f32(MASK_WIDTH) - MASK_NUDGE));
    let mask_ix = mask_block + u32(mask_row + mask_col);
    let pix_ix = u32(y) * TILE_WIDTH + u32(x);
#ifdef msaa8
    var mask = mask_lut[mask_ix / 4u] >> ((mask_ix % 4u) * 8u);
    mask &= 0xffu;
    // Intersect with y half-plane masks
    if sub_ix == 0u && !is_bump {
        let mask_shift = u32(round(8.0 * (xy0.y - f32(y))));
        mask &= 0xffu << mask_shift;
    }
    if last_pixel && xy1.x != 0.0 {
        let mask_shift = u32(round(8.0 * (xy1.y - f32(y))));
        mask &= ~(0xffu << mask_shift);
    }
    if is_bump {
        mask ^= 0xffu;
    }
    atomicXor(&sh_samples[pix_ix], mask);
#endif
#ifdef msaa4
    var mask = mask_lut[mask_ix / 4u] >> ((mask_ix % 4u) * 8u);
    mask &= 0xfu;
    if sub_ix == 0u && !is_bump {
        let mask_shift = u32(round(4.0 * (xy0.y - f32(y))));
        mask &= 0xfu << mask_shift;
    }
    if last_pixel && xy1.x != 0.0 {
        let mask_shift = u32(round(4.0 * (xy1.y - f32(y))));
        mask &= ~(0xfu << mask_shift);
    }
    if is_bump {
        mask ^= 0xfu;
    }
    atomicXor(&sh_samples[pix_ix], mask);
#endif
#ifdef msaa16
    var mask = mask_lut[mask_ix / 2u] >> ((mask_ix % 2u) * 16u);
    mask &= 0xffffu;
    // Ligma: what's level has every sample under it or none of a row's, where
    // the table's flattest still tilt, each the other way: the edges of two
    // shapes that meet there missed a sample between them
    if dy == 0.0 {
        mask = (0xffffu << rows16(xy0.y - f32(y))) & 0xffffu;
        if is_positive_slope {
            mask ^= 0xffffu;
        }
    }
    // Ligma: and what's upright every sample right of it or none of a
    // column's, where the table's steepest still tilt, so its samples half a
    // pixel apart in a column are both on one side of it
    if dx == 0.0 {
        mask = right16(zf - z);
    }
    // Intersect with y half-plane masks
    if sub_ix == 0u && !is_bump {
        let mask_shift = rows16(xy0.y - f32(y));
        mask &= 0xffffu << mask_shift;
    }
    if last_pixel && xy1.x != 0.0 {
        let mask_shift = rows16(xy1.y - f32(y));
        mask &= ~(0xffffu << mask_shift);
    }
    if is_bump {
        mask ^= 0xffffu;
    }
    atomicXor(&sh_samples[pix_ix], mask);
#endif
}

// Multisampled path rendering algorithm.
//
// FIXME: This could return an array when https://github.com/gfx-rs/naga/issues/1930 is fixed.
//
// Generally, this algorithm works in an accumulation phase followed by a
// resolving phase, with arrays in workgroup shared memory accumulating
// winding number deltas as the results of edge crossings detected in the
// path segments. Accumulation is in two stages: first a counting stage
// which computes the number of pixels touched by each line segment (with
// each thread processing one line segment), then a stage in which the
// deltas are bumped. Separating these two is a partition-wide prefix sum
// and a binary search to assign the work to threads in a load-balanced
// manner.
//
// The resolving phase is also two stages: prefix sums in both x and y
// directions, then counting nonzero winding numbers for all samples within
// all pixels in the tile.
//
// A great deal of SIMD within a register (SWAR) logic is used, as there
// are a great many winding numbers to be computed. The interested reader
// is invited to study the even-odd case first, as there only one bit is
// needed to represent a winding number parity, thus there is a lot less
// bit shifting, and less shuffling altogether.
fn fill_path_ms(fill: CmdFill, local_id: vec2<u32>, result: ptr<function, array<f32, PIXELS_PER_THREAD>>) {
    let even_odd = (fill.size_and_rule & 1u) != 0u;
    // This isn't a divergent branch because the fill parameters are workgroup uniform,
    // provably so because the ptcl buffer is bound read-only.
    if even_odd {
        fill_path_ms_evenodd(fill, local_id, result);
        return;
    }
    let n_segs = fill.size_and_rule >> 2u;
    let th_ix = local_id.y * (TILE_WIDTH / PIXELS_PER_THREAD) + local_id.x;
    // Initialize winding number arrays to a winding number of 0, which is 0x80 in an
    // 8 bit biased signed integer encoding.
    if th_ix < 64u {
        if th_ix < 4u {
            atomicStore(&sh_winding_y[th_ix], 0x80808080u);
        }
        atomicStore(&sh_winding[th_ix], 0x80808080u);
    }
    let sample_count = PIXELS_PER_THREAD * SAMPLE_WORDS_PER_PIXEL;
    for (var i = 0u; i < sample_count; i++) {
        atomicStore(&sh_samples[th_ix * sample_count + i], 0x80808080u);
    }
    workgroupBarrier();
    // Ligma: segments shared out with no waiting on other threads, as each wait
    // takes longer than what's a shape's in a tile: with few, several threads
    // each take every so many of one's pixels, with many, each thread takes
    // every so many segments. The same masks add up in another order, to the
    // same
    let share = max(WG_SIZE / max(n_segs, 1u), 1u);
    let part = th_ix % share;
    for (var seg_ix = th_ix / share; seg_ix < n_segs; seg_ix += WG_SIZE) {
        let segment = segments[fill.seg_data + seg_ix];
        // Coordinates are relative to tile origin
        let xy0 = segment.point0;
        let xy1 = segment.point1;
        if part == 0u {
            var y_edge_f = f32(TILE_HEIGHT);
            var delta = select(-1, 1, xy1.x <= xy0.x);
            if xy0.x == 0.0 {
                y_edge_f = xy0.y;
            } else if xy1.x == 0.0 {
                y_edge_f = xy1.y;
            }
            let y_edge = u32(ceil(y_edge_f));
            if y_edge < TILE_HEIGHT {
                atomicAdd(&sh_winding_y[y_edge >> 2u], u32(delta) << ((y_edge & 3u) << 3u));
            }
        }
        // discard horizontal lines aligned to pixel grid
        if !(xy0.y == xy1.y && xy0.y == floor(xy0.y)) {
            let count = span(xy0.x, xy1.x) + span(xy0.y, xy1.y) - 1u;
            for (var sub_ix = part; sub_ix < count; sub_ix += share) {
                ms_nonzero_pixel(segment, sub_ix, sub_ix + 1u == count);
            }
        }
    }
    workgroupBarrier();
    var area: array<f32, PIXELS_PER_THREAD>;
    let major = (th_ix * PIXELS_PER_THREAD) >> 2u;
    var packed_w = atomicLoad(&sh_winding[major]);
    // Compute prefix sums of both `sh_winding` and `sh_winding_y`. Both
    // use the same technique. First, a per-word prefix sum is computed
    // of the 4 subwords within each word. The last subword is the sum
    // (reduction) of that group of 4 values, and is stored to shared
    // memory for broadcast to other threads. Then each thread computes
    // the prefix by adding the preceding reduced values.
    //
    // Addition of 2 biased signed values is accomplished by adding the
    // values, then subtracting the bias.
    packed_w += (packed_w - 0x808080u) << 8u;
    packed_w += (packed_w - 0x8080u) << 16u;
    var packed_y = atomicLoad(&sh_winding_y[local_id.y >> 2u]);
    packed_y += (packed_y - 0x808080u) << 8u;
    packed_y += (packed_y - 0x8080u) << 16u;
    var wind_y = (packed_y >> ((local_id.y & 3u) << 3u)) - 0x80u;
    if (local_id.y & 3u) == 3u && local_id.x == 0u {
        let prefix_y = wind_y;
        atomicStore(&sh_winding_y_prefix[local_id.y >> 2u], prefix_y);
    }
    let prefix_x = ((packed_w >> 24u) - 0x80u) * 0x1010101u;
    // reuse sh_winding to store prefix as well
    atomicStore(&sh_winding[major], prefix_x);
    workgroupBarrier();
    for (var i = (major & ~3u); i < major; i++) {
        packed_w += atomicLoad(&sh_winding[i]);
    }
    // packed_w now contains the winding numbers for a slice of 4 pixels,
    // each relative to the top left of the row.
    for (var i = 0u; i < (local_id.y >> 2u); i++) {
        wind_y += atomicLoad(&sh_winding_y_prefix[i]);
    }
    // wind_y now contains the winding number of the top left of the row of
    // pixels relative to the top left of the tile. Note that this is actually
    // a signed quantity stored without bias.

    // The winding number of a sample point is the sum of four levels of
    // hierarchy:
    // * The winding number of the top left of the tile (backdrop)
    // * The winding number of the pixel row relative to tile (wind_y)
    // * The winding number of the pixel relative to row (packed_w)
    // * The winding number of the sample relative to pixel (sh_samples)
    //
    // Conceptually, we want to compute each of these total winding numbers
    // for each sample within a pixel, then count the number that are non-zero.
    // However, we apply a shortcut, partly to make the computation more
    // efficient, and partly to avoid overflow of intermediate results.
    //
    // Here's the technique that's used. The `expected_zero` value contains
    // the *negation* of the sum of the first three levels of the hierarchy.
    // Thus, `sample - expected` is zero when the sum of all levels in the
    // hierarchy is zero, and this is true when `sample = expected`. We
    // compute this using SWAR techniques as follows: we compute the xor of
    // all bits of `expected` (repeated to all subwords) against the packed
    // samples, then the or-reduction of the bits within each subword. This
    // value is 1 when the values are unequal, thus the sum is nonzero, and
    // 0 when the sum is zero. These bits are then masked and counted.

    for (var i = 0u; i < PIXELS_PER_THREAD; i++) {
        let pix_ix = th_ix * PIXELS_PER_THREAD + i;
        let minor = i; // assumes PIXELS_PER_THREAD == 4
        let expected_zero = (((packed_w >> (minor * 8u)) + wind_y) & 0xffu) - u32(fill.backdrop);
        // When the expected_zero value exceeds the range of what can be stored
        // in a (biased) signed integer, then there is no sample value that can
        // be equal to the expected value, thus all resulting bits are 1.
        if expected_zero >= 256u {
            area[i] = 1.0;
#ifdef msaa16
            ms_mask[i] = MS_ALL;
#endif
        } else {
#ifdef msaa8
            let samples0 = atomicLoad(&sh_samples[pix_ix * 2u]);
            let samples1 = atomicLoad(&sh_samples[pix_ix * 2u + 1u]);
            let xored0 = (expected_zero * 0x1010101u) ^ samples0;
            let xored0_2 = xored0 | (xored0 * 2u);
            let xored1 = (expected_zero * 0x1010101u) ^ samples1;
            let xored1_2 = xored1 | (xored1 >> 1u);
            // xored2 contains 2-reductions from each word, interleaved
            let xored2 = (xored0_2 & 0xAAAAAAAAu) | (xored1_2 & 0x55555555u);
            // bits 4 * k + 2 and 4 * k + 3 contain 4-reductions
            let xored4 = xored2 | (xored2 * 4u);
            // bits 8 * k + 6 and 8 * k + 7 contain 8-reductions
            let xored8 = xored4 | (xored4 * 16u);
            area[i] = f32(countOneBits(xored8 & 0xC0C0C0C0u)) * 0.125;
#endif
#ifdef msaa4
            let samples0 = atomicLoad(&sh_samples[pix_ix]);
            let xored0 = (expected_zero * 0x1010101u) ^ samples0;
            let xored2 = xored0 | (xored0 * 2u);
            let xored4 = xored2 | (xored2 * 4u);
            // bits 8 * k + 7 contain 8-reductions
            let xored8 = xored4 | (xored4 * 16u);
            area[i] = f32(countOneBits(xored8 & 0x80808080u)) * 0.25;
#endif
#ifdef msaa16
            let samples0 = atomicLoad(&sh_samples[pix_ix * 4u]);
            let samples1 = atomicLoad(&sh_samples[pix_ix * 4u + 1u]);
            let samples2 = atomicLoad(&sh_samples[pix_ix * 4u + 2u]);
            let samples3 = atomicLoad(&sh_samples[pix_ix * 4u + 3u]);
            let xored0 = (expected_zero * 0x1010101u) ^ samples0;
            let xored0_2 = xored0 | (xored0 * 2u);
            let xored1 = (expected_zero * 0x1010101u) ^ samples1;
            let xored1_2 = xored1 | (xored1 >> 1u);
            // xored01 contains 2-reductions from words 0 and 1, interleaved
            let xored01 = (xored0_2 & 0xAAAAAAAAu) | (xored1_2 & 0x55555555u);
            // bits 4 * k + 2 and 4 * k + 3 contain 4-reductions
            let xored01_4 = xored01 | (xored01 * 4u);
            let xored2 = (expected_zero * 0x1010101u) ^ samples2;
            let xored2_2 = xored2 | (xored2 * 2u);
            let xored3 = (expected_zero * 0x1010101u) ^ samples3;
            let xored3_2 = xored3 | (xored3 >> 1u);
            // xored23 contains 2-reductions from words 2 and 3, interleaved
            let xored23 = (xored2_2 & 0xAAAAAAAAu) | (xored3_2 & 0x55555555u);
            // bits 4 * k and 4 * k + 1 contain 4-reductions
            let xored23_4 = xored23 | (xored23 >> 2u);
            // each bit is a 4-reduction, with values from all 4 words
            let xored4 = (xored01_4 & 0xCCCCCCCCu) | (xored23_4 & 0x33333333u);
            // bits 8 * k + {4, 5, 6, 7} contain 8-reductions
            let xored8 = xored4 | (xored4 * 16u);
            area[i] = f32(countOneBits(xored8 & 0xF0F0F0F0u)) * 0.0625;
            ms_mask[i] = xored8 & MS_ALL;
#endif
        }
    }
    *result = area;
}

// Path rendering specialized to the even-odd rule.
//
// This proceeds very much the same as `fill_path_ms`, but is simpler because
// all winding numbers can be represented in one bit. Formally, addition is
// modulo 2, or, equivalently, winding numbers are elements of GF(2). One
// simplification is that we don't need to track the direction of crossings,
// as both have the same effect on winding number.
//
// TODO: factor some logic out to reduce code duplication.
fn fill_path_ms_evenodd(fill: CmdFill, local_id: vec2<u32>, result: ptr<function, array<f32, PIXELS_PER_THREAD>>) {
    let n_segs = fill.size_and_rule >> 2u;
    let th_ix = local_id.y * (TILE_WIDTH / PIXELS_PER_THREAD) + local_id.x;
    if th_ix < TILE_HEIGHT {
        if th_ix == 0u {
            atomicStore(&sh_winding_y[th_ix], 0u);
        }
        atomicStore(&sh_winding[th_ix], 0u);
    }
    let sample_count = PIXELS_PER_THREAD;
    for (var i = 0u; i < sample_count; i++) {
        atomicStore(&sh_samples[th_ix * sample_count + i], 0u);
    }
    workgroupBarrier();
    // Ligma: segments shared out with no waiting on other threads, as each wait
    // takes longer than what's a shape's in a tile: with few, several threads
    // each take every so many of one's pixels, with many, each thread takes
    // every so many segments. The same masks add up in another order, to the
    // same
    let share = max(WG_SIZE / max(n_segs, 1u), 1u);
    let part = th_ix % share;
    for (var seg_ix = th_ix / share; seg_ix < n_segs; seg_ix += WG_SIZE) {
        let segment = segments[fill.seg_data + seg_ix];
        // Coordinates are relative to tile origin
        let xy0 = segment.point0;
        let xy1 = segment.point1;
        if part == 0u {
            var y_edge_f = f32(TILE_HEIGHT);
            if xy0.x == 0.0 {
                y_edge_f = xy0.y;
            } else if xy1.x == 0.0 {
                y_edge_f = xy1.y;
            }
            let y_edge = u32(ceil(y_edge_f));
            if y_edge < TILE_HEIGHT {
                atomicXor(&sh_winding_y[0], 1u << y_edge);
            }
        }
        // discard horizontal lines aligned to pixel grid
        if !(xy0.y == xy1.y && xy0.y == floor(xy0.y)) {
            let count = span(xy0.x, xy1.x) + span(xy0.y, xy1.y) - 1u;
            for (var sub_ix = part; sub_ix < count; sub_ix += share) {
                ms_evenodd_pixel(segment, sub_ix, sub_ix + 1u == count);
            }
        }
    }
    workgroupBarrier();
    var area: array<f32, PIXELS_PER_THREAD>;
    var scan_x = atomicLoad(&sh_winding[local_id.y]);
    // prefix sum over GF(2) is equivalent to carry-less multiplication
    // by 0xFFFF
    scan_x ^= scan_x << 1u;
    scan_x ^= scan_x << 2u;
    scan_x ^= scan_x << 4u;
    scan_x ^= scan_x << 8u;
    // scan_x contains the winding number parity for all pixels in the row
    var scan_y = atomicLoad(&sh_winding_y[0]);
    scan_y ^= scan_y << 1u;
    scan_y ^= scan_y << 2u;
    scan_y ^= scan_y << 4u;
    scan_y ^= scan_y << 8u;
    // winding number parity for the row of pixels is in the LSB of row_parity
    let row_parity = (scan_y >> local_id.y) ^ u32(fill.backdrop);

    for (var i = 0u; i < PIXELS_PER_THREAD; i++) {
        let pix_ix = th_ix * PIXELS_PER_THREAD + i;
        let samples = atomicLoad(&sh_samples[pix_ix]);
        let pix_parity = row_parity ^ (scan_x >> (pix_ix % TILE_WIDTH));
        // The LSB of pix_parity contains the sum of the first three levels
        // of the hierarchy, thus the absolute winding number of the top left
        // of the pixel.
        let pix_mask = u32(-i32(pix_parity & 1u));
        // pix_mask is pix_party broadcast to all bits in the word.
#ifdef msaa8
        area[i] = f32(countOneBits((samples ^ pix_mask) & 0xffu)) * 0.125;
#endif
#ifdef msaa4
        area[i] = f32(countOneBits((samples ^ pix_mask) & 0xfu)) * 0.25;
#endif
#ifdef msaa16
        area[i] = f32(countOneBits((samples ^ pix_mask) & 0xffffu)) * 0.0625;
        ms_mask[i] = ms_from_ordered((samples ^ pix_mask) & 0xffffu);
#endif
    }
    *result = area;
}
#endif // msaa

// Error function approximation.
//
// https://raphlinus.github.io/graphics/2020/04/21/blurred-rounded-rects.html
fn erf7(x: f32) -> f32 {
    // Clamp to prevent overflow.
    // Intermediate steps calculate pow(x, 14).
    let y = clamp(x * 1.1283791671, -100.0, 100.0);
    let yy = y * y;
    let z = y + (0.24295 + (0.03395 + 0.0104 * yy) * yy) * (y * yy);
    return z / sqrt(1.0 + z * z);
}

fn hypot(a: f32, b: f32) -> f32 {
    return sqrt(a * a + b * b);
}

// Ligma: the words of a command, with room for the longest
fn read_words(cmd_ix: u32) -> vec4<u32> {
    return vec4(ptcl[cmd_ix], ptcl[cmd_ix + 1u], ptcl[cmd_ix + 2u], ptcl[cmd_ix + 3u]);
}

fn read_fill(words: vec4<u32>) -> CmdFill {
    let size_and_rule = words.y;
    let seg_data = words.z;
    let backdrop = i32(words.w);
    return CmdFill(size_and_rule, seg_data, backdrop);
}

fn read_color(words: vec4<u32>) -> CmdColor {
    let rgba_color = words.y;
    return CmdColor(rgba_color);
}

fn read_blur_rect(words: vec4<u32>) -> CmdBlurRect {
    let info_offset = words.y;
    let rgba_color = words.z;

    let m0 = bitcast<f32>(info[info_offset]);
    let m1 = bitcast<f32>(info[info_offset + 1u]);
    let m2 = bitcast<f32>(info[info_offset + 2u]);
    let m3 = bitcast<f32>(info[info_offset + 3u]);
    let matrx = vec4(m0, m1, m2, m3);
    let xlat = vec2(bitcast<f32>(info[info_offset + 4u]), bitcast<f32>(info[info_offset + 5u]));
    let width = bitcast<f32>(info[info_offset + 6u]);
    let height = bitcast<f32>(info[info_offset + 7u]);
    let radius = bitcast<f32>(info[info_offset + 8u]);
    let std_dev = bitcast<f32>(info[info_offset + 9u]);

    return CmdBlurRect(rgba_color, matrx, xlat, width, height, radius, std_dev);
}

fn read_lin_grad(words: vec4<u32>) -> CmdLinGrad {
    let index_mode = words.y;
    let index = index_mode >> 2u;
    let extend_mode = index_mode & 0x3u;
    let info_offset = words.z;
    let line_x = bitcast<f32>(info[info_offset]);
    let line_y = bitcast<f32>(info[info_offset + 1u]);
    let line_c = bitcast<f32>(info[info_offset + 2u]);
    let start = vec2(bitcast<f32>(info[info_offset + 3u]), bitcast<f32>(info[info_offset + 4u]));
    return CmdLinGrad(index, extend_mode, line_x, line_y, line_c, start);
}

fn read_rad_grad(words: vec4<u32>) -> CmdRadGrad {
    let index_mode = words.y;
    let index = index_mode >> 2u;
    let extend_mode = index_mode & 0x3u;
    let info_offset = words.z;
    let m0 = bitcast<f32>(info[info_offset]);
    let m1 = bitcast<f32>(info[info_offset + 1u]);
    let m2 = bitcast<f32>(info[info_offset + 2u]);
    let m3 = bitcast<f32>(info[info_offset + 3u]);
    let matrx = vec4(m0, m1, m2, m3);
    let xlat = vec2(bitcast<f32>(info[info_offset + 4u]), bitcast<f32>(info[info_offset + 5u]));
    let focal_x = bitcast<f32>(info[info_offset + 6u]);
    let radius = bitcast<f32>(info[info_offset + 7u]);
    let flags_kind = info[info_offset + 8u];
    let flags = flags_kind >> 3u;
    let kind = flags_kind & 0x7u;
    return CmdRadGrad(index, extend_mode, matrx, xlat, focal_x, radius, kind, flags);
}

fn read_sweep_grad(words: vec4<u32>) -> CmdSweepGrad {
    let index_mode = words.y;
    let index = index_mode >> 2u;
    let extend_mode = index_mode & 0x3u;
    let info_offset = words.z;
    let m0 = bitcast<f32>(info[info_offset]);
    let m1 = bitcast<f32>(info[info_offset + 1u]);
    let m2 = bitcast<f32>(info[info_offset + 2u]);
    let m3 = bitcast<f32>(info[info_offset + 3u]);
    let matrx = vec4(m0, m1, m2, m3);
    let xlat = vec2(bitcast<f32>(info[info_offset + 4u]), bitcast<f32>(info[info_offset + 5u]));
    let t0 = bitcast<f32>(info[info_offset + 6u]);
    let t1 = bitcast<f32>(info[info_offset + 7u]);
    return CmdSweepGrad(index, extend_mode, matrx, xlat, t0, t1);
}

fn read_image(words: vec4<u32>) -> CmdImage {
    let info_offset = words.y;
    let m0 = bitcast<f32>(info[info_offset]);
    let m1 = bitcast<f32>(info[info_offset + 1u]);
    let m2 = bitcast<f32>(info[info_offset + 2u]);
    let m3 = bitcast<f32>(info[info_offset + 3u]);
    var matrx = vec4(m0, m1, m2, m3);
    var xlat = vec2(bitcast<f32>(info[info_offset + 4u]), bitcast<f32>(info[info_offset + 5u]));
    let xy = info[info_offset + 6u];
    let width_height = info[info_offset + 7u];
    let sample_alpha = info[info_offset + 8u];
    let alpha = f32(sample_alpha & 0xFFu) / 255.0;
    let format = (sample_alpha >> 15u) & 0x1u;
    let alpha_type = (sample_alpha >> 14u) & 0x1u;
    // Ligma: a bit past them tells what's smoothed
    let quality = ((sample_alpha >> 12u) & 0x3u) | ((sample_alpha >> 15u) & 0x4u);
    let x_extend = (sample_alpha >> 10u) & 0x3u;
    let y_extend = (sample_alpha >> 8u) & 0x3u;
    // The following are not intended to be bitcasts
    let x = f32(xy >> 16u);
    let y = f32(xy & 0xffffu);
    let width = f32(width_height >> 16u);
    let height = f32(width_height & 0xffffu);
    // Ligma: placed from 0 to 1 across the image, so any of its mipmap
    // levels is drawn by the same transform
    if ((sample_alpha >> 16u) & 0x1u) != 0u {
        let size = vec2(width, height);
        matrx = matrx * vec4(size, size);
        xlat = xlat * size;
    }
    // Ligma: two of 7 bits past those, in 128ths of a texel
    let gap = vec2<f32>(vec2<i32>(vec2(sample_alpha << 7u, sample_alpha)) >> vec2(25u)) / 128.0;
    return CmdImage(matrx, xlat, vec2(x, y), vec2(width, height), gap, format, x_extend, y_extend, quality, alpha, alpha_type);
}

fn read_end_clip(words: vec4<u32>) -> CmdEndClip {
    let blend = words.y;
    let alpha = bitcast<f32>(words.z);
    return CmdEndClip(blend, alpha);
}

const PIXEL_FORMAT_RGBA: u32 = 0u;
const PIXEL_FORMAT_BGRA: u32 = 1u;
// Normalises subpixel order loaded from an image, based on the image's format.
fn pixel_format(pixel: vec4f, format: u32) -> vec4f {
    switch format {
        case PIXEL_FORMAT_BGRA: {
            // The conversion from RGBA to BGRA is its own inverse.
            return pixel.bgra;
        }
        case PIXEL_FORMAT_RGBA, default: {
            return pixel;
        }
    }
}

const ALPHA: u32 = 0u;
const PREMULTIPLIED_ALPHA: u32 = 1u;
// Premultiplies alpha if not already
fn maybe_premul_alpha(pixel: vec4f, alpha_type: u32) -> vec4f {
    switch alpha_type {
        case PREMULTIPLIED_ALPHA: {
            return pixel;
        }
        case ALPHA, default: {
            return premul_alpha(pixel);
        }
    }
}

const EXTEND_PAD: u32 = 0u;
const EXTEND_REPEAT: u32 = 1u;
const EXTEND_REFLECT: u32 = 2u;
// Ligma: how far around `p` is, from 0 to 1, as Skia works it out, see
// <https://github.com/google/skia/blob/30bba741989865c157c7a997a0caebe94921276b/src/opts/SkRasterPipeline_opts.h#L5859>
fn turned(p: vec2<f32>) -> f32 {
    let a = abs(p);
    let slope = min(a.x, a.y) / max(a.x, a.y);
    let s = slope * slope;
    // A polynomial of the 7th degree near atan, generated with
    // P1 = fpminimax((1/(2*Pi))*atan(x),[|1,3,5,7|],[|24...|],[2^(-40),1],relative);
    var phi = slope * (0.15912117063999176025390625f + s * (-5.185396969318389892578125e-2f + s * (2.476101927459239959716796875e-2f + s * (-7.0547382347285747528076171875e-3f))));
    phi = select(phi, 1.0 / 4.0 - phi, a.x < a.y);
    phi = select(phi, 1.0 / 2.0 - phi, p.x < 0.0);
    phi = select(phi, 1.0 - phi, p.y < 0.0);
    // Not a number in the very middle
    return select(phi, 0.0, phi != phi);
}

fn extend_mode_normalized(t: f32, mode: u32) -> f32 {
    switch mode {
        case EXTEND_PAD: {
            return clamp(t, 0.0, 1.0);
        }
        case EXTEND_REPEAT: {
            return fract(t);
        }
        case EXTEND_REFLECT, default: {
            return abs(t - 2.0 * round(0.5 * t));
        }
    }
}

// Ligma: a gradient's color at a pixel, moved up or down by up to 0.6 of an
// 8 bit step, from pixel to pixel as if at random, as much as Figma's are
// moved, so they don't show bands. Its alpha's left as it is, as Figma's is
// where it's seen, and its color's kept within it. Which way a pixel's
// moved is by where it is from `anchor`, a place of the gradient's own, so
// it's the same wherever the gradient's drawn, in one texture or many, and
// moves with it
fn dithered(c: vec4<f32>, p: vec2<f32>, anchor: vec2<f32>) -> vec4<f32> {
    if c.a <= 0.0 {
        return c;
    }
    let cell = bitcast<vec2<u32>>(vec2<i32>(floor(p - anchor)));
    var h = (cell.x * 0x8da6b343u) ^ (cell.y * 0xd8163841u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    let n = (f32(h >> 8u) / 8388608.0 - 1.0) * (0.6 / 255.0);
    let rgb = vec3(c.a) - abs(vec3(c.a) - abs(c.rgb + n));
    return vec4(clamp(rgb, vec3(0.0), vec3(c.a)), c.a);
}

// Ligma: a ramp's color where it's at `t`, as Figma reads it: smoothed between
// samples, each in the middle of its part of the ramp. Each channel's the high
// 14 bits of its 16
fn ramp_at(row: i32, t: f32) -> vec4<f32> {
    let at = clamp(t * f32(GRADIENT_WIDTH) - 0.5, 0.0, f32(GRADIENT_WIDTH - 1));
    let i = i32(at);
    let before = vec4<f32>(textureLoad(gradients, vec2(i, row), 0) >> vec4(2u));
    let after = vec4<f32>(textureLoad(gradients, vec2(min(i + 1, GRADIENT_WIDTH - 1), row), 0) >> vec4(2u));
    return (before + (after - before) * (at - f32(i))) / 16383.0;
}

// Ligma: the sum of `ramp_at` at 4 places, whose loads are in flight together
fn ramp_sum(row: i32, t: vec4<f32>) -> vec4<f32> {
    let last = GRADIENT_WIDTH - 1;
    let at = clamp(t * f32(GRADIENT_WIDTH) - 0.5, vec4(0.0), vec4(f32(last)));
    let i = vec4<i32>(at);
    let j = min(i + 1, vec4(last));
    let f = at - vec4<f32>(i);
    let a = textureLoad(gradients, vec2(i.x, row), 0) >> vec4(2u);
    let b = textureLoad(gradients, vec2(i.y, row), 0) >> vec4(2u);
    let c = textureLoad(gradients, vec2(i.z, row), 0) >> vec4(2u);
    let d = textureLoad(gradients, vec2(i.w, row), 0) >> vec4(2u);
    let a1 = textureLoad(gradients, vec2(j.x, row), 0) >> vec4(2u);
    let b1 = textureLoad(gradients, vec2(j.y, row), 0) >> vec4(2u);
    let c1 = textureLoad(gradients, vec2(j.z, row), 0) >> vec4(2u);
    let d1 = textureLoad(gradients, vec2(j.w, row), 0) >> vec4(2u);
    return (vec4<f32>(a) * (1.0 - f.x) + vec4<f32>(a1) * f.x + vec4<f32>(b) * (1.0 - f.y) + vec4<f32>(b1) * f.y
        + vec4<f32>(c) * (1.0 - f.z) + vec4<f32>(c1) * f.z + vec4<f32>(d) * (1.0 - f.w) + vec4<f32>(d1) * f.w) / 16383.0;
}

// Ligma: `extend_mode_normalized` of 4
fn extended(t: vec4<f32>, mode: u32) -> vec4<f32> {
    switch mode {
        case EXTEND_PAD: { return clamp(t, vec4(0.0), vec4(1.0)); }
        case EXTEND_REPEAT: { return fract(t); }
        default: { return abs(t - 2.0 * round(0.5 * t)); }
    }
}

// Ligma: a ramp's color where it's at `t`, and whether its colors change evenly
// enough across a pixel for that to be its average. How many widths of one
// that's so for there is in the low 2 bits of each channel
struct RampRead {
    color: vec4<f32>,
    even: bool,
}

// Ligma: how many of the widths 1, 2, 3, 4, 6, 8, 12 and so on, in samples, it
// takes to be as wide as a pixel that's `w` of a ramp
fn ramp_widths(w: f32) -> u32 {
    let wide = w * f32(GRADIENT_WIDTH);
    if wide <= 2.0 {
        return select(2u, 1u, wide <= 1.0);
    }
    let k = min(floor(log2(wide)), 30.0);
    return 2u * u32(k) + select(2u, 1u, wide <= 1.5 * exp2(k));
}

// Ligma: `widths` are the pixel's, see `ramp_widths`
fn ramp_read(row: i32, t: f32, widths: u32) -> RampRead {
    let at = clamp(t * f32(GRADIENT_WIDTH), 0.0, f32(GRADIENT_WIDTH) - 0.01);
    let i = i32(at);
    let past = at - f32(i) - 0.5;
    let here = textureLoad(gradients, vec2(i, row), 0);
    let next = textureLoad(gradients, vec2(clamp(i + select(-1, 1, past > 0.0), 0, GRADIENT_WIDTH - 1), row), 0);
    let color = vec4<f32>(here >> vec4(2u));
    let even = dot(here & vec4(3u), vec4(1u, 4u, 16u, 64u));
    return RampRead((color + (vec4<f32>(next >> vec4(2u)) - color) * abs(past)) / 16383.0, even >= widths);
}

// Ligma: the 16 places in a pixel, from its middle, Figma averages a gradient's
// colors at: a turned square of 4 in each quarter
const FIGMA_PLACES = 16u;
fn figma_place(k: u32) -> vec2<f32> {
    let quarter = vec2(f32(k & 1u), f32((k >> 1u) & 1u)) * 0.5 - 0.25;
    let corner = vec2(f32((k >> 2u) & 1u), f32((k >> 3u) & 1u)) * 2.0 - 1.0;
    return quarter + 0.125 * corner + 0.0625 * vec2(-corner.y, corner.x);
}

// Ligma: where on the target a gradient's own space has its origin, from
// how that space is reached from the target's
fn origin_of(matrx: vec4<f32>, xlat: vec2<f32>) -> vec2<f32> {
    let det = matrx.x * matrx.w - matrx.z * matrx.y;
    if abs(det) < 1e-20 {
        return vec2(0.0);
    }
    return -vec2(matrx.w * xlat.x - matrx.z * xlat.y, -matrx.y * xlat.x + matrx.x * xlat.y) / det;
}

// Ligma: where a point is along a radial gradient, before it's extended, and
// whether the gradient's there at all
fn rad_grad_at(rad: CmdRadGrad, p: vec2<f32>) -> vec2<f32> {
    let is_strip = rad.kind == RAD_GRAD_KIND_STRIP;
    let is_circular = rad.kind == RAD_GRAD_KIND_CIRCULAR;
    let is_focal_on_circle = rad.kind == RAD_GRAD_KIND_FOCAL_ON_CIRCLE;
    let is_swapped = (rad.flags & RAD_GRAD_SWAPPED) != 0u;
    let r1_recip = select(1.0 / rad.radius, 0.0, is_circular);
    let less_scale = select(1.0, -1.0, is_swapped || (1.0 - rad.focal_x) < 0.0);
    let t_sign = sign(1.0 - rad.focal_x);
    let local_xy = rad.matrx.xy * p.x + rad.matrx.zw * p.y + rad.xlat;
    let x = local_xy.x;
    let y = local_xy.y;
    let xx = x * x;
    let yy = y * y;
    var t = 0.0;
    var is_valid = true;
    if is_strip {
        let a = rad.radius - yy;
        t = sqrt(a) + x;
        is_valid = a >= 0.0;
    } else if is_focal_on_circle {
        t = (xx + yy) / x;
        is_valid = t >= 0.0 && x != 0.0;
    } else if rad.radius > 1.0 {
        t = sqrt(xx + yy) - x * r1_recip;
    } else { // radius < 1.0
        let a = xx - yy;
        t = less_scale * sqrt(a) - x * r1_recip;
        is_valid = a >= 0.0 && t >= 0.0;
    }
    return vec2(rad.focal_x + t_sign * t, select(0.0, 1.0, is_valid));
}

fn extend_mode(t: f32, mode: u32, max: f32) -> f32 {
    switch mode {
        case EXTEND_PAD: {
            return clamp(t, 0.0, max);
        }
        case EXTEND_REPEAT: {
            return extend_mode_normalized(t / max, mode) * max;
        }
        case EXTEND_REFLECT, default: {
            return extend_mode_normalized(t / max, mode) * max;
        }
    }
}

// Cubic resampler logic borrowed from Skia (same as CPU cubic_resampler function)
// Mitchell-Netravali cubic filter coefficients with parameters B=1/3 and C=1/3
const MF: array<vec4<f32>, 4> = array<vec4<f32>, 4>(
    vec4<f32>(
        (1.0 / 6.0) / 3.0,
        -(3.0 / 6.0) / 3.0 - 1.0 / 3.0,
        (3.0 / 6.0) / 3.0 + 2.0 * 1.0 / 3.0,
        -(1.0 / 6.0) / 3.0 - 1.0 / 3.0
    ),
    vec4<f32>(
        1.0 - (2.0 / 6.0) / 3.0,
        0.0,
        -3.0 + (12.0 / 6.0) / 3.0 + 1.0 / 3.0,
        2.0 - (9.0 / 6.0) / 3.0 - 1.0 / 3.0
    ),
    vec4<f32>(
        (1.0 / 6.0) / 3.0,
        (3.0 / 6.0) / 3.0 + 1.0 / 3.0,
        3.0 - (15.0 / 6.0) / 3.0 - 2.0 * 1.0 / 3.0,
        -2.0 + (9.0 / 6.0) / 3.0 + 1.0 / 3.0
    ),
    vec4<f32>(
        0.0,
        0.0,
        -1.0 / 3.0,
        (1.0 / 6.0) / 3.0 + 1.0 / 3.0
    )
);

// Calculate the weights for a single fractional value (same as CPU weights function)
fn cubic_weights(fract: f32) -> vec4<f32> {
    return vec4<f32>(
        single_weight(fract, MF[0][0], MF[0][1], MF[0][2], MF[0][3]),
        single_weight(fract, MF[1][0], MF[1][1], MF[1][2], MF[1][3]),
        single_weight(fract, MF[2][0], MF[2][1], MF[2][2], MF[2][3]),
        single_weight(fract, MF[3][0], MF[3][1], MF[3][2], MF[3][3])
    );
}

// Calculate a weight based on the fractional value t and the cubic coefficients
// This matches the CPU implementation exactly
fn single_weight(t: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    return t * (t * (t * d + c) + b) + a;
}

// Bicubic filtering using Mitchell filter with B=1/3, C=1/3
//
// Cubic resampling consists of sampling the 16 surrounding pixels of the target point and
// interpolating them with a cubic filter. The generated matrix is 4x4 and represent the coefficients
// of the cubic function used to calculate weights based on the `x_fract` and `y_fract` of the
// location we are looking at.
//
// This is adapted from the sparse-strips shader for the main Vello image path:
// - the atlas is a single `texture_2d`, not a texture array
// - each tap is premultiplied before filtering, matching the existing bilinear path
fn bicubic_sample(
    coords: vec2<f32>,
    atlas_offset: vec2<f32>,
    atlas_max: vec2<f32>,
    alpha_type: u32,
) -> vec4<f32> {
    let frac_coords = fract(coords + vec2(0.5));
    // Get cubic weights for x and y directions
    let cx = cubic_weights(frac_coords.x);
    let cy = cubic_weights(frac_coords.y);

    // Sample 4x4 grid around coords
    let s00 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-1.5, -1.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s10 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-0.5, -1.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s20 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(0.5, -1.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s30 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(1.5, -1.5), atlas_offset, atlas_max)), 0), alpha_type);

    let s01 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-1.5, -0.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s11 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-0.5, -0.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s21 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(0.5, -0.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s31 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(1.5, -0.5), atlas_offset, atlas_max)), 0), alpha_type);

    let s02 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-1.5, 0.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s12 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-0.5, 0.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s22 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(0.5, 0.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s32 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(1.5, 0.5), atlas_offset, atlas_max)), 0), alpha_type);

    let s03 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-1.5, 1.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s13 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(-0.5, 1.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s23 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(0.5, 1.5), atlas_offset, atlas_max)), 0), alpha_type);
    let s33 = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(clamp(coords + vec2(1.5, 1.5), atlas_offset, atlas_max)), 0), alpha_type);

    // Interpolate in x direction for each row
    let row0 = cx.x * s00 + cx.y * s10 + cx.z * s20 + cx.w * s30;
    let row1 = cx.x * s01 + cx.y * s11 + cx.z * s21 + cx.w * s31;
    let row2 = cx.x * s02 + cx.y * s12 + cx.z * s22 + cx.w * s32;
    let row3 = cx.x * s03 + cx.y * s13 + cx.z * s23 + cx.w * s33;
    // Interpolate in y direction
    let result = cy.x * row0 + cy.y * row1 + cy.z * row2 + cy.w * row3;

    // Clamp alpha first, then clamp premultiplied color channels against it.
    let a = clamp(result.a, 0.0, 1.0);
    return vec4<f32>(clamp(result.rgb, vec3(0.0), vec3(a)), a);
}

// Ligma: whether a texel of `alpha` is in the silhouette
fn figma_casts(image: CmdImage, alpha: f32) -> bool {
    return alpha > image.alpha - 0.5 / 255.0;
}

// Ligma: the image's texel at `uv`, in its own pixels, nearest, where
// reflect stands for transparent outside it
// Without branches, so the GPU has the loads of several in flight at once
fn figma_texel(image: CmdImage, uv: vec2<f32>) -> vec4<f32> {
    var p = floor(uv);
    let outside = (image.x_extend_mode == EXTEND_REFLECT && (p.x < 0.0 || p.x >= image.extents.x)) || (image.y_extend_mode == EXTEND_REFLECT && (p.y < 0.0 || p.y >= image.extents.y));
    // From the middle of the texel, as a GPU may have a number divided by
    // itself as a little less than 1
    let into = p - floor((p + 0.5) / image.extents) * image.extents;
    p.x = select(p.x, into.x, image.x_extend_mode == EXTEND_REPEAT);
    p.y = select(p.y, into.y, image.y_extend_mode == EXTEND_REPEAT);
    p = clamp(p, vec2(0.0), image.extents - vec2(1.0)) + image.atlas_offset;
    let loaded = textureLoad(image_atlas, vec2<i32>(p), 0);
    var texel = select(premul_alpha(loaded), loaded, image.alpha_type == PREMULTIPLIED_ALPHA);
    texel = select(texel, select(vec4(0.0), vec4(1.0), figma_casts(image, texel.a)), image.quality == IMAGE_QUALITY_SILHOUETTE);
    return select(texel, vec4(0.0), outside);
}

// Ligma: where 4 samples are, along one axis. As `fma`s, which a compiler
// may not add up in another order, as it'd round one onto the next texel
fn figma_at(at: f32, dx: f32, dy: f32, x: vec4<f32>, y: vec4<f32>) -> vec4<f32> {
    return fma(vec4(dy), y, fma(vec4(dx), x, vec4(at)));
}

// Ligma: `figma_texel` for 4 at once. Where they are along one axis of it
fn figma_along(at: vec4<f32>, mode: u32, extent: f32, offset: f32) -> vec4<i32> {
    var p = floor(at);
    // The same for the whole tile, so it doesn't diverge
    if mode == EXTEND_REPEAT {
        p = p - floor((p + 0.5) / extent) * extent;
    }
    return vec4<i32>(clamp(p, vec4(0.0), vec4(extent - 1.0)) + offset);
}

fn figma_load(image: CmdImage, at_x: vec4<f32>, at_y: vec4<f32>) -> array<vec4<f32>, 4> {
    let x = figma_along(at_x, image.x_extend_mode, image.extents.x, image.atlas_offset.x);
    let y = figma_along(at_y, image.y_extend_mode, image.extents.y, image.atlas_offset.y);
    return array(
        textureLoad(image_atlas, vec2(x.x, y.x), 0),
        textureLoad(image_atlas, vec2(x.y, y.y), 0),
        textureLoad(image_atlas, vec2(x.z, y.z), 0),
        textureLoad(image_atlas, vec2(x.w, y.w), 0),
    );
}

// What they are, once loaded
fn figma_colors(image: CmdImage, loaded: array<vec4<f32>, 4>, at_x: vec4<f32>, at_y: vec4<f32>) -> array<vec4<f32>, 4> {
    var a = loaded[0];
    var b = loaded[1];
    var c = loaded[2];
    var d = loaded[3];
    if image.alpha_type != PREMULTIPLIED_ALPHA {
        a = premul_alpha(a);
        b = premul_alpha(b);
        c = premul_alpha(c);
        d = premul_alpha(d);
    }
    if image.quality == IMAGE_QUALITY_SILHOUETTE {
        a = vec4(select(0.0, 1.0, figma_casts(image, a.a)));
        b = vec4(select(0.0, 1.0, figma_casts(image, b.a)));
        c = vec4(select(0.0, 1.0, figma_casts(image, c.a)));
        d = vec4(select(0.0, 1.0, figma_casts(image, d.a)));
    }
    if image.x_extend_mode == EXTEND_REFLECT || image.y_extend_mode == EXTEND_REFLECT {
        let x = floor(at_x);
        let y = floor(at_y);
        let out_x = (x < vec4(0.0)) | (x >= vec4(image.extents.x));
        let out_y = (y < vec4(0.0)) | (y >= vec4(image.extents.y));
        let out = (out_x & vec4(image.x_extend_mode == EXTEND_REFLECT)) | (out_y & vec4(image.y_extend_mode == EXTEND_REFLECT));
        a = select(a, vec4(0.0), out.x);
        b = select(b, vec4(0.0), out.y);
        c = select(c, vec4(0.0), out.z);
        d = select(d, vec4(0.0), out.w);
    }
    return array(a, b, c, d);
}

// Ligma: how far the furthest of Figma's 16 samples is from a pixel's
// middle, either way
const FIGMA_REACH = 0.4375;

// Ligma: where they are on an image, from a pixel's middle at `at` on it
struct FigmaPlaces {
    x: array<vec4<f32>, 4>,
    y: array<vec4<f32>, 4>,
}

fn figma_places(dx: vec2<f32>, dy: vec2<f32>, at: vec2<f32>) -> FigmaPlaces {
    let across = vec4(-0.25, 0.25, -0.25, 0.25);
    let down = vec4(-0.25, -0.25, 0.25, 0.25);
    return FigmaPlaces(
        array(
            figma_at(at.x, dx.x, dy.x, across - 0.0625, down - 0.1875),
            figma_at(at.x, dx.x, dy.x, across + 0.1875, down - 0.0625),
            figma_at(at.x, dx.x, dy.x, across - 0.1875, down + 0.0625),
            figma_at(at.x, dx.x, dy.x, across + 0.0625, down + 0.1875),
        ),
        array(
            figma_at(at.y, dx.y, dy.y, across - 0.0625, down - 0.1875),
            figma_at(at.y, dx.y, dy.y, across + 0.1875, down - 0.0625),
            figma_at(at.y, dx.y, dy.y, across - 0.1875, down + 0.0625),
            figma_at(at.y, dx.y, dy.y, across + 0.0625, down + 0.1875),
        ),
    );
}

// Ligma: `at`, along one axis of an image, from the middle of its first texel.
// Where the image `repeats` only `extent - gap` of its texels do, and it's
// from that of the one it's on, which Figma smooths into none of the next: no
// place is before that middle, or within a texel of where the next one starts
fn figma_into(at: vec4<f32>, extent: f32, gap: f32, repeats: bool) -> vec4<f32> {
    let all = extent - gap;
    return select(at - 0.5, clamp(fract(at / extent) * all - 0.5, vec4(0.0), vec4(all - 1.5)), repeats);
}

// Ligma: how far the places in every other row or column, where they're `along`
// it, are moved: half of `extent`
fn figma_moved(along: vec4<f32>, length: f32, extent: f32) -> vec4<f32> {
    return fract(floor(along / length) * 0.5) * extent;
}

// Ligma: the sum of those of 4 places on an image there's a bit for, each
// smoothed between the texels around it
fn figma_mixed(image: CmdImage, x: vec4<f32>, y: vec4<f32>, places: u32) -> vec4<f32> {
    let some = vec4<f32>((vec4(places) >> vec4(0u, 1u, 2u, 3u)) & vec4(1u));
    let i = floor(x);
    let j = floor(y);
    let f = x - i;
    let g = y - j;
    let one = vec4(1.0);
    let a = figma_colors(image, figma_load(image, i, j), i, j);
    let b = figma_colors(image, figma_load(image, i + one, j), i + one, j);
    let c = figma_colors(image, figma_load(image, i, j + one), i, j + one);
    let d = figma_colors(image, figma_load(image, i + one, j + one), i + one, j + one);
    return mix(mix(a[0], b[0], f.x), mix(c[0], d[0], f.x), g.x) * some.x
        + mix(mix(a[1], b[1], f.y), mix(c[1], d[1], f.y), g.y) * some.y
        + mix(mix(a[2], b[2], f.z), mix(c[2], d[2], f.z), g.z) * some.z
        + mix(mix(a[3], b[3], f.w), mix(c[3], d[3], f.w), g.w) * some.w;
}

// Ligma: `figma_sample` of texels smoothed into each other, as Figma's canvas
// shows a pattern's tile. The texels around each place are taken by themselves,
// as working out which of them are the same took longer than taking them again
fn figma_smoothed(image: CmdImage, at: vec2<f32>, within: u32) -> vec4<f32> {
    var places = figma_places(image.matrx.xy, image.matrx.zw, at);
    let e = image.extents;
    let g = image.gap;
    if image.quality == IMAGE_QUALITY_SMOOTHED_ROWS {
        places.x[0] += figma_moved(places.y[0], e.y, e.x);
        places.x[1] += figma_moved(places.y[1], e.y, e.x);
        places.x[2] += figma_moved(places.y[2], e.y, e.x);
        places.x[3] += figma_moved(places.y[3], e.y, e.x);
    } else if image.quality == IMAGE_QUALITY_SMOOTHED_COLUMNS {
        places.y[0] += figma_moved(places.x[0], e.x, e.y);
        places.y[1] += figma_moved(places.x[1], e.x, e.y);
        places.y[2] += figma_moved(places.x[2], e.x, e.y);
        places.y[3] += figma_moved(places.x[3], e.x, e.y);
    }
    let r = image.x_extend_mode == EXTEND_REPEAT;
    let x = array(figma_into(places.x[0], e.x, g.x, r), figma_into(places.x[1], e.x, g.x, r), figma_into(places.x[2], e.x, g.x, r), figma_into(places.x[3], e.x, g.x, r));
    let y = array(figma_into(places.y[0], e.y, g.y, r), figma_into(places.y[1], e.y, g.y, r), figma_into(places.y[2], e.y, g.y, r), figma_into(places.y[3], e.y, g.y, r));
    let sum = figma_mixed(image, x[0], y[0], within) + figma_mixed(image, x[1], y[1], within >> 4u) + figma_mixed(image, x[2], y[2], within >> 8u) + figma_mixed(image, x[3], y[3], within >> 12u);
    return sum / figma_count(within);
}

// Ligma: a bit for each of 16 samples, 4 for each 4 of `figma_places`, that's
// at `edge` or past it along one axis
fn figma_past(at: array<vec4<f32>, 4>, edge: f32) -> u32 {
    let edges = vec4(edge);
    let bits = vec4(1u, 2u, 4u, 8u);
    return dot(vec4<u32>(at[0] >= edges), bits) | (dot(vec4<u32>(at[1] >= edges), bits) << 4u)
        | (dot(vec4<u32>(at[2] >= edges), bits) << 8u) | (dot(vec4<u32>(at[3] >= edges), bits) << 12u);
}

// Ligma: `figma_past` of the edges that much of a pixel from its middle, for
// an image that isn't turned: across, down, and across and down again. Along
// either axis the samples are at 8 places an eighth of a pixel apart, two at
// each, and these are the bits of those from each place on
fn figma_past_flat(t: vec4<f32>) -> vec4<u32> {
    let from_ = vec4<u32>(clamp(ceil(t * 8.0 + 3.5), vec4(0.0), vec4(8.0)));
    let across = vec4(0xfaffffffu, 0xaafafafau, 0xa0aaaaaau, 0x00a0a0a0u);
    let down = vec4(0xfffcffffu, 0xfcccffccu, 0xccc0ccccu, 0xc000cc00u);
    let half_ = min(from_ >> vec4(1u), vec4(3u));
    let bits = vec4(across[half_.x], down[half_.y], across[half_.z], down[half_.w]) >> ((from_ & vec4(1u)) << vec4(4u));
    return select(bits & vec4(0xffffu), vec4(0u), from_ == vec4(8u));
}

// Ligma: an image over a pixel, and which of the 16 places in it it isn't
// clear at, 4 bits for each 4 of `figma_places`, where that's asked for
struct FigmaSample {
    color: vec4<f32>,
    shown: u32,
}

// Ligma: `alpha`s of 4 places, a bit for each that isn't clear
fn figma_bits(alpha: vec4<f32>) -> u32 {
    return dot(vec4<u32>(alpha > vec4(0.0)), vec4(1u, 2u, 4u, 8u));
}

fn figma_count(places: u32) -> f32 {
    return f32(countOneBits(places));
}

// Ligma: the sum of those of 4 places there's a bit for
fn figma_some(four: array<vec4<f32>, 4>, places: u32) -> vec4<f32> {
    let some = vec4<f32>((vec4(places) >> vec4(0u, 1u, 2u, 3u)) & vec4(1u));
    return four[0] * some.x + four[1] * some.y + four[2] * some.z + four[3] * some.w;
}

// Ligma: those in a row of texels of these alphas that aren't on a clear one
fn figma_row(columns: vec3<u32>, alpha: vec3<f32>) -> u32 {
    let shown = select(vec3(0u), columns, alpha > vec3(0.0));
    return shown.x | shown.y | shown.z;
}

// Ligma: an image as Figma's canvas shows it: each pixel's the average of
// nearest texels at 16 places in it, a turned square of 4 in each quarter,
// or where that'd miss texels, of enough in a grid to take each. Along the
// edge of what it fills it's only of those `within` that, a bit for each
fn figma_sample(image: CmdImage, at: vec2<f32>, within: u32, asked: bool) -> FigmaSample {
    let dx = image.matrx.xy;
    let dy = image.matrx.zw;
    // A pixel's width in texels across each axis's texel edges
    let w = vec2(length(vec2(dx.x, dy.x)), length(vec2(dx.y, dy.y)));
    // Samples often fall right between two texels, where rounding, not the
    // same in every draw, picked one. Always the earlier one, as Figma's
    // canvas mostly does, by less than a GPU's sampler tells apart
    let uv = at - 1.0 / 256.0;
    var sum = vec4(0.0);
    // A pattern's tile has at least 16 texels however small it shows, which
    // Figma takes at as few places, as it does an image that's never smaller
    let few = max(w.x, w.y) <= 4.0 || (image.quality <= IMAGE_QUALITY_SILHOUETTE && image.gap.x > 0.0);
    if image.quality >= IMAGE_QUALITY_SMOOTHED_ROWS && (few || image.x_extend_mode == EXTEND_REPEAT) {
        return FigmaSample(figma_smoothed(image, at, within), 0xffffu);
    }
    if few {
        // Where they fall on three texels each way at most, each of those is
        // taken once for as many as fall on it. A little further than they
        // go, as none may be rounded past them
        let reach = FIGMA_REACH * (abs(dx) + abs(dy)) + 1.0 / 512.0;
        let first = floor(uv - reach);
        let size = floor(uv + reach) - first;
        if all(size == vec2(0.0)) {
            return FigmaSample(figma_texel(image, first), 0xffffu);
        }
        if all(size <= vec2(2.0)) {
            // Which fall on each comes from which are past each edge between
            // them, in far fewer steps than looking for each
            let edges = vec4(first + 1.0, first + 2.0);
            var past: vec4<u32>;
            if dx.y == 0.0 && dy.x == 0.0 && dx.x > 0.0 && dy.y > 0.0 {
                past = figma_past_flat((edges - uv.xyxy) / vec4(dx.x, dy.y, dx.x, dy.y));
            } else {
                let places = figma_places(dx, dy, uv);
                past = vec4(figma_past(places.x, edges.x), figma_past(places.y, edges.y), figma_past(places.x, edges.z), figma_past(places.y, edges.w));
            }
            let columns = vec3(0xffffu ^ past.x, past.x & ~past.z, past.z) & vec3(within);
            let rows = vec3(0xffffu ^ past.y, past.y & ~past.w, past.w);
            let t00 = figma_texel(image, first);
            let t10 = figma_texel(image, first + vec2(1.0, 0.0));
            let t01 = figma_texel(image, first + vec2(0.0, 1.0));
            let t11 = figma_texel(image, first + vec2(1.0, 1.0));
            sum = t00 * figma_count(columns.x & rows.x);
            sum += t10 * figma_count(columns.y & rows.x);
            sum += t01 * figma_count(columns.x & rows.y);
            sum += t11 * figma_count(columns.y & rows.y);
            var least = min(min(t00.a, t10.a), min(t01.a, t11.a));
            // Of the third column, the third row, and the corner of both
            var ends = vec3(0.0);
            var sides = vec2(0.0);
            if any(size > vec2(1.0)) {
                let t20 = figma_texel(image, first + vec2(2.0, 0.0));
                let t21 = figma_texel(image, first + vec2(2.0, 1.0));
                let t02 = figma_texel(image, first + vec2(0.0, 2.0));
                let t12 = figma_texel(image, first + vec2(1.0, 2.0));
                let t22 = figma_texel(image, first + vec2(2.0, 2.0));
                sum += t20 * figma_count(columns.z & rows.x);
                sum += t21 * figma_count(columns.z & rows.y);
                sum += t02 * figma_count(columns.x & rows.z);
                sum += t12 * figma_count(columns.y & rows.z);
                sum += t22 * figma_count(columns.z & rows.z);
                ends = vec3(t20.a, t21.a, t22.a);
                sides = vec2(t02.a, t12.a);
                least = min(least, min(min(ends.x, min(ends.y, ends.z)), min(sides.x, sides.y)));
            }
            var shown = 0xffffu;
            if asked && least <= 0.0 && sum.a > 0.0 {
                shown = figma_row(columns, vec3(t00.a, t10.a, ends.x)) & rows.x;
                shown |= figma_row(columns, vec3(t01.a, t11.a, ends.y)) & rows.y;
                shown |= figma_row(columns, vec3(sides, ends.z)) & rows.z;
            }
            return FigmaSample(sum / figma_count(within), shown);
        }
        let places = figma_places(dx, dy, uv);
        let x = places.x;
        let y = places.y;
        // All loaded together, as one after another each waits for the last
        let raw0 = figma_load(image, x[0], y[0]);
        let raw1 = figma_load(image, x[1], y[1]);
        let raw2 = figma_load(image, x[2], y[2]);
        let raw3 = figma_load(image, x[3], y[3]);
        let four0 = figma_colors(image, raw0, x[0], y[0]);
        let four1 = figma_colors(image, raw1, x[1], y[1]);
        let four2 = figma_colors(image, raw2, x[2], y[2]);
        let four3 = figma_colors(image, raw3, x[3], y[3]);
        if within == 0xffffu {
            sum = four0[0] + four0[1] + four0[2] + four0[3];
            sum = sum + four1[0] + four1[1] + four1[2] + four1[3];
            sum = sum + four2[0] + four2[1] + four2[2] + four2[3];
            sum = sum + four3[0] + four3[1] + four3[2] + four3[3];
        } else {
            sum = figma_some(four0, within) + figma_some(four1, within >> 4u) + figma_some(four2, within >> 8u) + figma_some(four3, within >> 12u);
        }
        var shown = 0xffffu;
        if asked {
            shown = figma_bits(vec4(four0[0].a, four0[1].a, four0[2].a, four0[3].a));
            shown |= figma_bits(vec4(four1[0].a, four1[1].a, four1[2].a, four1[3].a)) << 4u;
            shown |= figma_bits(vec4(four2[0].a, four2[1].a, four2[2].a, four2[3].a)) << 8u;
            shown |= figma_bits(vec4(four3[0].a, four3[1].a, four3[2].a, four3[3].a)) << 12u;
        }
        return FigmaSample(sum / figma_count(within), shown);
    }
    let n = vec2<u32>(clamp(ceil(w), vec2(4.0), vec2(16.0)));
    for (var j = 0u; j < n.y; j += 1u) {
        let oy = vec4((f32(j) + 0.5) / f32(n.y) - 0.5);
        for (var k = 0u; k < n.x; k += 4u) {
            let ox = (vec4(f32(k), f32(k + 1u), f32(k + 2u), f32(k + 3u)) + 0.5) / f32(n.x) - 0.5;
            let x = figma_at(uv.x, dx.x, dy.x, ox, oy);
            let y = figma_at(uv.y, dx.y, dy.y, ox, oy);
            let four = figma_colors(image, figma_load(image, x, y), x, y);
            sum += four[0];
            sum = select(sum, sum + four[1], k + 1u < n.x);
            sum = select(sum, sum + four[2], k + 2u < n.x);
            sum = select(sum, sum + four[3], k + 3u < n.x);
        }
    }
    return FigmaSample(sum / f32(n.x * n.y), 0xffffu);
}

// Ligma: `under` with an image over it, blended by `mode` at each of the 16
// places in a pixel it's taken at, and only then their average, as Figma's
// canvas does it. The average blended is off wherever a pixel has several
// colors, as along thin lines
fn figma_blended(image: CmdImage, at: vec2<f32>, within: u32, alpha: f32, under: vec4<f32>, mode: u32) -> vec4<f32> {
    let uv = at - 1.0 / 256.0;
    var sum = vec4(0.0);
    for (var i = 0u; i < 16u; i += 1u) {
        if (within & (1u << i)) == 0u {
            continue;
        }
        // As `figma_places` has them
        let turned = select(vec2(0.0625, 0.1875), vec2(0.1875, -0.0625), (((i >> 2u) ^ (i >> 3u)) & 1u) != 0u);
        let place = select(vec2(-0.25), vec2(0.25), vec2((i & 1u) != 0u, (i & 2u) != 0u)) + select(-turned, turned, (i & 4u) != 0u);
        let texel = figma_texel(image, uv + image.matrx.xy * place.x + image.matrx.zw * place.y);
        sum += blend_mix_compose(under, pixel_format(texel, image.format) * alpha, mode);
    }
    return sum / figma_count(within);
}

#ifdef msaa16
// Ligma: a bit for each of the 16 places a pixel's samples are at, in the
// order `figma_places` has them, from the mask of those a shape covers, or
// all where it covers none
fn figma_within(mask: u32) -> u32 {
    if mask == 0u || mask == MS_ALL {
        return 0xffffu;
    }
    let words = (vec4(mask) >> vec4(7u, 6u, 5u, 4u)) & vec4(0x01010101u);
    let nibbles = (words * 0x10204080u) >> vec4(28u);
    // Of each 4, the first two are in the upper 8 and the others in the lower
    var halves = vec2(nibbles.x | (nibbles.y << 4u), nibbles.z | (nibbles.w << 4u));
    halves = (halves | (halves << vec2(4u))) & vec2(0x0f0fu);
    halves = (halves | (halves << vec2(2u))) & vec2(0x3333u);
    return halves.x | (halves.y << 2u);
}
#endif

#ifdef apart
// Ligma: the samples of a pixel `figma_sample` has an image not clear at
fn figma_shown(shown: u32) -> u32 {
    // Of each 4, the first two are in the upper 8 and the others in the lower
    var halves = vec2(shown, shown >> 2u) & vec2(0x3333u);
    halves = (halves | (halves >> vec2(2u))) & vec2(0x0f0fu);
    halves = (halves | (halves >> vec2(4u))) & vec2(0xffu);
    return ms_from_ordered(halves.x | (halves.y << 8u));
}
#endif

const PIXELS_PER_THREAD = 4u;

#ifndef msaa

// Analytic area anti-aliasing.
//
// This is currently dead code if msaa is enabled, but it would be fairly straightforward
// to wire this so it's a dynamic choice (even per-path).
//
// FIXME: This should return an array when https://github.com/gfx-rs/naga/issues/1930 is fixed.
fn fill_path(fill: CmdFill, xy: vec2<f32>, result: ptr<function, array<f32, PIXELS_PER_THREAD>>) {
    let n_segs = fill.size_and_rule >> 2u;
    let even_odd = (fill.size_and_rule & 1u) != 0u;
    var area: array<f32, PIXELS_PER_THREAD>;
    let backdrop_f = f32(fill.backdrop);
    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
        area[i] = backdrop_f;
    }
    for (var i = 0u; i < n_segs; i++) {
        let seg_off = fill.seg_data + i;
        let segment = segments[seg_off];
        let y = segment.point0.y - xy.y;
        let delta = segment.point1 - segment.point0;
        let y0 = clamp(y, 0.0, 1.0);
        let y1 = clamp(y + delta.y, 0.0, 1.0);
        let dy = y0 - y1;
        if dy != 0.0 {
            let vec_y_recip = 1.0 / delta.y;
            let t0 = (y0 - y) * vec_y_recip;
            let t1 = (y1 - y) * vec_y_recip;
            let startx = segment.point0.x - xy.x;
            let x0 = startx + t0 * delta.x;
            let x1 = startx + t1 * delta.x;
            let xmin0 = min(x0, x1);
            let xmax0 = max(x0, x1);
            for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                let i_f = f32(i);
                let xmin = min(xmin0 - i_f, 1.0) - 1.0e-6;
                let xmax = xmax0 - i_f;
                let b = min(xmax, 1.0);
                let c = max(b, 0.0);
                let d = max(xmin, 0.0);
                let a = (b + 0.5 * (d * d - c * c) - xmin) / (xmax - xmin);
                area[i] += a * dy;
            }
        }
        let y_edge = sign(delta.x) * clamp(xy.y - left_edge(segment) + 1.0, 0.0, 1.0);
        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
            area[i] += y_edge;
        }
    }
    if even_odd {
        // even-odd winding rule
        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
            let a = area[i];
            area[i] = abs(a - 2.0 * round(0.5 * a));
        }
    } else {
        // non-zero winding rule
        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
            area[i] = min(abs(area[i]), 1.0);
        }
    }
    *result = area;
}

#endif

#ifdef apart
// Ligma: the parts of a pixel that's apart, as one color
fn resolve(at: u32) -> vec4<f32> {
    let n = vec4<f32>(countOneBits(part_masks(at))) * 0.0625;
    let c = sh_part_color[at];
    return unpack4x8unorm(c.x) * n.x + unpack4x8unorm(c.y) * n.y + unpack4x8unorm(c.z) * n.z + unpack4x8unorm(c.w) * n.w;
}

fn part_masks(at: u32) -> vec4<u32> {
    let packed = sh_part_mask[at];
    return vec4(packed.x & MS_ALL, (packed.x << 4u) & MS_ALL, packed.y & MS_ALL, (packed.y << 4u) & MS_ALL);
}

// Ligma: the bits of all of them
fn any_of(v: vec4<u32>) -> u32 {
    return v.x | v.y | v.z | v.w;
}

// Ligma: only the first that's true
fn first(v: vec4<bool>) -> vec4<bool> {
    return vec4(v.x, v.y && !v.x, v.z && !(v.x || v.y), v.w && !(v.x || v.y || v.z));
}

// Ligma: a pixel of what's under a masked layer that started as a copy of it,
// for `BLEND_KEEP_COPY`: its color, or its parts at `at` where it's apart
struct Below {
    color: u32,
    apart: bool,
    at: u32,
}

// Ligma: what's under a pixel in its `samples`
fn below_in(below: Below, samples: u32) -> vec4<f32> {
    if !below.apart {
        return unpack4x8unorm(below.color);
    }
    let n = vec4<f32>(countOneBits(part_masks(below.at) & vec4(samples))) / f32(max(countOneBits(samples), 1u));
    let c = sh_part_color[below.at];
    return unpack4x8unorm(c.x) * n.x + unpack4x8unorm(c.y) * n.y + unpack4x8unorm(c.z) * n.z + unpack4x8unorm(c.w) * n.w;
}

struct Pixel {
    // Its color, while it's one
    one: vec4<f32>,
    // Whether it's apart
    parted: bool,
}

// Ligma: `fg` drawn over a pixel's samples in `covered`, apart at `at` if it
// is. It's the parts of a layer at `top_at` instead, made fainter by
// `top_alpha`, if it's `split`. It hides as much of what's there as it's
// opaque, or `hides` where that isn't under 0, see `BLEND_REPLACE`, or
// blends with each part of it by `mode` where that isn't 0
fn draw_apart(pixel: Pixel, at: u32, covered: u32, top: vec4<f32>, split: bool, top_at: u32, top_alpha: f32, hides: f32, mode: u32, below: Below) -> Pixel {
    var one = pixel.one;
    var parted = pixel.parted;
    var fg = top;
    var tops = vec4(covered, 0u, 0u, 0u);
    var colors = vec4(0u);
    if split {
        tops = part_masks(top_at) & vec4(covered);
        colors = sh_part_color[top_at];
    }
    var mask = vec4(0u);
    var color = vec4(0u);
    if parted {
        mask = part_masks(at);
        color = sh_part_color[at];
    } else if mode != 0u {
        // As one part, until it's all drawn
        mask.x = MS_ALL;
        color.x = pack4x8unorm(one);
        parted = true;
    }
    for (var n = select(1u, 4u, split); n > 0u; n -= 1u) {
        let m = tops.x;
        tops = tops.yzwx;
        if split {
            fg = unpack4x8unorm(colors.x) * top_alpha;
            colors = colors.yzwx;
        }
        let opaque = select(fg.a, hides, hides >= 0.0);
        // Ligma: what's clear but has color is light added to what's there,
        // as glass's is where nothing's under it
        if m == 0u || opaque <= 0.0 && mode != BLEND_KEEP && mode != BLEND_KEEP_COPY && mode != LUMINANCE_MASK_LAYER && all(fg.rgb <= vec3(0.0)) {
            continue;
        }
        if !parted {
            let over = one * (1.0 - opaque) + fg;
            if m == MS_ALL {
                one = over;
                continue;
            }
            color = vec4(pack4x8unorm(over), pack4x8unorm(one), 0u, 0u);
            mask = vec4(m, ~m & MS_ALL, 0u, 0u);
            parted = color.x != color.y;
            continue;
        }
        if opaque >= OPAQUE && mode == 0u {
            let c = pack4x8unorm(vec4(fg.rgb, select(1.0, fg.a, hides >= 0.0)));
            // What has the same color already is one with it
            let same = color == vec4(c);
            let mine = m | any_of(select(vec4(0u), mask, same));
            if mine == MS_ALL {
                parted = false;
                one = fg;
                continue;
            }
            mask = select(mask, vec4(0u), same) & vec4(~m);
            var to = first(mask == vec4(0u));
            if !any(to) {
                // Full, the two that have least are taken as one
                let order = vec4(0u, 1u, 2u, 3u);
                let key = countOneBits(mask) * 4u + order;
                let a = min(min(key.x, key.y), min(key.z, key.w));
                let is_a = key == vec4(a);
                let rest = select(key, vec4(~0u), is_a);
                let b = min(min(rest.x, rest.y), min(rest.z, rest.w));
                to = key == vec4(b);
                let na = f32(a >> 2u);
                let nb = f32(b >> 2u);
                let mixed = (unpack4x8unorm(any_of(select(vec4(0u), color, is_a))) * na + unpack4x8unorm(any_of(select(vec4(0u), color, to))) * nb) / (na + nb);
                color = select(color, vec4(pack4x8unorm(mixed)), is_a);
                mask = select(mask, mask | vec4(any_of(select(vec4(0u), mask, to))), is_a);
            }
            mask = select(mask, vec4(mine), to);
            color = select(color, vec4(c), to);
            continue;
        }
        let hit = mask & vec4(m);
        let left = 1.0 - opaque;
        var over = vec4(
            pack4x8unorm(unpack4x8unorm(color.x) * left + fg),
            pack4x8unorm(unpack4x8unorm(color.y) * left + fg),
            pack4x8unorm(unpack4x8unorm(color.z) * left + fg),
            pack4x8unorm(unpack4x8unorm(color.w) * left + fg),
        );
        if mode != 0u {
            // Each in turn's the first, so it needn't index them
            over = color;
            if mode == BLEND_KEEP_COPY {
                over = vec4(
                    pack4x8unorm(mix(below_in(below, hit.x), unpack4x8unorm(color.x), fg.a)),
                    pack4x8unorm(mix(below_in(below, hit.y), unpack4x8unorm(color.y), fg.a)),
                    pack4x8unorm(mix(below_in(below, hit.z), unpack4x8unorm(color.z), fg.a)),
                    pack4x8unorm(mix(below_in(below, hit.w), unpack4x8unorm(color.w), fg.a)),
                );
            } else {
                for (var part = 0u; part < 4u; part += 1u) {
                    over = vec4(over.yzw, pack4x8unorm(masked_by(unpack4x8unorm(over.x), fg, mode)));
                }
            }
        }
        var some = (hit != vec4(0u)) & (hit != mask);
        color = select(color, over, hit == mask);
        while any(some) {
            let from_part = first(some);
            some &= !from_part;
            let taken = any_of(select(vec4(0u), hit, from_part));
            let c = any_of(select(vec4(0u), over, from_part));
            let to = first(mask == vec4(0u));
            if any(to) {
                mask = select(select(mask, mask & vec4(~taken), from_part), vec4(taken), to);
                color = select(color, vec4(c), to);
            } else {
                // With no room, the part's taken as one color
                let share = f32(countOneBits(taken)) / f32(countOneBits(any_of(select(vec4(0u), mask, from_part))));
                let was = unpack4x8unorm(any_of(select(vec4(0u), color, from_part)));
                color = select(color, vec4(pack4x8unorm(mix(was, unpack4x8unorm(c), share))), from_part);
            }
        }
    }
    if parted && mask.x == MS_ALL {
        parted = false;
        one = unpack4x8unorm(color.x);
    }
    if parted {
        sh_part_mask[at] = vec2(mask.x | (mask.y >> 4u), mask.z | (mask.w >> 4u));
        sh_part_color[at] = color;
    }
    return Pixel(one, parted);
}
#endif

// The X size should be 16 / PIXELS_PER_THREAD
// Ligma: what's under each clip and layer, a word for each of a thread's 4
// pixels, so a push or pop is one access rather than four. The tile's rather
// than each thread's, as a thread's is cleared before it starts
var<workgroup> sh_blend_stack: array<vec4<u32>, 512>;

// Ligma: 4 pixels' colors as they were when what's in layer `depth` was begun
fn layer_colors(depth: u32, blend_at: u32, spill_at: u32) -> vec4<u32> {
    if depth < BLEND_STACK_SPLIT {
        return sh_blend_stack[blend_at + depth];
    }
    let at = spill_at + (depth - BLEND_STACK_SPLIT) * TILE_WIDTH * TILE_HEIGHT;
    return vec4(blend_spill[at], blend_spill[at + 1u], blend_spill[at + 2u], blend_spill[at + 3u]);
}

@compute @workgroup_size(4, 16)
fn main(
    @builtin(global_invocation_id) global_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
    @builtin(workgroup_id) wg_id: vec3<u32>,
) {
    if ptcl[0] == ~0u {
        // An earlier stage has failed, don't try to render.
        // We use ptcl[0] for this so we don't use up a binding for bump.
        return;
    }
    let local_xy = vec2(f32(local_id.x * PIXELS_PER_THREAD), f32(local_id.y));
#ifdef apart
    let pause = config.pause & 3u;
    let pause_after = config.pause >> 2u;
    let resumes = pause >= PAUSE_NEXT;
    // Where it's put down, once it is
    var slot = 0xffffffffu;
    var resumed = vec4(0u);
    if resumes {
        slot = wg_id.x;
        if all(local_id == vec3(0u)) {
            sh_paused = paused.tiles[slot];
        }
        resumed = workgroupUniformLoad(&sh_paused);
        if resumed.x == 0u {
            return;
        }
    }
    let tile_ix = select(wg_id.y * config.width_in_tiles + wg_id.x, resumed.x - 1u, resumes);
    let xy = vec2(f32((tile_ix % config.width_in_tiles) * TILE_WIDTH), f32((tile_ix / config.width_in_tiles) * TILE_HEIGHT)) + local_xy;
    var pauses = pause == PAUSE_FIRST || pause == PAUSE_NEXT;
    var work = 0u;
    let thread = local_id.y * 4u + local_id.x;
#else
    let tile_ix = wg_id.y * config.width_in_tiles + wg_id.x;
    let xy = vec2(f32(global_id.x * PIXELS_PER_THREAD), f32(global_id.y));
#endif
    var rgba: array<vec4<f32>, PIXELS_PER_THREAD>;
    let base_color = unpack4x8unorm(config.base_color);
    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
        rgba[i] = base_color;
    }
    // Ligma: where this thread's start in each level of it
    let blend_at = (local_id.y * 4u + local_id.x) * BLEND_STACK_SPLIT;
    var clip_depth = 0u;
    var area: array<f32, PIXELS_PER_THREAD>;
    // Ligma: what a command draws over each pixel, drawn at one place after
    // it's worked out
    var fg: array<vec4<f32>, PIXELS_PER_THREAD>;
    // Ligma: whether the last fill covers some pixel only in part
    var partly = false;
#ifdef apart
    // Ligma: which pixels are apart (see `part_mask`), and how deep in clips
    // and layers they may be: all of them, down to where there's no more room
    var apart = 0u;
    var track_depth = 0u;
    // How many of those this is in had pixels apart under them, which, and
    // how deep those are
    var levels = 0u;
    var under_apart = 0u;
    var under_at = 0u;
    // Which samples shapes cover that are yet to be drawn, as the next is of
    // the same full color, and so drawn with them
    var carried = vec4(0u);
    var carries = false;
    // Where this thread's parts start in each level
    let part_at = (local_id.y * 4u + local_id.x) * PIXELS_PER_THREAD;
#endif
    var cmd_ix = tile_ix * PTCL_INITIAL_ALLOC;
    // Ligma: whether shapes' edges may meet in it, which takes more work to
    // draw, and is drawn by a shader of its own
    let blend_offset = ptcl[cmd_ix] & 0x7fffffffu;
#ifdef msaa16
    let meets = (ptcl[cmd_ix] & 0x80000000u) != 0u;
#ifdef apart
    if !meets {
        return;
    }
#else
    if meets {
        return;
    }
#endif
#endif
    cmd_ix += 1u;
#ifdef apart
    if resumes {
        cmd_ix = resumed.y;
        clip_depth = resumed.z;
        let kept_at = slot * PAUSED_SIZE;
        let state = paused.state[kept_at + PAUSED_THREADS + thread * 2u];
        apart = state.x;
        track_depth = state.y;
        levels = state.z;
        under_apart = state.w;
        under_at = paused.state[kept_at + PAUSED_THREADS + thread * 2u + 1u].x;
        for (var i = 0u; i < min(clip_depth, BLEND_STACK_SPLIT); i += 1u) {
            sh_blend_stack[blend_at + i] = paused.state[kept_at + PAUSED_STACK + blend_at + i];
        }
        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
            rgba[i] = bitcast<vec4<f32>>(paused.state[kept_at + part_at + i]);
            for (var level = 0u; level <= levels; level += 1u) {
                let at = part_at + level * 256u + i;
                sh_part_mask[at] = paused.state[kept_at + PAUSED_MASKS + at].xy;
                sh_part_color[at] = paused.state[kept_at + PAUSED_COLORS + at];
            }
        }
    }
#endif
    // Ligma: a command's words are read at once, with those of the one after a
    // fill, which is most often a color, as each read's a wait. How many
    // commands' are read ahead, while what's drawn is a fill
    var ahead = vec4(0u);
    var after = vec4(0u);
    var held = 0u;
    // main interpretation loop
    while true {
        var words = ahead;
        if held == 0u {
            words = read_words(cmd_ix);
            ahead = read_words(cmd_ix + 4u);
            held = 1u;
        } else {
            ahead = after;
            held -= 1u;
        }
        let tag = words.x;
        if tag != CMD_FILL && tag != CMD_FILL_WITHIN {
            held = 0u;
        }
        if tag == CMD_END {
            break;
        }
#ifdef apart
        // Ligma: only where what the last fill covers isn't needed anymore
        if pauses && !carries && work >= pause_after && (tag == CMD_FILL || tag == CMD_SOLID) {
            if !resumes {
                if all(local_id == vec3(0u)) {
                    sh_paused.x = atomicAdd(&paused.count, 1u);
                }
                slot = workgroupUniformLoad(&sh_paused).x;
                pauses = slot < PAUSED_MOST;
            }
            if pauses {
                let keep_at = slot * PAUSED_SIZE;
                paused.state[keep_at + PAUSED_THREADS + thread * 2u] = vec4(apart, track_depth, levels, under_apart);
                paused.state[keep_at + PAUSED_THREADS + thread * 2u + 1u].x = under_at;
                for (var i = 0u; i < min(clip_depth, BLEND_STACK_SPLIT); i += 1u) {
                    paused.state[keep_at + PAUSED_STACK + blend_at + i] = sh_blend_stack[blend_at + i];
                }
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    paused.state[keep_at + part_at + i] = bitcast<vec4<u32>>(rgba[i]);
                    for (var level = 0u; level <= levels; level += 1u) {
                        let at = part_at + level * 256u + i;
                        paused.state[keep_at + PAUSED_MASKS + at] = vec4(sh_part_mask[at], 0u, 0u);
                        paused.state[keep_at + PAUSED_COLORS + at] = sh_part_color[at];
                    }
                }
                if all(local_id == vec3(0u)) {
                    paused.tiles[slot] = vec4(tile_ix + 1u, cmd_ix, clip_depth, 0u);
                }
                return;
            }
        }
        work += 1u;
        if tag == CMD_FILL {
            work += words.y >> 7u;
        }
#endif
        // Ligma: dev tools, kinds of command left out to time apart
        let ablate = config.ablate;
        if ablate != 0u {
            if (ablate & 1u) != 0u && tag == CMD_IMAGE {
                cmd_ix += 2u;
                continue;
            }
            if (ablate & 2u) != 0u && (tag == CMD_LIN_GRAD || tag == CMD_RAD_GRAD || tag == CMD_SWEEP_GRAD) {
                cmd_ix += 3u;
                continue;
            }
            if (ablate & 4u) != 0u && (tag == CMD_BEGIN_CLIP || tag == CMD_BEGIN_CLIP_COPY) {
                cmd_ix += 1u;
                continue;
            }
            if (ablate & 4u) != 0u && tag == CMD_END_CLIP {
                cmd_ix += 3u;
                continue;
            }
            if (ablate & 8u) != 0u && tag == CMD_BLUR_RECT {
                cmd_ix += 3u;
                continue;
            }
            if (ablate & 16u) != 0u && tag == CMD_FILL || (ablate & 32u) != 0u && tag == CMD_FILL && (words.y >> 2u) <= (ablate >> 8u) || (ablate & 64u) != 0u && tag == CMD_FILL && (words.y >> 2u) > (ablate >> 8u) {
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    area[i] = 0.5;
#ifdef msaa16
                    ms_mask[i] = 0xF0F00000u;
#endif
                }
                cmd_ix += 4u;
                continue;
            }
        }
        var paints = false;
        // Ligma: how much of what's under it it hides, or under 0 for as much as
        // it's opaque, see `BLEND_REPLACE`
        var hides = -1.0;
#ifdef apart
        // Ligma: which pixels of the layer that's drawn are apart
        var top_apart = 0u;
        var top_base = 0u;
        var top_alpha = 1.0;
        // What a layer's parts blend with by, where they do each on its own
        var mode = 0u;
#endif
        switch tag {
            case CMD_FILL, CMD_FILL_WITHIN: {
                let fill = read_fill(words);
#ifdef msaa16
                var within = vec4(MS_ALL);
                if tag == CMD_FILL_WITHIN {
                    within = vec4(ms_mask[0], ms_mask[1], ms_mask[2], ms_mask[3]);
                }
#endif
#ifdef msaa
                fill_path_ms(fill, local_id.xy, &area);
#else
                fill_path(fill, local_xy, &area);
#endif
                // Ligma: covering where the path doesn't
                if (fill.size_and_rule & 2u) != 0u {
                    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                        area[i] = 1.0 - area[i];
#ifdef msaa16
                        ms_mask[i] = ~ms_mask[i] & MS_ALL;
#endif
                    }
                }
#ifdef msaa16
                if tag == CMD_FILL_WITHIN {
                    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                        ms_mask[i] &= within[i];
                        area[i] = f32(countOneBits(ms_mask[i])) * 0.0625;
                    }
                }
#endif
                partly = false;
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    partly = partly || area[i] * (1.0 - area[i]) > 0.0;
                }
                cmd_ix += 4u;
            }
            case CMD_SOLID: {
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    area[i] = 1.0;
#ifdef msaa16
                    ms_mask[i] = MS_ALL;
#endif
                }
                partly = false;
                cmd_ix += 1u;
            }
            case CMD_COLOR: {
                let color = read_color(words);
#ifdef apart
                ahead = read_words(cmd_ix + 2u);
                after = read_words(cmd_ix + 6u);
                held = 2u;
                if carries {
                    partly = false;
                    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                        ms_mask[i] |= carried[i];
                        area[i] = f32(countOneBits(ms_mask[i])) * 0.0625;
                        partly = partly || area[i] * (1.0 - area[i]) > 0.0;
                    }
                }
                carries = color.rgba_color >= 0xff000000u && ahead.x == CMD_FILL && after.x == CMD_COLOR && after.y == color.rgba_color && (ablate & 1024u) == 0u;
                if carries {
                    carried = vec4(ms_mask[0], ms_mask[1], ms_mask[2], ms_mask[3]);
                    cmd_ix += 2u;
                    continue;
                }
#endif
                let solid = unpack4x8unorm(color.rgba_color);
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    fg[i] = solid;
                }
                paints = true;
                cmd_ix += 2u;
            }
            case CMD_BEGIN_CLIP, CMD_BEGIN_CLIP_COPY: {
                // Ligma: a copy layer starts as what's under it, as stored
                let copy = tag == CMD_BEGIN_CLIP_COPY;
#ifdef apart
                if clip_depth == track_depth {
                    if apart == 0u {
                        track_depth += 1u;
                    } else if levels + 1u < LEVELS && clip_depth < 32u {
                        under_apart = insertBits(under_apart, apart, levels * 4u, 4u);
                        under_at |= 1u << clip_depth;
                        let under = part_at + levels * 256u;
                        levels += 1u;
                        track_depth += 1u;
                        if copy {
                            for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                                sh_part_mask[under + 256u + i] = sh_part_mask[under + i];
                                sh_part_color[under + 256u + i] = sh_part_color[under + i];
                            }
                        } else {
                            apart = 0u;
                        }
                    } else if copy {
                        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                            if (apart & (1u << i)) != 0u {
                                rgba[i] = resolve(part_at + levels * 256u + i);
                            }
                        }
                    }
                }
#endif
                var packed: vec4<u32>;
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    packed[i] = pack4x8unorm(rgba[i]);
                }
                if clip_depth < BLEND_STACK_SPLIT {
                    sh_blend_stack[blend_at + clip_depth] = packed;
                } else {
                    let blend_in_scratch = clip_depth - BLEND_STACK_SPLIT;
                    let local_tile_ix = local_id.x * PIXELS_PER_THREAD + local_id.y * TILE_WIDTH;
                    let local_blend_start = blend_offset + blend_in_scratch * TILE_WIDTH * TILE_HEIGHT + local_tile_ix;
                    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                        blend_spill[local_blend_start + i] = packed[i];
                    }
                }
                // Ligma: what was stored, without reading it back, and `copy`
                // is the same for the whole tile so this doesn't diverge
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    if copy {
                        rgba[i] = unpack4x8unorm(packed[i]);
                    } else {
                        rgba[i] = vec4(0.0);
                    }
                }
                clip_depth += 1u;
                cmd_ix += 1u;
            }
            case CMD_END_CLIP: {
                let end_clip = read_end_clip(words);
                clip_depth -= 1u;
                // Ligma: loaded before the solids are put back, so the load is
                // in flight meanwhile
                var bg_packed: vec4<u32>;
                if clip_depth < BLEND_STACK_SPLIT {
                    bg_packed = sh_blend_stack[blend_at + clip_depth];
                } else {
                    let blend_in_scratch = clip_depth - BLEND_STACK_SPLIT;
                    let local_tile_ix = local_id.x * PIXELS_PER_THREAD + local_id.y * TILE_WIDTH;
                    let local_blend_start = blend_offset + blend_in_scratch * TILE_WIDTH * TILE_HEIGHT + local_tile_ix;
                    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                        bg_packed[i] = blend_spill[local_blend_start + i];
                    }
                }
                // Ligma: a masked layer that started as a copy of what's under it
                let keeps_copy = end_clip.blend == BLEND_KEEP_COPY;
                let replaces = end_clip.blend == BLEND_REPLACE || end_clip.blend == BLEND_REPLACE_COPY;
                if replaces {
                    hides = end_clip.alpha;
                }
                let over = (end_clip.blend & 0x7fffu) == COMPOSE_SRC_OVER && end_clip.blend < 0x10000u || replaces;
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    fg[i] = rgba[i];
                    rgba[i] = unpack4x8unorm(bg_packed[i]);
                }
#ifdef apart
                let tracked = track_depth >= clip_depth;
                if track_depth > clip_depth {
                    track_depth = clip_depth;
                    top_apart = apart;
                    top_base = part_at + levels * 256u;
                    apart = 0u;
                    if clip_depth < 32u && (under_at & (1u << clip_depth)) != 0u {
                        levels -= 1u;
                        under_at &= ~(1u << clip_depth);
                        apart = extractBits(under_apart, levels * 4u, 4u);
                    }
                }
#else
                let tracked = true;
#endif
                // Ligma: with nothing drawn there, these leave it as it is,
                // and the second wherever the layer's clear
                let adds = end_clip.blend == BLEND_LINEAR_BURN || end_clip.blend == BLEND_LINEAR_DODGE || (end_clip.blend & 0xffu) == COMPOSE_SRC_OVER || (end_clip.blend & 0xffu) == COMPOSE_DEST_OUT || (end_clip.blend & 0xffu) == COMPOSE_PLUS;
                let keeps = adds || replaces || end_clip.blend == LUMINANCE_MASK_LAYER;
                var each = over && tracked;
#ifdef apart
                // A mask's layer clears what it doesn't cover too, and keeps
                // each sample by the mask's there, so where its edge is
                // what it masks' it cuts that once
                let masks = end_clip.blend == BLEND_KEEP || keeps_copy || end_clip.blend == LUMINANCE_MASK_LAYER;
                if !over && tracked && (adds && (partly || (apart | top_apart) != 0u) || masks && (apart | top_apart) != 0u) {
                    each = true;
                    mode = end_clip.blend;
                }
#endif
                if each {
#ifdef apart
                    top_alpha = end_clip.alpha;
#endif
                    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                        fg[i] *= end_clip.alpha;
                    }
                    paints = true;
                } else {
#ifdef apart
                    if top_apart != 0u {
                        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                            if (top_apart & (1u << i)) != 0u {
                                fg[i] = resolve(top_base + i);
                            }
                        }
                    }
                    if tracked && apart != 0u {
                        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                            if (apart & (1u << i)) != 0u && !(keeps && area[i] == 0.0 || adds && !any(fg[i] != vec4(0.0))) {
                                rgba[i] = resolve(part_at + levels * 256u + i);
                                apart &= ~(1u << i);
                            }
                        }
                    }
#endif
                    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                        if keeps && area[i] == 0.0 || adds && !any(fg[i] != vec4(0.0)) {
                            continue;
                        }
                        let bg = rgba[i];
                        let top = fg[i] * area[i] * end_clip.alpha;
                        if end_clip.blend == LUMINANCE_MASK_LAYER {
                            rgba[i] = masked_by(bg, top, LUMINANCE_MASK_LAYER);
                        } else if keeps_copy {
                            var below = unpack4x8unorm(layer_colors(clip_depth - 1u, blend_at, blend_offset + local_id.x * PIXELS_PER_THREAD + local_id.y * TILE_WIDTH)[i]);
#ifdef apart
                            if clip_depth <= 32u && (under_at & (1u << (clip_depth - 1u))) != 0u && extractBits(under_apart, (levels - 1u) * 4u + i, 1u) != 0u {
                                below = resolve(part_at + (levels - 1u) * 256u + i);
                            }
#endif
                            rgba[i] = mix(below, bg, top.a);
                        } else if replaces {
                            rgba[i] = bg * (1.0 - area[i] * end_clip.alpha) + top;
                        } else {
                            rgba[i] = blend_mix_compose(bg, top, end_clip.blend);
                            // Ligma: what's under it was rounded, so parts that
                            // make up all of a pixel can add up to a little less,
                            // which would show what's beneath them
                            if end_clip.blend == COMPOSE_PLUS {
                                rgba[i] = unpack4x8unorm(pack4x8unorm(rgba[i]));
                            }
                        }
                    }
                }
                cmd_ix += 3u;
            }
            case CMD_NOTHING: {
                cmd_ix += 1u;
            }
            case CMD_JUMP: {
                cmd_ix = words.y;
            }
            case CMD_BLUR_RECT: {
                /// Approximation for the convolution of a gaussian filter with a rounded rectangle.
                ///
                /// See https://raphlinus.github.io/graphics/2020/04/21/blurred-rounded-rects.html

                let blur = read_blur_rect(words);

                // Avoid division by 0
                let std_dev = max(blur.std_dev, 1e-5);
                let inv_std_dev = 1.0 / std_dev;
                
                let min_edge = min(blur.width, blur.height);
                let radius_max = 0.5 * min_edge;
                let r0 = min(hypot(blur.radius, std_dev * 1.15), radius_max);
                let r1 = min(hypot(blur.radius, std_dev * 2.0), radius_max);

                let exponent = 2.0 * r1 / r0;
                let inv_exponent = 1.0 / exponent;
                
                // Pull in long end (make less eccentric).
                let delta = 1.25 * std_dev * (exp(-pow(0.5 * inv_std_dev * blur.width, 2.0)) - exp(-pow(0.5 * inv_std_dev * blur.height, 2.0)));
                let width = blur.width + min(delta, 0.0);
                let height = blur.height - max(delta, 0.0);

                let scale = 0.5 * erf7(inv_std_dev * 0.5 * (max(width, height) - 0.5 * blur.radius));

                let blur_rgba = unpack4x8unorm(blur.rgba_color);

                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    // Ligma: what isn't covered needs no color, here and below
                    if area[i] == 0.0 {
                        continue;
                    }
                    // Transform fragment location to local 'uv' space of the rounded rectangle.
                    let my_xy = vec2(xy.x + f32(i), xy.y);
                    let local_xy = blur.matrx.xy * my_xy.x + blur.matrx.zw * my_xy.y + blur.xlat;
                    let x = local_xy.x;
                    let y = local_xy.y;

                    let y0 = abs(y) - (height * 0.5 - r1);
                    let y1 = max(y0, 0.0);

                    let x0 = abs(x) - (width * 0.5 - r1);
                    let x1 = max(x0, 0.0);

                    let d_pos = pow(pow(x1, exponent) + pow(y1, exponent), inv_exponent);
                    let d_neg = min(max(x0, y0), 0.0);
                    let d = d_pos + d_neg - r1;
                    let alpha = scale * (erf7(inv_std_dev * (min_edge + d)) - erf7(inv_std_dev * d));

                    fg[i] = blur_rgba * alpha;
                }
                paints = true;
                cmd_ix += 3u;
            }
            case CMD_LIN_GRAD: {
                let lin = read_lin_grad(words);
                // Ligma: from the pixels' middles, as Figma's are, here and below
                let d = lin.line_x * (xy.x + 0.5) + lin.line_y * (xy.y + 0.5) + lin.line_c;
                let row = i32(lin.index);
                let w = abs(lin.line_x) + abs(lin.line_y);
                let level = lin.line_x == 0.0 || lin.line_y == 0.0;
                let widths = ramp_widths(w);
                // Where it starts again within a pixel isn't in its ramp
                let around = select(0.5 * w, 0.0, lin.extend_mode != EXTEND_REPEAT);
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    if area[i] == 0.0 {
                        continue;
                    }
                    let my_d = d + lin.line_x * f32(i);
                    let t = extend_mode_normalized(my_d, lin.extend_mode);
                    let read = ramp_read(row, t, widths);
                    if read.even && abs(t - 0.5) <= 0.5 - around {
                        fg[i] = read.color;
                    } else if level {
                        // Two of the 16 are as far along it as each other
                        let places = vec4(0.0625, 0.1875, 0.3125, 0.4375) * w;
                        let sum = ramp_sum(row, extended(my_d - places, lin.extend_mode)) + ramp_sum(row, extended(my_d + places, lin.extend_mode));
                        fg[i] = sum / 8.0;
                    } else {
                        // How far along it the 4 of each corner's squares are
                        let quarters = my_d + 0.25 * vec4(-lin.line_x - lin.line_y, lin.line_x - lin.line_y, lin.line_y - lin.line_x, lin.line_x + lin.line_y);
                        let near = 0.0625 * lin.line_x + 0.1875 * lin.line_y;
                        let far = 0.1875 * lin.line_x - 0.0625 * lin.line_y;
                        let sum = ramp_sum(row, extended(quarters - near, lin.extend_mode)) + ramp_sum(row, extended(quarters + near, lin.extend_mode))
                            + ramp_sum(row, extended(quarters - far, lin.extend_mode)) + ramp_sum(row, extended(quarters + far, lin.extend_mode));
                        fg[i] = sum / f32(FIGMA_PLACES);
                    }
                    fg[i] = dithered(fg[i], vec2(xy.x + f32(i) + 0.5, xy.y + 0.5), lin.start);
                }
                paints = true;
                cmd_ix += 3u;
            }
            case CMD_RAD_GRAD: {
                let rad = read_rad_grad(words);
                let is_swapped = (rad.flags & RAD_GRAD_SWAPPED) != 0u;
                let row = i32(rad.index);
                let anchor = origin_of(rad.matrx, rad.xlat);
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    if area[i] == 0.0 {
                        continue;
                    }
                    let my_xy = vec2(xy.x + f32(i) + 0.5, xy.y + 0.5);
                    let at = rad_grad_at(rad, my_xy);
                    if at.y > 0.0 {
                        var t = extend_mode_normalized(at.x, rad.extend_mode);
                        t = select(t, 1.0 - t, is_swapped);
                        // How far along it a pixel's across, from its neighbors' where they're in it, on both
                        // sides as it turns between two where it's flat
                        let left = rad_grad_at(rad, my_xy - vec2(1.0, 0.0));
                        let right = rad_grad_at(rad, my_xy + vec2(1.0, 0.0));
                        let above = rad_grad_at(rad, my_xy - vec2(0.0, 1.0));
                        let below = rad_grad_at(rad, my_xy + vec2(0.0, 1.0));
                        let w = max(abs(left.x - at.x) * left.y, abs(right.x - at.x) * right.y) + max(abs(above.x - at.x) * above.y, abs(below.x - at.x) * below.y);
                        // Around its middle it bends within a pixel too
                        let read = ramp_read(row, t, ramp_widths(w));
                        let around = select(0.5 * w, 0.0, rad.extend_mode != EXTEND_REPEAT);
                        if at.x > 8.0 * w && read.even && abs(t - 0.5) <= 0.5 - around {
                            fg[i] = read.color;
                        } else {
                            var sum = vec4(0.0);
                            for (var k = 0u; k < FIGMA_PLACES; k += 1u) {
                                let place = rad_grad_at(rad, my_xy + figma_place(k));
                                let there = extend_mode_normalized(place.x, rad.extend_mode);
                                sum += ramp_at(row, select(there, 1.0 - there, is_swapped)) * place.y;
                            }
                            fg[i] = sum / f32(FIGMA_PLACES);
                        }
                        fg[i] = dithered(fg[i], my_xy, anchor);
                    } else {
                        fg[i] = vec4(0.0);
                    }
                }
                paints = true;
                cmd_ix += 3u;
            }
            case CMD_SWEEP_GRAD: {
                let sweep = read_sweep_grad(words);
                let scale = 1.0 / (sweep.t1 - sweep.t0);
                let row = i32(sweep.index);
                let anchor = origin_of(sweep.matrx, sweep.xlat);
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    if area[i] == 0.0 {
                        continue;
                    }
                    let my_xy = vec2(xy.x + f32(i) + 0.5, xy.y + 0.5);
                    let local = sweep.matrx.xy * my_xy.x + sweep.matrx.zw * my_xy.y + sweep.xlat;
                    let phi = turned(local);
                    var across = turned(local + sweep.matrx.xy) - phi;
                    var down = turned(local + sweep.matrx.zw) - phi;
                    across -= round(across);
                    down -= round(down);
                    let w = abs(across) + abs(down);
                    let t = extend_mode_normalized((phi - sweep.t0) * scale, sweep.extend_mode);
                    var c: vec4<f32>;
                    // Where it starts again is an edge, and around its middle it
                    // turns within a pixel
                    let read = ramp_read(row, t, ramp_widths(w * abs(scale)));
                    if abs(phi - round(phi)) > w && w < 0.03 && read.even {
                        c = read.color;
                    } else {
                        c = vec4(0.0);
                        for (var k = 0u; k < FIGMA_PLACES; k += 1u) {
                            let place = figma_place(k);
                            c += ramp_at(row, extend_mode_normalized((turned(local + sweep.matrx.xy * place.x + sweep.matrx.zw * place.y) - sweep.t0) * scale, sweep.extend_mode));
                        }
                        c /= f32(FIGMA_PLACES);
                    }
                    fg[i] = dithered(c, my_xy, anchor);
                }
                paints = true;
                cmd_ix += 3u;
            }
            case CMD_IMAGE_BLENDED: {
                let image = read_image(words);
                let blend = words.z;
                let alpha = image.alpha * bitcast<f32>(words.w);
#ifdef apart
                // Along an edge, or over one, its average blends with each of
                // the pixel's samples by itself, as a layer's does
                mode = blend;
                paints = clip_depth == track_depth && (partly || apart != 0u);
#endif
                for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                    if area[i] == 0.0 {
                        continue;
                    }
                    var under = rgba[i];
#ifdef apart
                    let parted = paints && (area[i] < 1.0 || (apart & (1u << i)) != 0u);
                    if parted {
                        // Over nothing it stays as it is
                        under = vec4(0.0);
                    }
#endif
#ifdef msaa16
                    let within = figma_within(ms_mask[i]);
#else
                    let within = 0xffffu;
#endif
                    let my_xy = vec2(xy.x + f32(i) + 0.5, xy.y + 0.5);
                    let at = image.matrx.xy * my_xy.x + image.matrx.zw * my_xy.y + image.xlat;
                    let blended = figma_blended(image, at, within, alpha, under, blend);
#ifdef apart
                    if parted {
                        fg[i] = blended;
                        continue;
                    }
                    ms_mask[i] = 0u;
#endif
                    rgba[i] = mix(under, blended, area[i]);
                }
                cmd_ix += 4u;
            }
            case CMD_IMAGE: {
                let image = read_image(words);
                // Ligma: rounded to a texel of the image, and only then to
                // where that is in the atlas, as which it is changed with
                // where the image was packed
                let last = image.extents - vec2(1.0);
                let atlas_offset = vec2<i32>(image.atlas_offset);
                switch image.quality {
                    case IMAGE_QUALITY_LOW: {
                        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                            // We only need to load from the textures if the value will be used.
                            fg[i] = vec4(0.0);
                            if area[i] != 0.0 {
                                // Use pixel centers (+0.5) rather than pixel corners for correct sampling
                                let my_xy = vec2(xy.x + f32(i) + 0.5, xy.y + 0.5);
                                var atlas_uv = image.matrx.xy * my_xy.x + image.matrx.zw * my_xy.y + image.xlat;
                                // Ligma: reflect is transparent outside the image
                                if (image.x_extend_mode == EXTEND_REFLECT && (atlas_uv.x < 0.0 || atlas_uv.x >= image.extents.x)) || (image.y_extend_mode == EXTEND_REFLECT && (atlas_uv.y < 0.0 || atlas_uv.y >= image.extents.y)) {
                                    continue;
                                }
                                atlas_uv.x = extend_mode(atlas_uv.x, image.x_extend_mode, image.extents.x);
                                atlas_uv.y = extend_mode(atlas_uv.y, image.y_extend_mode, image.extents.y);
                                // TODO: If the image couldn't be added to the atlas (i.e. was too big), this isn't robust
                                let atlas_uv_clamped = clamp(atlas_uv, vec2(0.0), last);
                                // Nearest neighbor sampling
                                let fg_rgba = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(atlas_uv_clamped) + atlas_offset, 0), image.alpha_type);
                                fg[i] = pixel_format(fg_rgba * image.alpha, image.format);
                            }
                        }
                    }
                    case IMAGE_QUALITY_MEDIUM, default: {
                        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                            // We only need to load from the textures if the value will be used.
                            fg[i] = vec4(0.0);
                            if area[i] != 0.0 {
                                // Use pixel centers (+0.5) rather than pixel corners for correct sampling
                                let my_xy = vec2(xy.x + f32(i) + 0.5, xy.y + 0.5);
                                var atlas_uv = image.matrx.xy * my_xy.x + image.matrx.zw * my_xy.y + image.xlat;
                                // Ligma: reflect is transparent outside the image
                                if (image.x_extend_mode == EXTEND_REFLECT && (atlas_uv.x < 0.0 || atlas_uv.x >= image.extents.x)) || (image.y_extend_mode == EXTEND_REFLECT && (atlas_uv.y < 0.0 || atlas_uv.y >= image.extents.y)) {
                                    continue;
                                }
                                atlas_uv.x = extend_mode(atlas_uv.x, image.x_extend_mode, image.extents.x);
                                atlas_uv.y = extend_mode(atlas_uv.y, image.y_extend_mode, image.extents.y);
                                atlas_uv = atlas_uv - vec2(0.5);
                                // TODO: If the image couldn't be added to the atlas (i.e. was too big), this isn't robust
                                let atlas_uv_clamped = clamp(atlas_uv, vec2(0.0), last);
                                // We know that the floor and ceil are within the image because its extents
                                // are integers
                                let uv_quad = vec4(floor(atlas_uv_clamped), ceil(atlas_uv_clamped));
                                let uv_frac = fract(atlas_uv);
                                let a = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(uv_quad.xy) + atlas_offset, 0), image.alpha_type);
                                let b = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(uv_quad.xw) + atlas_offset, 0), image.alpha_type);
                                let c = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(uv_quad.zy) + atlas_offset, 0), image.alpha_type);
                                let d = maybe_premul_alpha(textureLoad(image_atlas, vec2<i32>(uv_quad.zw) + atlas_offset, 0), image.alpha_type);
                                // Bilinear sampling
                                let fg_rgba = mix(mix(a, b, uv_frac.y), mix(c, d, uv_frac.y), uv_frac.x);
                                fg[i] = pixel_format(fg_rgba * image.alpha, image.format);
                            }
                        }
                    }
                    case IMAGE_QUALITY_HIGH, IMAGE_QUALITY_SILHOUETTE, IMAGE_QUALITY_SMOOTHED, IMAGE_QUALITY_SMOOTHED_ROWS, IMAGE_QUALITY_SMOOTHED_COLUMNS: {
                        let alpha = select(image.alpha, 1.0, image.quality == IMAGE_QUALITY_SILHOUETTE);
                        var asked = false;
                        // Ligma: the samples each pixel's in, two in each word,
                        // as an array written by index is kept in memory
                        var shown = vec2(0xffffffffu);
#ifdef apart
                        // Ligma: along its own edge it's only in some of a
                        // pixel's samples, as shapes are along theirs, so
                        // what's drawn over it along the same edge, as its
                        // inner shadow is, shows none of it. One that repeats has
                        // edges all over what it fills, seldom along any other's
                        let texels = max(length(vec2(image.matrx.x, image.matrx.z)), length(vec2(image.matrx.y, image.matrx.w)));
                        asked = clip_depth == track_depth && texels <= 4.0 && image.quality <= IMAGE_QUALITY_SILHOUETTE && image.x_extend_mode != EXTEND_REPEAT;
#endif
                        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                            if area[i] == 0.0 {
                                continue;
                            }
                            let my_xy = vec2(xy.x + f32(i) + 0.5, xy.y + 0.5);
#ifdef msaa16
                            let within = figma_within(ms_mask[i]);
#else
                            let within = 0xffffu;
#endif
                            let one = figma_sample(image, image.matrx.xy * my_xy.x + image.matrx.zw * my_xy.y + image.xlat, within, asked);
                            var color = one.color * alpha;
#ifdef apart
                            if one.shown != 0xffffu && one.shown != 0u {
                                color *= figma_count(within) / max(figma_count(one.shown & within), 1.0);
                                let clear = ~((figma_shown(one.shown) ^ MS_ALL) >> ((i & 1u) * 4u));
                                shown &= select(vec2(clear, 0xffffffffu), vec2(0xffffffffu, clear), i > 1u);
                            }
#endif
                            fg[i] = pixel_format(color, image.format);
                        }
#ifdef apart
                        if any(shown != vec2(0xffffffffu)) {
                            ms_mask[0] &= shown.x;
                            ms_mask[1] &= shown.x << 4u;
                            ms_mask[2] &= shown.y;
                            ms_mask[3] &= shown.y << 4u;
                            partly = true;
                        }
#endif
                    }
                }
                paints = true;
                cmd_ix += 2u;
            }
            default: {}
        }
        if !paints {
            continue;
        }
#ifdef apart
        if clip_depth == track_depth && (partly || (apart | top_apart) != 0u) {
            // Each pixel in turn's the first, so the loop needn't index them,
            // which would keep them in memory, and they're back in order after
            let part_base = part_at + levels * 256u;
            // Worked out here, so nothing's held for it while the rest's drawn
            var below_colors: vec4<u32>;
            var below_apart = 0u;
            if mode == BLEND_KEEP_COPY {
                below_colors = layer_colors(clip_depth - 1u, blend_at, blend_offset + local_id.x * PIXELS_PER_THREAD + local_id.y * TILE_WIDTH);
                if clip_depth <= 32u && (under_at & (1u << (clip_depth - 1u))) != 0u {
                    below_apart = extractBits(under_apart, (levels - 1u) * 4u, 4u);
                }
            }
            for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
                var pixel = Pixel(rgba[0], (apart & 1u) != 0u);
                let covered = ms_mask[0];
                if covered != 0u {
                    pixel = draw_apart(pixel, part_base + i, covered, fg[0], (top_apart & (1u << i)) != 0u, top_base + i, top_alpha, hides, mode, Below(below_colors.x, (below_apart & 1u) != 0u, part_base - 256u + i));
                }
                apart = (apart >> 1u) | select(0u, 8u, pixel.parted);
                rgba[0] = rgba[1];
                rgba[1] = rgba[2];
                rgba[2] = rgba[3];
                rgba[3] = pixel.one;
                below_colors = below_colors.yzwx;
                below_apart >>= 1u;
                fg[0] = fg[1];
                fg[1] = fg[2];
                fg[2] = fg[3];
                ms_mask[0] = ms_mask[1];
                ms_mask[1] = ms_mask[2];
                ms_mask[2] = ms_mask[3];
            }
            continue;
        }
#endif
        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
            let fg_i = fg[i] * area[i];
            rgba[i] = rgba[i] * (1.0 - select(fg_i.a, area[i] * hides, hides >= 0.0)) + fg_i;
        }
    }
#ifdef apart
    if apart != 0u {
        for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
            if (apart & (1u << i)) != 0u {
                rgba[i] = resolve(part_at + levels * 256u + i);
            }
        }
    }
    if resumes && all(local_id == vec3(0u)) {
        paused.tiles[slot] = vec4(0u);
    }
#endif
    let xy_uint = vec2<u32>(xy);
    for (var i = 0u; i < PIXELS_PER_THREAD; i += 1u) {
        let coords = xy_uint + vec2(i, 0u);
        if coords.x < config.target_width && coords.y < config.target_height {
            let fg = rgba[i];
            // Ligma: as it's drawn, where that's asked for
            if (config.premultiplied & 1u) != 0u {
                textureStore(output, vec2<i32>(coords), fg);
                continue;
            }
            // let fg = base_color * (1.0 - foreground.a) + foreground;
            // Max with a small epsilon to avoid NaNs
            let a_inv = 1.0 / max(fg.a, 1e-6);
            let rgba_sep = vec4(fg.rgb * a_inv, fg.a);
            textureStore(output, vec2<i32>(coords), rgba_sep);
        }
    } 
}

fn premul_alpha(rgba: vec4<f32>) -> vec4<f32> {
    return vec4(rgba.rgb * rgba.a, rgba.a);
}
