//! The images the renderer has, by key, and the bytes they take in all,
//! counted as they come and go: that's looked at each pass, and a big file
//! has thousands

use crate::native_renderer::fast::HashMap;
use std::ops::Deref;

use super::draw::{Img, EFFECT};
use super::rt::IdMap;

#[derive(Default)]
pub struct Images {
    by_key: HashMap<String, Img>,
    held: Held,
}

/// What custom effects drew is kept under up to three keys, and counted once
#[derive(Default)]
struct Held {
    bytes: usize,
    /// Of those let go of since `gone` was last cleared
    gone: usize,
    /// How many keys each that effects drew is under, by its texture's id
    keys: IdMap<u32, usize>,
}

impl Held {
    fn add(&mut self, key: &str, img: &Img) {
        if key.starts_with(EFFECT) {
            let keys = self.keys.entry(img.id()).or_default();
            *keys += 1;
            if *keys > 1 {
                return;
            }
        }
        self.bytes += img.bytes();
    }

    fn take(&mut self, key: &str, img: &Img) {
        if key.starts_with(EFFECT) {
            let id = img.id();
            if let Some(keys) = self.keys.get_mut(&id).filter(|keys| **keys > 1) {
                *keys -= 1;
                return;
            }
            self.keys.remove(&id);
        }
        self.bytes -= img.bytes();
        self.gone += img.bytes();
    }
}

impl Images {
    /// Bytes they take, each texture once
    pub fn bytes(&self) -> usize {
        self.held.bytes
    }

    /// Bytes of those let go of or replaced since `clear_gone`, which may be
    /// held elsewhere still. What they take in all doesn't say, as it grows
    /// where a bigger one replaces another
    pub fn gone(&self) -> usize {
        self.held.gone
    }

    pub fn clear_gone(&mut self) {
        self.held.gone = 0;
    }

    pub fn insert(&mut self, key: String, img: Img) {
        self.held.add(&key, &img);
        if let Some(before) = self.by_key.get(&key) {
            self.held.take(&key, before);
        }
        self.by_key.insert(key, img);
    }

    pub fn remove(&mut self, key: &str) -> Option<Img> {
        let img = self.by_key.remove(key)?;
        self.held.take(key, &img);
        Some(img)
    }

    pub fn change(&mut self, key: &str, change: impl FnOnce(&mut Img)) {
        let Some(img) = self.by_key.get_mut(key) else { return };
        self.held.take(key, img);
        change(img);
        self.held.add(key, img);
    }

    /// `key` is in the texture of `image` from now on, see `Img::moved`
    pub fn moved(&mut self, key: &str, image: skia_safe::Image) {
        if let Some(img) = self.by_key.get_mut(key) {
            img.moved(image);
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&String, &mut Img) -> bool) {
        let held = &mut self.held;
        self.by_key.retain(|key, img| {
            let gone = held.gone;
            held.take(key, img);
            let kept = keep(key, img);
            if kept {
                held.add(key, img);
                held.gone = gone;
            }
            kept
        });
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Deref for Images {
    type Target = HashMap<String, Img>;

    fn deref(&self) -> &Self::Target {
        &self.by_key
    }
}

impl<'a> IntoIterator for &'a Images {
    type Item = (&'a String, &'a Img);
    type IntoIter = std::collections::hash_map::Iter<'a, String, Img>;

    fn into_iter(self) -> Self::IntoIter {
        self.by_key.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// However they come, change and go, what they take is what adding all
    /// of them up says, those under more than one key once
    #[test]
    fn counted_as_they_come_and_go() {
        let img = |side: i32| {
            let info = skia_safe::ImageInfo::new((side, side), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
            let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&vec![0; (side * side * 4) as usize]), side as usize * 4).unwrap();
            Img { image, original: (side as u32, side as u32), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None }
        };
        let kinds: Vec<Img> = (1..6).map(|k| img(k * 16)).collect();
        let mut images = Images::default();
        let mut seed = 7u32;
        for _ in 0..5000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let [what, key, kind, _] = seed.to_be_bytes();
            let kind = kinds[kind as usize % kinds.len()].clone();
            let key = format!("{}{}", if key % 2 == 0 { EFFECT } else { "" }, key % 24);
            match what % 16 {
                0..8 => images.insert(key, kind),
                8..11 => drop(images.remove(&key)),
                11..15 => images.change(&key, |img| *img = kind),
                _ => images.retain(|other, _| *other < key),
            }
            let mut seen = crate::native_renderer::fast::HashSet::default();
            let all: usize = images.iter().filter(|(key, img)| !key.starts_with(EFFECT) || seen.insert(img.id())).map(|(_, img)| img.bytes()).sum();
            assert_eq!(images.bytes(), all);
        }
        images.clear();
        assert_eq!(images.bytes(), 0);
        // A bigger one in place of another lets go of that
        images.insert("a".into(), kinds[0].clone());
        images.insert("a".into(), kinds[4].clone());
        images.retain(|_, _| true);
        assert_eq!(images.gone(), kinds[0].bytes());
    }
}
