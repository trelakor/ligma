//! Images halved as Figma halves them, and PNGs halved as they're decoded, a
//! row at a time, so one shown small is never whole in memory: a 4096 pixel
//! wide one took 64 MB, and most of its time went to memory out of reach of
//! the processor's caches

use image::error::{LimitError, LimitErrorKind};
use image::{ColorType as Colors, DynamicImage, ImageDecoder, ImageError, ImageReader, ImageResult, Limits, RgbaImage};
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

/// Whether `bytes` can't be the image `w` by `h` pixels they say they are. A
/// broken one can say it has any number, which memory's taken for before any
/// are read, and with too little left for that the app closes. Photos of 200
/// million come as they were taken, till Figma's made them smaller, but none
/// has a thousand to a byte, nor anything else that's more than Figma keeps
pub fn too_big(bytes: &[u8], (w, h): (u32, u32)) -> bool {
    let pixels = w as u64 * h as u64;
    pixels > (bytes.len() as u64 * 1024).clamp(1 << 26, 1 << 28)
}

/// Image `bytes` decoded whole. One without alpha gets it where it was
/// decoded, as made anew a big photo was in memory almost twice over
pub fn whole(bytes: &[u8]) -> ImageResult<RgbaImage> {
    let mut decoder = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    if too_big(bytes, decoder.dimensions()) {
        return Err(ImageError::Limits(LimitError::from_kind(LimitErrorKind::DimensionError)));
    }
    // As it's held to where it's decoded with nothing said of them
    Limits::default().reserve(decoder.total_bytes())?;
    decoder.set_limits(Limits::default())?;
    let (w, h) = decoder.dimensions();
    let channels = match decoder.color_type() {
        Colors::L8 => 1,
        Colors::La8 => 2,
        Colors::Rgb8 => 3,
        _ => return Ok(DynamicImage::from_decoder(decoder)?.into_rgba8()),
    };
    let texels = w as usize * h as usize;
    let mut pixels = vec![0; texels * 4];
    decoder.read_image(&mut pixels[..texels * channels])?;
    super::texels::to_rgba(&mut pixels, channels);
    Ok(RgbaImage::from_raw(w, h, pixels).unwrap())
}

/// Two rows made one half as wide
fn halve_rows(upper: &[u8], lower: &[u8], out: &mut [u8]) {
    if upper.len() == 4 {
        let doubled = |row: &[u8]| [row, row].concat();
        return halve_rows(&doubled(upper), &doubled(lower), out);
    }
    super::texels::weighted_mean(upper, lower, out);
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

/// `row` halved through `halvings`, and `done` told what comes of it
fn feed(halvings: &mut [Halving], row: &[u8], done: &mut dyn FnMut(&[u8]) -> bool) -> bool {
    let Some((halving, rest)) = halvings.split_first_mut() else { return done(row) };
    let y = halving.rows;
    halving.rows += 1;
    if halving.height == 1 {
        halve_rows(row, row, &mut halving.out);
    } else if y % 2 == 0 {
        halving.upper.copy_from_slice(row);
        return true;
    } else {
        halve_rows(&halving.upper, row, &mut halving.out);
    }
    feed(rest, &halving.out, done)
}

/// PNG `bytes` halved as many times as `halved` has it for its size, with
/// that size and count, the same as decoding it whole and halving that. None
/// where it can't be, to be decoded whole
pub fn png(bytes: &[u8], halved: impl Fn((u32, u32)) -> u32) -> Option<(RgbaImage, (u32, u32), u32)> {
    let mut done = Vec::new();
    let (size, count) = png_rows(bytes, |size| Some(halved(size)).filter(|count| *count > 0), |(w, h), row| {
        done.reserve_exact(if done.is_empty() { w as usize * h as usize * 4 } else { 0 });
        done.extend_from_slice(row);
        true
    })?;
    let (w, h) = halved_by(size, count);
    Some((RgbaImage::from_raw(w, h, done)?, size, count))
}

/// `size` halved `count` times
pub fn halved_by((w, h): (u32, u32), count: u32) -> (u32, u32) {
    ((w >> count).max(1), (h >> count).max(1))
}

/// As `png`, with `each` told every row of it as it's decoded, and how big
/// it's to be, for as long as it says to go on. None too where decoding it
/// whole would find something wrong with it, some rows told or not
pub fn png_rows(bytes: &[u8], halved: impl Fn((u32, u32)) -> Option<u32>, mut each: impl FnMut((u32, u32), &[u8]) -> bool) -> Option<((u32, u32), u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let size = (reader.info().width, reader.info().height);
    // Its rows don't come in order
    if reader.info().interlaced || too_big(bytes, size) {
        return None;
    }
    let count = halved(size)?;
    let mut each = |row: &[u8]| each(halved_by(size, count), row);
    let (mut w, mut h) = (size.0 as usize, size.1 as usize);
    let mut halvings = Vec::new();
    for _ in 0..count {
        let half = (w / 2).max(1);
        halvings.push(Halving { height: h, rows: 0, upper: vec![0; w * 4], out: vec![0; half * 4] });
        (w, h) = (half, (h / 2).max(1));
    }
    let mut rgba = vec![255; size.0 as usize * 4];
    let format = reader.output_color_type();
    // As the image crate has 16 bits a channel in 8
    let high = |two: &[u8]| ((u16::from_be_bytes([two[0], two[1]]) as u32 + 128) / 257) as u8;
    while let Some(row) = reader.next_row().ok()? {
        let row = row.data();
        let texels = rgba.chunks_exact_mut(4);
        match format {
            (ColorType::Rgba, BitDepth::Eight) => {
                if !feed(&mut halvings, row, &mut each) {
                    return None;
                }
                continue;
            }
            (ColorType::Rgb | ColorType::Grayscale | ColorType::GrayscaleAlpha, BitDepth::Eight) => {
                rgba[..row.len()].copy_from_slice(row);
                super::texels::to_rgba(&mut rgba, format.0.samples());
            }
            (ColorType::Rgba, BitDepth::Sixteen) => texels.zip(row.chunks_exact(8)).for_each(|(to, from)| (0..4).for_each(|c| to[c] = high(&from[c * 2..]))),
            (ColorType::Rgb, BitDepth::Sixteen) => texels.zip(row.chunks_exact(6)).for_each(|(to, from)| (0..3).for_each(|c| to[c] = high(&from[c * 2..]))),
            _ => return None,
        }
        if !feed(&mut halvings, &rgba, &mut each) {
            return None;
        }
    }
    // Decoded whole, it's looked at past its rows
    if count == 0 {
        reader.finish().ok()?;
    }
    Some((size, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};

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
                assert!(super::whole(&bytes).unwrap() == expected, "{w}x{h} {:?} decoded whole", kind.color());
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
        assert!(whole(&bytes).is_ok() && whole(&bytes[..bytes.len() / 2]).is_err() && whole(b"not one").is_err());
    }

    /// Photos as phones take them are let through, and ones Figma keeps
    /// however few bytes they take
    #[test]
    fn real_sizes() {
        assert!(!too_big(&vec![0; 12 << 20], (16320, 12240)) && !too_big(&vec![0; 2 << 20], (12000, 9000)));
        assert!(!too_big(&[0; 100], (8192, 8192)) && !too_big(&vec![0; 400_000], (10000, 10000)));
        assert!(too_big(&[0; 5000], (12000, 9000)) && too_big(&vec![0; 12 << 20], (16320, 65535)));
    }

    /// Photos too, whose colors are decoded otherwise
    #[test]
    fn decodes_photos_whole() {
        let photo = DynamicImage::ImageRgb8(image::RgbImage::from_fn(333, 217, |x, y| image::Rgb([(x * 7 + y) as u8, (x ^ y) as u8, (x * y / 9) as u8])));
        for (kind, format) in [(photo.clone(), ImageFormat::Jpeg), (photo.to_luma8().into(), ImageFormat::Jpeg), (photo.clone(), ImageFormat::WebP), (photo.to_rgba8().into(), ImageFormat::Gif)] {
            let mut bytes = Vec::new();
            kind.write_to(&mut std::io::Cursor::new(&mut bytes), format).unwrap();
            assert!(whole(&bytes).unwrap() == image::load_from_memory(&bytes).unwrap().to_rgba8(), "a {format:?} of {:?}", kind.color());
        }
    }
}
