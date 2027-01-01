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

/// Ligma: images copied into the atlas, and how many times it's been packed
/// afresh
pub static COPIED: [core::sync::atomic::AtomicU64; 2] = [const { core::sync::atomic::AtomicU64::new(0) }; 2];

#[derive(Default)]
pub struct Images<'a> {
    /// Width of the image atlas texture.
    pub width: u32,
    /// Height of the image atlas texture.
    pub height: u32,
    /// Images that must be uploaded in the current resolve pass, with atlas locations.
    pub images: &'a [(ImageData, u32, u32)],
}

/// Ligma: images this many to a render, and this many pixels each at most, are
/// many small ones, whose copies take longer than drawing them
const MANY: usize = 64;
const SMALL_EACH: u32 = 64 * 64;

/// Ligma: most pixels of an atlas grown to have more of those in it than a
/// render draws
const GROWN: u32 = 4096 * 4096;

/// Ligma: images stay where they are from one render to the next while those
/// it draws that aren't in it fit beside them, so each is copied into the
/// atlas once, not again for every tile it's in. Once they don't, it's packed
/// afresh with only the images the render draws, so what earlier ones drew
/// doesn't crowd them out
pub(crate) struct ImageCache {
    width: u32,
    height: u32,
    /// The widest and highest image and the pixels of the smallest atlas
    lately: Lately<3>,
    /// Pixels it's grown to for many small images, which would be packed over
    /// before they're drawn again in a smaller one
    grown: u32,
    /// Where each image is, by its blob's id
    places: HashMap<u64, (u32, u32)>,
    /// What's laid, which the next go over
    laid: Laid,
    /// Those to copy into it for this render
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
            grown: 0,
            places: HashMap::default(),
            laid: Laid::default(),
            images: Vec::default(),
        }
    }

    /// Back to its first size, its images gone. What it had grown to is what
    /// it starts at once many small ones are drawn again, half of that where
    /// it was mostly empty, or each time it'd have to grow to that anew
    pub(crate) fn trim(&mut self) {
        let empty = self.laid.highest < self.height / 2;
        *self = Self { grown: if empty { self.grown / 2 } else { self.grown }, ..Self::new() };
    }

    /// What's in the atlas is gone, or may not be what it was
    pub(crate) fn clear(&mut self) {
        self.places.clear();
        self.laid = Laid::default();
    }

    /// The image of blob `id` isn't what it was
    pub(crate) fn forget(&mut self, id: u64) {
        self.places.remove(&id);
    }

    /// Packs `images`, those not in the atlas already beside what is where
    /// they fit. Else afresh, the highest first, in the atlas there is where
    /// they fit it and it's not much bigger than renders needed lately, or in
    /// one that holds them and what renders needed lately. With room to grow
    /// where it was too small, as a view that fills in needs ever more
    pub(crate) fn pack<'a>(&mut self, images: impl Iterator<Item = &'a ImageData>) {
        self.images.clear();
        let mut images: Vec<_> = images.collect();
        images.sort_unstable_by_key(|image| (Reverse((image.height, image.width)), image.data.id()));
        images.dedup_by_key(|image| image.data.id());
        let side = |most: u32| (most.div_ceil(STEP) * STEP).clamp(DEFAULT_ATLAS_SIZE, MAX_ATLAS_SIZE);
        let root = |pixels: u64| (pixels as f64).sqrt().ceil() as u32;
        let widest = images.iter().map(|image| image.width).max().unwrap_or(0);
        let highest = images.first().map_or(0, |image| image.height);
        let pixels: u64 = images.iter().map(|image| u64::from(image.width) * u64::from(image.height)).sum();
        let many = images.len() >= MANY && pixels <= images.len() as u64 * u64::from(SMALL_EACH);
        let width = side(widest.max(root(pixels)));
        // Many small ones leave next to nothing between them, so how high
        // they'd be is as good as known
        let height = if many { (pixels / u64::from(width)) as u32 } else { Laid::of(&images, width).1.highest };
        let least = (width * side(height)).max(if many { self.grown } else { 0 });
        let [wide, high, needed] = self.lately.most([widest, highest, least]);
        let much_bigger = |atlas: &Self| atlas.width * atlas.height > (needed / 2 * 3).max(SMALL);
        if !much_bigger(self) {
            let new: Vec<_> = images.iter().copied().filter(|image| !self.places.contains_key(&image.data.id())).collect();
            let mut laid = self.laid.clone();
            let places = laid.lay(&new, self.width);
            if laid.highest <= self.height && new.iter().all(|image| image.width <= self.width) {
                self.laid = laid;
                self.put(new, places);
                return;
            }
        }
        // Where many small ones are drawn a part of them at a time, as by a
        // view's tiles, it grows till all of them stay
        let grows = many && self.places.len() > images.len() && self.grown < GROWN;
        let mut needed = needed;
        if grows {
            self.grown = (self.width * self.height * 2).min(GROWN);
            needed = needed.max(self.grown);
        }
        COPIED[1].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        self.places.clear();
        let (mut places, mut laid) = Laid::of(&images, self.width);
        let fits = widest <= self.width && laid.highest <= self.height;
        if !fits || grows || much_bigger(self) {
            if !fits && !grows {
                needed = needed / 4 * 5;
            }
            self.width = side(wide.max(root(needed.into())));
            (places, laid) = Laid::of(&images, self.width);
            self.height = side(laid.highest.max(high).max(needed / self.width));
        }
        self.laid = laid;
        self.put(images, places);
    }

    /// `images` are to go at `places`
    fn put(&mut self, images: Vec<&ImageData>, places: Vec<(u32, u32)>) {
        COPIED[0].fetch_add(images.len() as u64, core::sync::atomic::Ordering::Relaxed);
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

/// Ligma: what's laid in an atlas
#[derive(Clone)]
struct Laid {
    /// Where each step along the top of it starts, and how high it is
    steps: Vec<(u32, u32)>,
    highest: u32,
}

impl Default for Laid {
    fn default() -> Self {
        Self { steps: vec![(0, 0)], highest: 0 }
    }
}

impl Laid {
    /// Where each of `images` goes in an atlas `width` wide, each as low as
    /// it fits over those before
    fn lay(&mut self, images: &[&ImageData], width: u32) -> Vec<(u32, u32)> {
        let steps = &mut self.steps;
        let highest = &mut self.highest;
        images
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
                *highest = (*highest).max(y + image.height);
                (x, y)
            })
            .collect()
    }

    /// `images` alone in one
    fn of(images: &[&ImageData], width: u32) -> (Vec<(u32, u32)>, Self) {
        let mut laid = Self::default();
        (laid.lay(images, width), laid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn image(width: u32, height: u32) -> ImageData {
        ImageData {
            data: peniko::Blob::new(Arc::new([0_u8; 0])),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width,
            height,
        }
    }

    /// Those copied, once each of `drawn` has been checked to be within the
    /// atlas and over none of the others there
    fn packed(cache: &mut ImageCache, drawn: &[ImageData], had: &mut HashMap<u64, ImageData>) -> usize {
        cache.pack(drawn.iter());
        had.retain(|id, _| cache.places.contains_key(id));
        had.extend(cache.images.iter().map(|(image, ..)| (image.data.id(), image.clone())));
        assert_eq!(had.len(), cache.places.len(), "one placed was never copied");
        for image in drawn {
            let (x, y) = cache.place(image).expect("no room");
            assert!(x + image.width <= cache.width && y + image.height <= cache.height, "past the atlas");
            for (id, other) in had.iter().filter(|(id, _)| **id != image.data.id()) {
                let (ox, oy) = cache.places[id];
                assert!(x + image.width <= ox || ox + other.width <= x || y + image.height <= oy || oy + other.height <= y, "over another");
            }
        }
        cache.images.len()
    }

    #[test]
    fn many_small_images_are_copied_once() {
        let mut cache = ImageCache::new();
        let tiles: Vec<Vec<ImageData>> = (0..15).map(|tile| (0..160).map(|nth| image(18 + tile % 3, 14 + nth % 5)).collect()).collect();
        let mut had = HashMap::new();
        let mut copied: Vec<usize> = Vec::new();
        for _ in 0..4 {
            copied.push(tiles.iter().map(|tile| packed(&mut cache, tile, &mut had)).sum());
        }
        assert_eq!(copied[3], 0, "copied {copied:?} of 2400");
        assert!(cache.width * cache.height <= GROWN);
    }

    #[test]
    fn what_changed_is_copied_again() {
        let mut cache = ImageCache::new();
        let drawn: Vec<_> = (0..100).map(|_| image(20, 20)).collect();
        let mut had = HashMap::new();
        assert_eq!(packed(&mut cache, &drawn, &mut had), 100);
        assert_eq!(packed(&mut cache, &drawn, &mut had), 0);
        cache.forget(drawn[3].data.id());
        assert_eq!(packed(&mut cache, &drawn, &mut had), 1);
        cache.clear();
        assert_eq!(packed(&mut cache, &drawn, &mut had), 100);
    }

    #[test]
    fn big_ones_make_it_no_bigger_than_they_need() {
        let mut cache = ImageCache::new();
        let mut had = HashMap::new();
        for _ in 0..40 {
            packed(&mut cache, &[image(900, 900), image(700, 500)], &mut had);
        }
        assert!(cache.width * cache.height <= 3 << 20, "{} by {}", cache.width, cache.height);
    }
}
