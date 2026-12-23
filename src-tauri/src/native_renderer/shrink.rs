//! Images halved as Figma halves them, and PNGs halved as they're decoded, a
//! row at a time, so one shown small is never whole in memory: a 4096 pixel
//! wide one took 64 MB, and most of its time went to memory out of reach of
//! the processor's caches

use image::RgbaImage;
use png::{BitDepth, ColorType, Transformations};

/// `image` half the size, each pixel the mean of 2 by 2, weighted by alpha
pub fn halve(image: &RgbaImage) -> RgbaImage {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let (half_w, half_h) = ((w / 2).max(1), (h / 2).max(1));
    let mut half = vec![0; half_w * half_h * 4];
    let row = |y: usize| &image.as_raw()[y.min(h - 1) * w * 4..][..w * 4];
    for (y, out) in half.chunks_exact_mut(half_w * 4).enumerate() {
        halve_rows(row(y * 2), row(y * 2 + 1), out);
    }
    RgbaImage::from_raw(half_w as u32, half_h as u32, half).unwrap()
}

/// Two rows made one half as wide
fn halve_rows(upper: &[u8], lower: &[u8], out: &mut [u8]) {
    if upper.len() == 4 {
        let doubled = |row: &[u8]| [row, row].concat();
        return halve_rows(&doubled(upper), &doubled(lower), out);
    }
    // In blocks, as those all opaque, most of them, need no dividing
    for ((upper, lower), out) in upper.chunks(128).zip(lower.chunks(128)).zip(out.chunks_mut(64)) {
        let opaque = upper.chunks_exact(4).zip(lower.chunks_exact(4)).fold(255, |all, (a, b)| all & a[3] & b[3]) == 255;
        for ((a, b), out) in upper.chunks_exact(8).zip(lower.chunks_exact(8)).zip(out.chunks_exact_mut(4)) {
            if opaque {
                for c in 0..4 {
                    out[c] = ((a[c] as u16 + a[c + 4] as u16 + b[c] as u16 + b[c + 4] as u16 + 2) >> 2) as u8;
                }
                continue;
            }
            let alpha = [a[3] as u32, a[7] as u32, b[3] as u32, b[7] as u32];
            let sum: u32 = alpha.iter().sum();
            if sum == 0 {
                out.fill(0);
                continue;
            }
            for c in 0..3 {
                out[c] = ((a[c] as u32 * alpha[0] + a[c + 4] as u32 * alpha[1] + b[c] as u32 * alpha[2] + b[c + 4] as u32 * alpha[3] + sum / 2) / sum) as u8;
            }
            out[3] = ((sum + 2) / 4) as u8;
        }
    }
}

/// An image being halved as its rows come
struct Halving {
    height: usize,
    /// Rows that came
    rows: usize,
    /// The upper row of the two one's made of
    upper: Vec<u8>,
    out: Vec<u8>,
}

/// `row` halved through `halvings`, and what comes of it added to `done`
fn feed(halvings: &mut [Halving], row: &[u8], done: &mut Vec<u8>) {
    let Some((halving, rest)) = halvings.split_first_mut() else {
        done.extend_from_slice(row);
        return;
    };
    let y = halving.rows;
    halving.rows += 1;
    if halving.height == 1 {
        halve_rows(row, row, &mut halving.out);
    } else if y % 2 == 0 {
        halving.upper.copy_from_slice(row);
        return;
    } else {
        halve_rows(&halving.upper, row, &mut halving.out);
    }
    feed(rest, &halving.out, done);
}

/// PNG `bytes` halved as many times as `halved` has it for its size, with
/// that size and count, the same as decoding it whole and halving that. None
/// where it can't be, to be decoded whole
pub fn png(bytes: &[u8], halved: impl Fn((u32, u32)) -> u32) -> Option<(RgbaImage, (u32, u32), u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let size = (reader.info().width, reader.info().height);
    // Its rows don't come in order
    if reader.info().interlaced {
        return None;
    }
    let count = halved(size);
    if count == 0 {
        return None;
    }
    let (mut w, mut h) = (size.0 as usize, size.1 as usize);
    let mut halvings = Vec::new();
    for _ in 0..count {
        let half = (w / 2).max(1);
        halvings.push(Halving { height: h, rows: 0, upper: vec![0; w * 4], out: vec![0; half * 4] });
        (w, h) = (half, (h / 2).max(1));
    }
    let mut done = Vec::with_capacity(w * h * 4);
    let mut rgba = vec![255; size.0 as usize * 4];
    let format = reader.output_color_type();
    // As the image crate has 16 bits a channel in 8
    let high = |two: &[u8]| ((u16::from_be_bytes([two[0], two[1]]) as u32 + 128) / 257) as u8;
    while let Some(row) = reader.next_row().ok()? {
        let row = row.data();
        let texels = rgba.chunks_exact_mut(4);
        match format {
            (ColorType::Rgba, BitDepth::Eight) => {
                feed(&mut halvings, row, &mut done);
                continue;
            }
            (ColorType::Rgb, BitDepth::Eight) => texels.zip(row.chunks_exact(3)).for_each(|(to, from)| to[..3].copy_from_slice(from)),
            (ColorType::Grayscale, BitDepth::Eight) => texels.zip(row).for_each(|(to, from)| to[..3].fill(*from)),
            (ColorType::GrayscaleAlpha, BitDepth::Eight) => texels.zip(row.chunks_exact(2)).for_each(|(to, from)| to.copy_from_slice(&[from[0], from[0], from[0], from[1]])),
            (ColorType::Rgba, BitDepth::Sixteen) => texels.zip(row.chunks_exact(8)).for_each(|(to, from)| (0..4).for_each(|c| to[c] = high(&from[c * 2..]))),
            (ColorType::Rgb, BitDepth::Sixteen) => texels.zip(row.chunks_exact(6)).for_each(|(to, from)| (0..3).for_each(|c| to[c] = high(&from[c * 2..]))),
            _ => return None,
        }
        feed(&mut halvings, &rgba, &mut done);
    }
    Some((RgbaImage::from_raw(w as u32, h as u32, done)?, size, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgba};

    /// Halved plainly
    fn plain(image: &RgbaImage) -> RgbaImage {
        RgbaImage::from_fn((image.width() / 2).max(1), (image.height() / 2).max(1), |x, y| {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = image.get_pixel((x * 2 + dx).min(image.width() - 1), (y * 2 + dy).min(image.height() - 1));
                (0..3).for_each(|c| sum[c] += p[c] as u32 * p[3] as u32);
                sum[3] += p[3] as u32;
            }
            if sum[3] == 0 {
                return Rgba([0; 4]);
            }
            let color = |c: usize| ((sum[c] + sum[3] / 2) / sum[3]) as u8;
            Rgba([color(0), color(1), color(2), ((sum[3] + 2) / 4) as u8])
        })
    }

    /// Every kind of PNG, at odd sizes too, is halved as it's decoded into
    /// just what decoding it whole and halving that makes
    #[test]
    fn halves_as_it_decodes() {
        for (w, h) in [(1, 1), (1, 9), (9, 1), (2, 2), (67, 41), (300, 7), (131, 260)] {
            // Opaque to the left, clear in the middle and in between right
            let whole = image::ImageBuffer::from_fn(w, h, |x, y| {
                let noise = |k: u32| (x.wrapping_mul(7919 + k) ^ y.wrapping_mul(104729 * (k + 1))).wrapping_mul(2654435761) as u16;
                let alpha = [u16::MAX, 0, noise(4)][(x * 3 / w) as usize];
                Rgba([noise(1), noise(2), noise(3), alpha])
            });
            let whole = DynamicImage::ImageRgba16(whole);
            for kind in [whole.to_rgba8().into(), whole.to_rgb8().into(), whole.to_luma8().into(), whole.to_luma_alpha8().into(), whole.to_rgb16().into(), whole.clone()] {
                let kind: DynamicImage = kind;
                let mut bytes = Vec::new();
                kind.write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png).unwrap();
                let mut expected = image::load_from_memory(&bytes).unwrap().to_rgba8();
                assert!(png(&bytes, |_| 0).is_none());
                for count in 1..5 {
                    let before = expected;
                    expected = plain(&before);
                    assert!(halve(&before) == expected, "{w}x{h} {:?} halved", kind.color());
                    let (image, size, halved) = png(&bytes, |_| count).unwrap();
                    assert!((size, halved) == ((w, h), count) && image == expected, "{w}x{h} {:?} decoded halved {count} times", kind.color());
                }
            }
        }
    }

    /// One cut short is left to be decoded whole, which says what's wrong
    #[test]
    fn leaves_broken_ones() {
        let mut bytes = Vec::new();
        DynamicImage::new_rgba8(200, 200).write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png).unwrap();
        assert!(png(&bytes, |_| 1).is_some());
        assert!(png(&bytes[..bytes.len() / 2], |_| 1).is_none());
        assert!(png(b"not one", |_| 1).is_none());
    }
}
