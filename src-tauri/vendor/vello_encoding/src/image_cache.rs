// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::Lately;
use peniko::ImageData;
use std::cmp::Reverse;
use std::collections::HashMap;

const DEFAULT_ATLAS_SIZE: u32 = 1024;
const MAX_ATLAS_SIZE: u32 = 8192;

/// Ligma: what the atlas's sides are multiples of
const STEP: u32 = 256;

/// Ligma: pixels of an atlas that's kept however little of it's needed, as
/// making one takes longer than its memory's worth
const SMALL: u32 = 1 << 20;

#[derive(Default)]
pub struct Images<'a> {
    /// Width of the image atlas texture.
    pub width: u32,
    /// Height of the image atlas texture.
    pub height: u32,
    /// Images that must be uploaded in the current resolve pass, with atlas locations.
    pub images: &'a [(ImageData, u32, u32)],
}

/// Ligma: packed afresh each render with only the images it draws, so what
/// earlier ones drew doesn't crowd them out
pub(crate) struct ImageCache {
    width: u32,
    height: u32,
    /// The widest and highest image and the pixels of the smallest atlas
    lately: Lately<3>,
    /// Where each image is, by its blob's id
    places: HashMap<u64, (u32, u32)>,
    images: Vec<(ImageData, u32, u32)>,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageCache {
    pub(crate) fn new() -> Self {
        Self {
            width: DEFAULT_ATLAS_SIZE,
            height: DEFAULT_ATLAS_SIZE,
            lately: Lately::default(),
            places: HashMap::default(),
            images: Vec::default(),
        }
    }

    /// Packs `images`, the highest first, in the atlas there is where they
    /// fit it and it's not much bigger than renders needed lately, else in one
    /// that holds them and what renders needed lately. With room to grow
    /// where it was too small, as a view that fills in needs ever more
    pub(crate) fn pack<'a>(&mut self, images: impl Iterator<Item = &'a ImageData>) {
        self.places.clear();
        self.images.clear();
        let mut images: Vec<_> = images.collect();
        images.sort_unstable_by_key(|image| (Reverse((image.height, image.width)), image.data.id()));
        images.dedup_by_key(|image| image.data.id());
        let side = |most: u32| (most.div_ceil(STEP) * STEP).clamp(DEFAULT_ATLAS_SIZE, MAX_ATLAS_SIZE);
        let root = |pixels: u64| (pixels as f64).sqrt().ceil() as u32;
        let widest = images.iter().map(|image| image.width).max().unwrap_or(0);
        let highest = images.first().map_or(0, |image| image.height);
        let pixels = images.iter().map(|image| u64::from(image.width) * u64::from(image.height)).sum();
        let width = side(widest.max(root(pixels)));
        let (mut places, mut height) = laid(&images, width);
        let [wide, high, needed] = self.lately.most([widest, highest, width * side(height)]);
        if self.width != width {
            (places, height) = laid(&images, self.width);
        }
        let fits = widest <= self.width && height <= self.height;
        if !fits || self.width * self.height > (needed / 2 * 3).max(SMALL) {
            let needed = if fits { needed } else { needed / 4 * 5 };
            self.width = side(wide.max(root(needed.into())));
            (places, height) = laid(&images, self.width);
            self.height = side(height.max(high).max(needed / self.width));
        }
        for (image, (x, y)) in images.into_iter().zip(places) {
            if image.width <= self.width && y + image.height <= self.height {
                self.places.insert(image.data.id(), (x, y));
                self.images.push((image.clone(), x, y));
            }
        }
    }

    /// Where `image` is of those packed, None if there was no room for it
    pub(crate) fn place(&self, image: &ImageData) -> Option<(u32, u32)> {
        self.places.get(&image.data.id()).copied()
    }

    pub(crate) fn images(&self) -> Images<'_> {
        Images {
            width: self.width,
            height: self.height,
            images: &self.images,
        }
    }
}

/// Ligma: where each of `images` goes in an atlas `width` wide, each as low
/// as it fits over those before, and how high that makes it
fn laid(images: &[&ImageData], width: u32) -> (Vec<(u32, u32)>, u32) {
    // Where each step along the top of what's laid starts, and how high it is
    let mut steps = vec![(0, 0)];
    let mut highest = 0;
    let places = images
        .iter()
        .map(|image| {
            let wide = image.width.clamp(1, width);
            let mut best = (u32::MAX, 0);
            for (index, &(x, top)) in steps.iter().enumerate() {
                if x + wide > width {
                    break;
                }
                if top >= best.0 {
                    continue;
                }
                let y = steps[index..].iter().take_while(|step| step.0 < x + wide).map(|step| step.1).max().unwrap_or(0);
                best = best.min((y, x));
            }
            let (y, x) = best;
            let end = x + wide;
            let from = steps.partition_point(|step| step.0 < x);
            let to = steps.partition_point(|step| step.0 < end);
            // The last it covers shows past its end
            let past = (end < width && steps.get(to).is_none_or(|step| step.0 > end)).then(|| (end, steps[to - 1].1));
            steps.splice(from..to, [Some((x, y + image.height)), past].into_iter().flatten());
            highest = highest.max(y + image.height);
            (x, y)
        })
        .collect();
    (places, highest)
}
