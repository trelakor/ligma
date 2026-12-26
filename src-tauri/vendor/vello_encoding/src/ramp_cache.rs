// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::hash::Hash;
use std::hash::Hasher;

use peniko::color::cache_key::{BitEq, BitHash, CacheKey};
use peniko::color::{ColorSpaceTag, DynamicColor, HueDirection, Srgb};
use peniko::{ColorStop, ColorStops, InterpolationAlphaSpace};

// Ligma: 1024 rather than 512, as Figma's ramps are, so that a color that
// changes at once or almost does so where it does in Figma
const N_SAMPLES: usize = 1024;
// Ligma: 64 bits a sample, two of these, each channel the high 14 of 16, as
// Figma's ramps are finer than 8 bits, which it dithers. The low 2 of all four
// are how wide a pixel one read does for there, see `widths`
const ROW: usize = 2 * N_SAMPLES;
// Ligma: how far off a pixel's average one read may be, in steps of 8 bits
const OFF_MOST: f32 = 0.25;
// Ligma: 256 rather than 64, past which every tile worked its gradients out
// again
const RETAINED_COUNT: usize = 256;

/// Data and dimensions for a set of resolved gradient ramps.
#[derive(Clone, Debug, Default)]
pub struct Ramps<'a> {
    pub data: &'a [u32],
    /// Ligma: the same, to hold on to
    pub shared: Arc<Vec<u32>>,
    /// Ligma: for each row, a number no other had, to tell those changed by
    pub stamps: Arc<Vec<u64>>,
    pub width: u32,
    pub height: u32,
}

/// Cache key for gradient color ramps based on color-affecting properties.
#[derive(Debug, Clone)]
struct GradientCacheKey {
    /// The color stops (offsets + colors).
    pub stops: ColorStops,
    /// Interpolation alpha space.
    pub interpolation_alpha_space: InterpolationAlphaSpace,
    /// Color space the colors mix in, and which way hues go round in it.
    pub space: (ColorSpaceTag, HueDirection),
}

impl BitHash for GradientCacheKey {
    fn bit_hash<H: Hasher>(&self, state: &mut H) {
        self.stops.bit_hash(state);
        core::mem::discriminant(&self.interpolation_alpha_space).hash(state);
        self.space.0.hash(state);
        core::mem::discriminant(&self.space.1).hash(state);
    }
}

impl BitEq for GradientCacheKey {
    fn bit_eq(&self, other: &Self) -> bool {
        self.stops.bit_eq(&other.stops)
            && self.interpolation_alpha_space == other.interpolation_alpha_space
            && self.space == other.space
    }
}

#[derive(Default)]
pub(crate) struct RampCache {
    epoch: u64,
    map: HashMap<CacheKey<GradientCacheKey>, (u32, u64)>,
    /// Ligma: shared with what uploads it, which lets it go once it has, so
    /// the next row written doesn't copy it all
    data: Arc<Vec<u32>>,
    /// Ligma: see `Ramps::stamps`
    stamps: Arc<Vec<u64>>,
}

/// Ligma: a number for a row, see `Ramps::stamps`
fn stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl RampCache {
    pub(crate) fn maintain(&mut self) {
        self.epoch += 1;
        if self.map.len() > RETAINED_COUNT {
            self.map
                .retain(|_key, value| value.0 < RETAINED_COUNT as u32);
            if self.data.len() > RETAINED_COUNT * ROW {
                Arc::make_mut(&mut self.data).truncate(RETAINED_COUNT * ROW);
                Arc::make_mut(&mut self.stamps).truncate(RETAINED_COUNT);
            }
        }
    }

    pub(crate) fn add(
        &mut self,
        interpolation_alpha_space: InterpolationAlphaSpace,
        space: (ColorSpaceTag, HueDirection),
        stops: &[ColorStop],
    ) -> u32 {
        let key = CacheKey(GradientCacheKey {
            stops: stops.into(),
            interpolation_alpha_space,
            space,
        });
        if let Some(entry) = self.map.get_mut(&key) {
            entry.1 = self.epoch;
            entry.0
        } else if self.map.len() < RETAINED_COUNT {
            let id = (self.data.len() / ROW) as u32;
            Arc::make_mut(&mut self.data)
                .extend(make_ramp(stops, interpolation_alpha_space, space));
            Arc::make_mut(&mut self.stamps).push(stamp());
            self.map.insert(key, (id, self.epoch));
            id
        } else {
            let mut reuse = None;
            for (stops, (id, epoch)) in &self.map {
                if *epoch + 2 < self.epoch {
                    reuse = Some((stops.to_owned(), *id));
                    break;
                }
            }
            if let Some((old_stops, id)) = reuse {
                self.map.remove(&old_stops);
                let start = id as usize * ROW;
                for (dst, src) in Arc::make_mut(&mut self.data)[start..start + ROW]
                    .iter_mut()
                    .zip(make_ramp(stops, interpolation_alpha_space, space))
                {
                    *dst = src;
                }
                Arc::make_mut(&mut self.stamps)[id as usize] = stamp();
                self.map.insert(key, (id, self.epoch));
                id
            } else {
                let id = (self.data.len() / ROW) as u32;
                Arc::make_mut(&mut self.data)
                    .extend(make_ramp(stops, interpolation_alpha_space, space));
                Arc::make_mut(&mut self.stamps).push(stamp());
                self.map.insert(key, (id, self.epoch));
                id
            }
        }
    }

    pub(crate) fn ramps(&self) -> Ramps<'_> {
        Ramps {
            data: &self.data,
            shared: self.data.clone(),
            stamps: self.stamps.clone(),
            width: N_SAMPLES as u32,
            height: (self.data.len() / ROW) as u32,
        }
    }
}

fn make_ramp(
    stops: &[ColorStop],
    interpolation_alpha_space: InterpolationAlphaSpace,
    (cs, hue): (ColorSpaceTag, HueDirection),
) -> impl Iterator<Item = u32> + '_ {
    let mut last_u = 0.0;
    let mut last_c = stops[0].color;
    // Before the first stop is its color, wherever that stop is
    let mut this_u = stops[0].offset.max(0.0);
    let mut this_c = last_c;
    let srgb = |c: DynamicColor| c.to_alpha_color::<Srgb>();
    // Converted once for each stop, not for each sample
    let (mut a, mut b) = (srgb(last_c), srgb(this_c));
    let mut j = 0;
    let colors: Vec<[f32; 4]> = (0..N_SAMPLES).map(move |i| {
        let u = (i as f32) / (N_SAMPLES - 1) as f32;
        while u > this_u {
            last_u = this_u;
            last_c = this_c;
            if let Some(s) = stops.get(j + 1) {
                this_u = s.offset;
                this_c = s.color;
                j += 1;
            } else {
                break;
            }
            (a, b) = (b, srgb(this_c));
        }
        let du = this_u - last_u;
        let c = if du < 1e-9 {
            b
        } else {
            let t = (u - last_u) / du;
            match (interpolation_alpha_space, cs) {
                (InterpolationAlphaSpace::Premultiplied, ColorSpaceTag::Srgb) => a.lerp(b, t, HueDirection::default()),
                (InterpolationAlphaSpace::Unpremultiplied, ColorSpaceTag::Srgb) => a + (b - a) * t,
                (InterpolationAlphaSpace::Premultiplied, _) => last_c.interpolate(this_c, cs, hue).eval(t).to_alpha_color::<Srgb>(),
                (InterpolationAlphaSpace::Unpremultiplied, _) => {
                    last_c.interpolate_unpremultiplied(this_c, cs, hue).eval(t).to_alpha_color::<Srgb>()
                }
            }
        };
        c.premultiply().components.map(|v| (v * 255.0).clamp(0.0, 255.0))
    })
    .collect();
    let widths = widths(&colors);
    colors.into_iter().zip(widths).flat_map(|(c, width)| {
        let [r, g, b, a] = std::array::from_fn(|i| ((c[i] * (16383.0 / 255.0) + 0.5) as u32) << 2 | (width as u32 >> (2 * i)) & 3);
        [r | g << 16, b | a << 16]
    })
}

/// Ligma: for each of `colors`, how many of the widths 1, 2, 3, 4, 6, 8, 12 and
/// so on, in samples, a pixel in the middle of it can have with its average no
/// more than `OFF_MOST` off the color there. Beyond either end they stay as
/// they are
fn widths(colors: &[[f32; 4]]) -> Vec<u8> {
    let last = colors.len() - 1;
    let ends = 2 * colors.len();
    // Up to the middle of each, what they add up to
    let mut sum = [0.0; 4];
    let sums: Vec<[f32; 4]> = (0..=last)
        .map(|i| {
            sum = std::array::from_fn(|c| sum[c] + (colors[i.saturating_sub(1)][c] + colors[i][c]) * 0.5);
            sum
        })
        .collect();
    // Half a sample apart, from where the first begins: the color there, and
    // what they add up to until there, which is even past either end
    let at = |j: usize, c: usize| (colors[(j.max(1) - 1) / 2][c] + colors[(j / 2).min(last)][c]) * 0.5;
    let until = |j: usize, c: usize| {
        let (i, half) = ((j.max(1) - 1) / 2, if j == 0 { -0.5 } else { ((j - 1) % 2) as f32 * 0.5 });
        sums[i][c] + (colors[i][c] + at(j, c)) * 0.5 * half
    };
    // How much their change from one to the next changes, added up. A pixel's
    // average is an eighth of its width of that in it off at most
    let mut bent = 0.0;
    let bends: Vec<f32> = std::iter::once(bent)
        .chain((0..=last).map(|i| {
            let [before, here, after] = [colors[i.saturating_sub(1)], colors[i], colors[(i + 1).min(last)]];
            bent += (0..4).map(|c| (before[c] - 2.0 * here[c] + after[c]).abs()).fold(0.0, f32::max);
            bent
        }))
        .collect();
    let steps = [1, 2].into_iter().chain((1..=10).flat_map(|k| [3 << (k - 1), 2 << k]));
    let mut widths = vec![22u8; colors.len()];
    for (step, width) in steps.enumerate() {
        // Wider ones change as little over more
        let every = (width / 8).max(1);
        let even = |from: usize, to: usize| (bends[(to.min(ends) / 2 + 1).min(last + 1)] - bends[from / 2]) * width as f32 <= 8.0 * OFF_MOST;
        // Many together first, as most ramps are straight nearly all along
        for some in (0..=ends).step_by(32 * every) {
            if even(some.saturating_sub(width), some + 32 * every + width) {
                continue;
            }
            for j in (some..(some + 32 * every).min(ends + 1)).step_by(every) {
                let near = j.saturating_sub(every) / 2..(j + every).div_ceil(2).min(colors.len());
                // As a narrower one is off there already
                if widths[near.clone()].iter().all(|&width| width as usize <= step) {
                    continue;
                }
                let (from, to) = (j.saturating_sub(width), (j + width).min(ends));
                if even(from, to) {
                    continue;
                }
                let (before, after) = ((from + width - j) as f32 * 0.5, (j + width - to) as f32 * 0.5);
                let away = (0..4).any(|c| {
                    let all = until(to, c) - until(from, c) + colors[0][c] * before + colors[last][c] * after;
                    (all / width as f32 - at(j, c)).abs() > OFF_MOST
                });
                if away {
                    widths[near].iter_mut().for_each(|width| *width = (*width).min(step as u8));
                }
            }
        }
    }
    widths
}
