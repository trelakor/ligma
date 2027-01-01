//! What an image's file tells of how it's shown besides its pixels: which way
//! up a photo was taken, and the colors it's in. Figma has the browser decode
//! images, which turns them the way they're told, and has a JPEG's colors as
//! they are in sRGB. A PNG's profile it leaves alone

use std::sync::Arc;

use image::metadata::Orientation;
use image::{DynamicImage, RgbaImage};
use moxcms::{ColorProfile, DataColorSpace, Layout, Transform8BitExecutor, TransformOptions};

/// An image as `run::decode` has it: its pixels, how big it is whole, and how
/// many times it's been halved
type Decoded = (RgbaImage, (u32, u32), u32);

pub struct Told {
    turned: Orientation,
    /// Out of the colors it's in, unless that's sRGB
    colors: Option<Arc<Transform8BitExecutor>>,
    /// How wide it is as it's shown for each pixel it's wide in the file
    wider: f64,
    /// Turned, and with a side that leaves a pixel over as it's halved: of an
    /// edge that's another by whether it's turned first, as Figma does
    uneven: bool,
}

impl Told {
    pub fn of(bytes: &[u8]) -> Told {
        let told = if bytes.starts_with(&[0xff, 0xd8]) { of_jpeg(bytes) } else { of_png(bytes) }.unwrap_or_default();
        let turned = told.exif.and_then(Orientation::from_exif_chunk).unwrap_or(Orientation::NoTransforms);
        let (w, h) = told.size;
        let wider = if on_its_side(turned) && w > 0 { h as f64 / w as f64 } else { 1.0 };
        let uneven = turned != Orientation::NoTransforms && (w % 8 != 0 || h % 8 != 0);
        Told { turned, colors: into_srgb(&told.profile), wider, uneven }
    }

    pub fn is_turned(&self) -> bool {
        self.turned != Orientation::NoTransforms
    }

    /// How wide it's shown in the file's pixels, where it's shown `width` wide,
    /// or as wide as it comes where it isn't to be halved before it's turned
    pub fn width(&self, width: f64) -> f64 {
        if self.uneven {
            f64::INFINITY
        } else {
            width / self.wider
        }
    }

    /// `decoded` as it's told to be shown. Figma puts a photo in sRGB before it's
    /// made smaller, not after, which differs where pure colors change at every
    /// pixel, and has all of it decoded, three times as long for a big one
    pub fn show(&self, (mut image, original, halved): Decoded) -> Decoded {
        if let Some(colors) = &self.colors {
            // As many as the processor's caches hold
            let mut had = Vec::new();
            for texels in image.chunks_mut(4 << 14) {
                had.clear();
                had.extend_from_slice(texels);
                let _ = colors.transform(&had, texels);
            }
        }
        if !self.is_turned() {
            return (image, original, halved);
        }
        let mut image = DynamicImage::ImageRgba8(image);
        image.apply_orientation(self.turned);
        let original = if on_its_side(self.turned) { (original.1, original.0) } else { original };
        (image.into_rgba8(), original, halved)
    }
}

fn on_its_side(turned: Orientation) -> bool {
    !matches!(turned, Orientation::NoTransforms | Orientation::Rotate180 | Orientation::FlipHorizontal | Orientation::FlipVertical)
}

/// From the colors of `profile` to sRGB, unless they're as good as the same.
/// Those of anything but RGB, as of photos for print, are left as decoded
fn into_srgb(profile: &[u8]) -> Option<Arc<Transform8BitExecutor>> {
    let from = ColorProfile::new_from_slice(profile).ok().filter(|from| from.color_space == DataColorSpace::Rgb)?;
    let colors = from.create_transform_8bit(Layout::Rgba, &ColorProfile::new_srgb(), Layout::Rgba, TransformOptions::default()).ok()?;
    let steps = || (0..=255u8).step_by(51);
    let some: Vec<u8> = steps().flat_map(|r| steps().flat_map(move |g| steps().flat_map(move |b| [r, g, b, 255]))).collect();
    let mut out = vec![0; some.len()];
    colors.transform(&some, &mut out).ok()?;
    some.iter().zip(&out).any(|(a, b)| a.abs_diff(*b) > 1).then_some(colors)
}

#[derive(Default)]
struct Parts<'a> {
    exif: Option<&'a [u8]>,
    profile: Vec<u8>,
    size: (u32, u32),
}

fn of_jpeg(bytes: &[u8]) -> Option<Parts<'_>> {
    let mut parts = Parts::default();
    // Of each part of the profile, which one it is
    let mut profile: Vec<(u8, &[u8])> = Vec::new();
    let mut at = 2;
    while let Some(&[0xff, kind, high, low]) = bytes.get(at..at + 4) {
        // More of them may fill the space before one
        if kind == 0xff {
            at += 1;
            continue;
        }
        let Some(of) = bytes.get(at + 4..at + 2 + u16::from_be_bytes([high, low]) as usize) else { break };
        match kind {
            0xe1 if parts.exif.is_none() => parts.exif = of.strip_prefix(b"Exif\0\0"),
            0xe2 => profile.extend(of.strip_prefix(b"ICC_PROFILE\0").filter(|part| part.len() > 2).map(|part| (part[0], &part[2..]))),
            // The frame, after which there's no more of either
            0xc0..=0xcf if !matches!(kind, 0xc4 | 0xc8 | 0xcc) => {
                if let Some(&[a, b, c, d]) = of.get(1..5) {
                    parts.size = (u16::from_be_bytes([c, d]) as u32, u16::from_be_bytes([a, b]) as u32);
                }
                break;
            }
            0xda => break,
            _ => {}
        }
        at += 2 + u16::from_be_bytes([high, low]) as usize;
    }
    profile.sort_by_key(|(nth, _)| *nth);
    parts.profile = profile.iter().flat_map(|(_, part)| *part).copied().collect();
    Some(parts)
}

fn of_png(bytes: &[u8]) -> Option<Parts<'_>> {
    let mut parts = Parts::default();
    let mut rest = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    while let Some((length, after)) = rest.split_first_chunk::<4>() {
        let length = u32::from_be_bytes(*length) as usize;
        let (kind, after) = after.split_first_chunk::<4>()?;
        let of = after.get(..length)?;
        match kind {
            b"IHDR" => {
                let side = |at: usize| of.get(at..at + 4).map_or(0, |side| u32::from_be_bytes([side[0], side[1], side[2], side[3]]));
                parts.size = (side(0), side(4));
            }
            b"eXIf" => parts.exif = Some(of),
            b"IDAT" => break,
            _ => {}
        }
        rest = after.get(length + 4..)?;
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use image::ImageEncoder;

    use super::*;
    use crate::native_renderer::run::ready;

    /// A photo of `size` as a phone keeps it: turned by `turn` once it's shown
    fn photo((w, h): (u32, u32), turn: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        let pixels = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 90]));
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95).encode_image(&pixels).unwrap();
        let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        exif.extend([turn, 0, 0, 0, 0, 0, 0]);
        let length = (exif.len() as u16 + 2).to_be_bytes();
        bytes.splice(2..2, [0xff, 0xe1].into_iter().chain(length).chain(exif));
        bytes
    }

    /// However small it's kept, a photo on its side is as big as one that's
    /// the same upright, and its original is the size it's shown
    #[test]
    fn on_its_side_as_upright() {
        for width in [2000.0, 700.0, 260.0, 90.0] {
            let (upright, _) = ready(&photo((900, 1600), 1), width, None).unwrap();
            for turn in [5, 6, 7, 8] {
                let (turned, _) = ready(&photo((1600, 900), turn), width, None).unwrap();
                assert_eq!(turned.original, (900, 1600));
                assert_eq!(turned.image.dimensions(), upright.image.dimensions(), "{width} wide, turned by {turn}");
            }
        }
    }

    /// Nor does it lose another edge than one that's upright, where a side has
    /// a pixel over as it's halved
    #[test]
    fn on_its_side_by_odd_sides() {
        let (w, h) = (701, 1023);
        // As `photo` once it's turned by 6, a quarter clockwise
        let upright = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(y * 255 / h) as u8, ((w - 1 - x) * 255 / w) as u8, 90]));
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes).write_image(&upright, w, h, image::ExtendedColorType::Rgb8).unwrap();
        for width in [2000.0, 300.0, 80.0] {
            let [turned, upright] = [photo((h, w), 6), bytes.clone()].map(|bytes| ready(&bytes, width, None).unwrap().0.image);
            assert_eq!(turned.dimensions(), upright.dimensions(), "{width} wide");
            let [turned, upright] = [turned, upright].map(|image| image.peek_pixels().unwrap().bytes().unwrap().to_vec());
            let off = turned.iter().zip(&upright).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 4, "{width} wide: {off} off");
        }
    }

    #[test]
    fn broken_files_tell_nothing() {
        let whole = photo((64, 48), 6);
        assert!(Told::of(&whole).is_turned());
        for length in 0..whole.len().min(80) {
            Told::of(&whole[..length]);
        }
        for at in 2..60 {
            for byte in [0, 1, 0x7f, 0xff] {
                let mut broken = whole.clone();
                broken[at] = byte;
                Told::of(&broken);
            }
        }
        let png = b"\x89PNG\r\n\x1a\n\xff\xff\xff\xffeXIf";
        assert!(!Told::of(png).is_turned());
    }
}
