//! Image adjustments: the seven sliders of an image paint (exposure,
//! contrast, saturation, temperature, tint, highlights and shadows, each -1
//! to 1), applied to the decoded image before it's drawn, as Figma's
//! renderer applies them

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Adjust {
    pub exposure: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub tint: f32,
    pub highlights: f32,
    pub shadows: f32,
}

impl Adjust {
    pub fn from_filters(filters: &HashMap<String, f64>) -> Self {
        let get = |name: &str| filters.get(name).copied().unwrap_or(0.0) as f32;
        Self {
            exposure: get("exposure"),
            contrast: get("contrast"),
            saturation: get("saturation"),
            temperature: get("temperature"),
            tint: get("tint"),
            highlights: get("highlights"),
            shadows: get("shadows"),
        }
    }

    /// As Figma sends its renderer them, by the names it gives them there
    pub fn sent(get: impl Fn(&str) -> f32) -> Self {
        Self {
            exposure: get("exposure"),
            contrast: get("contrast") / 0.3,
            saturation: get("vibrance"),
            temperature: get("temperature"),
            tint: get("tint"),
            highlights: get("highlights"),
            shadows: get("shadows"),
        }
    }

    fn values(&self) -> [f32; 7] {
        [self.exposure, self.contrast, self.saturation, self.temperature, self.tint, self.highlights, self.shadows]
    }

    /// For an image's cache key: the image's hash, then this
    pub fn key(&self) -> String {
        self.values().map(|value| format!("{value:.3}")).join(",")
    }

    pub fn parse(key: &str) -> Option<Self> {
        let values: Vec<f32> = key.split(',').map(|part| part.parse().ok()).collect::<Option<_>>()?;
        let [exposure, contrast, saturation, temperature, tint, highlights, shadows] = values.try_into().ok()?;
        Some(Self { exposure, contrast, saturation, temperature, tint, highlights, shadows })
    }

    /// Applies the adjustments to `rgba`, straight alpha, in place, as
    /// Figma's renderer does: on colors raised to the power 2.2, highlights
    /// and shadows as a shift of exposure, temperature, tint and contrast in
    /// Lab, then exposure and saturation. Contrast reaches the renderer at
    /// 0.3 of its slider, the rest as they are
    pub fn apply(&self, rgba: &mut [u8]) {
        let to_linear: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0).powf(2.2)).collect();
        let bytes = Bytes::get();
        // Colors worked out last, each at a slot by its bits, as most images
        // have far fewer than they have pixels. None's of a color to begin with
        let mut known = vec![(u32::MAX, [0u8; 3]); 1 << KNOWN_BITS];
        for pixel in rgba.chunks_exact_mut(4) {
            // Drawn as nothing, whatever its color
            if pixel[3] == 0 {
                continue;
            }
            let color = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], 0]);
            let slot = &mut known[(color.wrapping_mul(0x9e37_79b1) >> (32 - KNOWN_BITS)) as usize];
            if slot.0 != color {
                let c = self.color([0, 1, 2].map(|i| to_linear[pixel[i] as usize]));
                *slot = (color, c.map(|v| bytes.of(v)));
            }
            pixel[..3].copy_from_slice(&slot.1);
        }
    }

    /// One color, after the power 2.2, adjusted
    fn color(&self, c: [f32; 3]) -> [f32; 3] {
        const THRESHOLD: f32 = 0.5;
        let contrast = self.contrast * 0.3;
        // Highlights and shadows, how far the color's light is from the middle
        let d = luma(c) - THRESHOLD.powf(2.2);
        let k = if d > 0.0 { self.highlights } else { -self.shadows * 0.999 };
        let shift = 0.75 * d / (1.0 + 4.0 * d * d).sqrt() * k;
        let c = self.lab(c, contrast, THRESHOLD);
        let c = exposure(c, self.exposure + shift);
        saturate(c, self.saturation.clamp(-1.0, 1.0))
    }

    /// Temperature and tint move a and b, contrast moves L about the
    /// threshold, softly when it's raised
    fn lab(&self, c: [f32; 3], contrast: f32, threshold: f32) -> [f32; 3] {
        const WHITE: [f32; 3] = [0.95047, 1.0, 1.08883];
        let xyz = [
            (0.4124564 * c[0] + 0.3575761 * c[1] + 0.1804375 * c[2]) / WHITE[0],
            0.2126729 * c[0] + 0.7151522 * c[1] + 0.0721750 * c[2],
            (0.0193339 * c[0] + 0.1191920 * c[1] + 0.9503041 * c[2]) / WHITE[2],
        ]
        .map(f32::cbrt);
        let l = 116.0 * xyz[1] - 16.0;
        let a = 500.0 * (xyz[0] - xyz[1]) + 30.0 * self.tint;
        let b = 200.0 * (xyz[1] - xyz[2]) + 30.0 * self.temperature;
        let t = threshold * 100.0;
        let l = if contrast < 0.0 {
            let flat = (l - t) * 0.2 + 50.0;
            flat + (l - flat) * (contrast + 1.0)
        } else {
            let x = ((l - (t - 30.0)) / 60.0).clamp(0.0, 1.0);
            let steep = x * x * x * (x * (x * 6.0 - 15.0) + 10.0) * 100.0;
            l + (steep - l) * contrast
        };
        let fy = (l + 16.0) / 116.0;
        let [x, y, z] = [a / 500.0 + fy, fy, fy - b / 200.0].map(|v| v * v * v);
        let (x, z) = (x * WHITE[0], z * WHITE[2]);
        [
            3.2404542 * x - 1.5371385 * y - 0.4985314 * z,
            -0.9692660 * x + 1.8760108 * y + 0.0415560 * z,
            0.0556434 * x - 0.2040259 * y + 1.0572252 * z,
        ]
        .map(|v| v.clamp(0.0, 1.0))
    }
}

/// How many of the colors worked out are kept, as a power of 2, few enough
/// for the processor's cache
const KNOWN_BITS: u32 = 13;

/// A color's channel as a byte, raised to the power 1 / 2.2, without working
/// that out for each
struct Bytes {
    /// The least each byte's of
    least: [f32; 256],
    /// The byte at each 4096th, to look on from
    near: Vec<u8>,
}

impl Bytes {
    fn plainly(v: f32) -> u8 {
        (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8
    }

    fn get() -> &'static Bytes {
        static BYTES: OnceLock<Bytes> = OnceLock::new();
        BYTES.get_or_init(|| {
            // Among all floats from 0 to 1, in order as their bits are
            let least = std::array::from_fn(|byte| {
                let (mut below, mut from) = (0, 1f32.to_bits());
                while below < from {
                    let middle = (below + from) / 2;
                    match Self::plainly(f32::from_bits(middle)) as usize >= byte {
                        true => from = middle,
                        false => below = middle + 1,
                    }
                }
                f32::from_bits(from)
            });
            Bytes { least, near: (0..=4096).map(|i| Self::plainly(i as f32 / 4096.0)).collect() }
        })
    }

    fn of(&self, v: f32) -> u8 {
        let v = v.clamp(0.0, 1.0);
        let mut byte = self.near[(v * 4096.0) as usize];
        while byte < 255 && v >= self.least[byte as usize + 1] {
            byte += 1;
        }
        byte
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Brightens or darkens along a curve that keeps white and black, with
/// colors pulled toward their light first and pushed back out after, more so
/// when darkening
fn exposure(c: [f32; 3], e: f32) -> [f32; 3] {
    let y = 10f32.powf(2.0 * e) - 1.0;
    let mut light = luma(c);
    let push = 3.0 * (1.0 + light * light * e.min(0.0) / (0.2 - e.min(0.0)));
    let mut c = c.map(|v| v + (light - v) * 0.75);
    if e < 0.0 {
        c = c.map(|v| v * (1.0 + e / 16.0));
        light *= 1.0 + e / 16.0;
    }
    let c = c.map(|v| v * (y + 1.0) / (v * y + 1.0));
    let light = light * (y + 1.0) / (light * y + 1.0);
    c.map(|v| (v + (v - light) * push).clamp(0.0, 1.0))
}

/// Less saturated toward gray, more toward the most it can be before a
/// channel clips, at most twice as far from gray
fn saturate(c: [f32; 3], s: f32) -> [f32; 3] {
    let light = luma(c);
    if s <= 0.0 {
        return c.map(|v| v - (light - v) * s);
    }
    let min = c[0].min(c[1]).min(c[2]);
    let max = c[0].max(c[1]).max(c[2]);
    let room = (light / (light - min + 1e-6)).min((1.0 - light) / (max - light + 1e-6));
    let k = (1.0 + (room - 1.0) * s).min(2.0);
    c.map(|v| light + (v - light) * k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_as_worked_out() {
        let bytes = Bytes::get();
        for v in (0..=1f32.to_bits()).step_by(1013).map(f32::from_bits).chain(bytes.least).chain(bytes.least.map(f32::next_down)).chain([-1.0, 1.0, 2.0, f32::NAN]) {
            assert_eq!(bytes.of(v), Bytes::plainly(v), "{v}");
        }
    }

    /// Reusing colors gives each what working it out alone does
    #[test]
    fn every_color_its_own() {
        let adjust = Adjust { exposure: 0.2, contrast: -0.4, saturation: 0.5, temperature: 0.3, tint: -0.1, highlights: 0.6, shadows: -0.7 };
        let mut pixels: Vec<u8> = (0..200_000u32).flat_map(|i| (i.wrapping_mul(2654435761) >> (i % 9)).to_le_bytes()).chain([0, 0, 0, 255, 1, 0, 0, 255]).collect();
        let before = pixels.clone();
        adjust.apply(&mut pixels);
        for (now, was) in pixels.chunks_exact(4).zip(before.chunks_exact(4)) {
            let c = adjust.color([0, 1, 2].map(|i| (was[i] as f32 / 255.0).powf(2.2))).map(Bytes::plainly);
            assert!(was[3] == 0 || now == [c[0], c[1], c[2], was[3]], "{was:?}");
        }
    }
}
