//! Pictures and how far apart two are

use std::path::Path;

#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// How two pictures may differ and still be the same to look at
#[derive(Clone, Copy, Debug)]
pub struct Allow {
    /// The furthest off, of 255, any pixel may be
    pub most: u8,
    /// How many of a million pixels may be off by more than `LINE`
    pub some: usize,
    /// Longest seam: a straight line of pixels, a row or column of them, off
    /// by more than `LINE` where those beside it aren't, on what's flat
    /// there, as along an edge it's only the edge smoothed a little otherwise
    pub line: usize,
}

/// A line this far off can be seen on a flat color, where a pixel can't
pub const LINE: u8 = 4;
/// What's flat differs by no more than this from a pixel to the next
const FLAT: u8 = 12;

/// How far apart two pictures are
#[derive(Debug, Default)]
pub struct Apart {
    /// The furthest off any pixel is, of 255, and where
    pub worst: (u8, u32, u32),
    /// Off by more than was asked
    pub pixels: usize,
    /// All there are
    pub of: usize,
    /// Around all the pixels that are off: left, top, right, bottom
    pub around: Option<(u32, u32, u32, u32)>,
    /// The longest line: its length, where it starts and whether it's level
    pub line: (usize, u32, u32, bool),
    pub mean: f64,
}

impl Apart {
    pub fn within(&self, allow: &Allow) -> bool {
        self.worst.0 <= allow.most && self.pixels <= allow.some * self.of / 1_000_000 && self.line.0 <= allow.line
    }
}

impl std::fmt::Display for Apart {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} pixels off", self.pixels)?;
        if let Some((l, t, r, b)) = self.around {
            write!(f, " within {l},{t} to {r},{b}")?;
        }
        write!(f, ", the worst by {} at {},{}, {:.4} on average", self.worst.0, self.worst.1, self.worst.2, self.mean)?;
        if self.line.0 > 0 {
            write!(f, ", a {} seam of {} from {},{}", if self.line.3 { "level" } else { "upright" }, self.line.0, self.line.1, self.line.2)?;
        }
        Ok(())
    }
}

/// The text in a PNG that says who drew it, with its chunk's kind
const BY: &[u8] = b"tEXtSource\0";

/// What PNGs check their chunks with
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, &byte| (0..8).fold(crc ^ byte as u32, |crc, _| if crc & 1 == 1 { crc >> 1 ^ 0xedb88320 } else { crc >> 1 }))
}

impl Picture {
    pub fn read(path: &Path) -> Option<Picture> {
        let image = image::load_from_memory(&std::fs::read(path).ok()?).ok()?.to_rgba8();
        let (width, height) = image.dimensions();
        Some(Picture { width, height, rgba: image.into_raw() })
    }

    /// Which GPU drew the picture at `path`, as `write` left there
    pub fn drawn_by(path: &Path) -> Option<u64> {
        let bytes = std::fs::read(path).ok()?;
        let at = bytes.windows(BY.len()).position(|part| part == BY)? + BY.len();
        std::str::from_utf8(bytes.get(at..at + 16)?).ok().and_then(|by| u64::from_str_radix(by, 16).ok())
    }

    /// As a PNG that says which GPU drew it
    pub fn write_by(&self, path: &Path, gpu: u64) {
        self.write(path);
        let mut out = std::fs::read(path).unwrap();
        let mut text = BY.to_vec();
        text.extend(format!("{gpu:016x}").bytes());
        let mut chunk = (text.len() as u32 - 4).to_be_bytes().to_vec();
        let check = crc(&text);
        chunk.extend(text);
        chunk.extend(check.to_be_bytes());
        // Before the last, which is 12 bytes
        let at = out.len() - 12;
        out.splice(at..at, chunk);
        std::fs::write(path, out).unwrap();
    }

    pub fn write(&self, path: &Path) {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        use image::ImageEncoder;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut out = Vec::new();
        // Without alpha where there's none, which is nearly always
        let opaque = self.rgba.chunks_exact(4).all(|p| p[3] == 255);
        let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Best, FilterType::Adaptive);
        if opaque {
            let rgb: Vec<u8> = self.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            encoder.write_image(&rgb, self.width, self.height, image::ExtendedColorType::Rgb8).unwrap();
        } else {
            encoder.write_image(&self.rgba, self.width, self.height, image::ExtendedColorType::Rgba8).unwrap();
        }
        std::fs::write(path, out).unwrap();
    }

    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * self.width + x) * 4) as usize;
        self.rgba[at..at + 4].try_into().unwrap()
    }

    pub fn part(&self, (left, top, width, height): (u32, u32, u32, u32)) -> Picture {
        let rgba = (top..top + height).flat_map(|y| {
            let at = ((y * self.width + left) * 4) as usize;
            self.rgba[at..at + (width * 4) as usize].to_vec()
        });
        Picture { width, height, rgba: rgba.collect() }
    }

    /// How far off each pixel is from `other`'s
    fn off(&self, other: &Picture) -> Vec<u8> {
        self.rgba.chunks_exact(4).zip(other.rgba.chunks_exact(4)).map(|(a, b)| (0..4).map(|c| a[c].abs_diff(b[c])).max().unwrap()).collect()
    }

    pub fn apart(&self, other: &Picture, by: u8) -> Apart {
        assert_eq!((self.width, self.height), (other.width, other.height), "the pictures aren't the same size");
        let (w, h) = (self.width as usize, self.height as usize);
        let off = self.off(other);
        let mut apart = Apart { of: off.len(), ..Apart::default() };
        let mut sum = 0u64;
        for (i, &d) in off.iter().enumerate() {
            sum += d as u64;
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            if d > apart.worst.0 {
                apart.worst = (d, x, y);
            }
            if d > by {
                apart.pixels += 1;
                let around = apart.around.get_or_insert((x, y, x, y));
                *around = (around.0.min(x), around.1.min(y), around.2.max(x), around.3.max(y));
            }
        }
        apart.mean = sum as f64 / off.len().max(1) as f64;
        // A line's pixels are off by more than those on both sides of it,
        // which an edge drawn a little otherwise is too, but for few pixels
        // in a row
        let at = |x: usize, y: usize| off[y * w + x];
        let mut run = |length: &mut usize, on: bool, x: usize, y: usize, level: bool| {
            *length = if on { *length + 1 } else { 0 };
            if *length > apart.line.0 {
                apart.line = match level {
                    true => (*length, (x + 1 - *length) as u32, y as u32, true),
                    false => (*length, x as u32, (y + 1 - *length) as u32, false),
                };
            }
        };
        let stands_out = |(x, y): (usize, usize), before: Option<(usize, usize)>, after: Option<(usize, usize)>| {
            let d = at(x, y);
            let here = other.at(x as u32, y as u32);
            d > LINE
                && [before, after].into_iter().flatten().all(|(x, y)| {
                    let beside = other.at(x as u32, y as u32);
                    at(x, y) <= d / 2 && (0..4).all(|c| beside[c].abs_diff(here[c]) <= FLAT)
                })
        };
        for y in 0..h {
            let mut length = 0;
            for x in 0..w {
                run(&mut length, stands_out((x, y), (y > 0).then(|| (x, y - 1)), (y + 1 < h).then(|| (x, y + 1))), x, y, true);
            }
        }
        for x in 0..w {
            let mut length = 0;
            for y in 0..h {
                run(&mut length, stands_out((x, y), (x > 0).then(|| (x - 1, y)), (x + 1 < w).then(|| (x + 1, y))), x, y, false);
            }
        }
        apart
    }

    /// In squares of 10 pixels, the average of each, as zooming shows what's
    /// drawn at another zoom for a moment, softer
    pub fn coarse(&self) -> Picture {
        const SIDE: u32 = 10;
        let (width, height) = (self.width / SIDE, self.height / SIDE);
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0u32; 4];
                for (dx, dy) in (0..SIDE).flat_map(|dy| (0..SIDE).map(move |dx| (dx, dy))) {
                    let p = self.at(x * SIDE + dx, y * SIDE + dy);
                    (0..4).for_each(|c| sum[c] += p[c] as u32);
                }
                rgba.extend(sum.map(|s| (s / (SIDE * SIDE)) as u8));
            }
        }
        Picture { width, height, rgba }
    }

    /// Where it differs from `other`, over it faded, brighter the more it
    /// does
    pub fn differences(&self, other: &Picture) -> Picture {
        let off = self.off(other);
        let rgba = other.rgba.chunks_exact(4).zip(&off).flat_map(|(p, &d)| {
            if d == 0 {
                let gray = 225 + ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3 * 30 / 255) as u8;
                return [gray, gray, gray, 255];
            }
            // One level off already shows
            let strong = (80 + d as u32 * 6).min(255) as u8;
            [255, 255 - strong, 255 - strong, 255]
        });
        Picture { width: self.width, height: self.height, rgba: rgba.collect() }
    }
}
