//! Broken image files, cut short or with some of their bytes changed, as a
//! download or a disk may leave them. None may do more than not be drawn

use std::collections::BTreeMap;
use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

use super::{run, shrink};

/// Broken copies tried of each file
const TRIED: u64 = 3000;

/// A file of each kind there is, made up
pub fn files() -> Vec<(&'static str, Vec<u8>)> {
    let made = DynamicImage::from(RgbaImage::from_fn(520, 48, |x, y| {
        Rgba([(x * 3 + y) as u8, (x / 9 * 31 ^ y * 5) as u8, (x * y / 40) as u8, if x < 300 { 255 } else { (x * 7 + y * 11) as u8 }])
    }));
    let written = |image: DynamicImage, format| {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    };
    vec![
        ("clear.png", written(made.clone(), ImageFormat::Png)),
        ("opaque.png", written(made.to_rgb8().into(), ImageFormat::Png)),
        ("gray.png", written(made.to_luma_alpha8().into(), ImageFormat::Png)),
        ("deep.png", written(made.to_rgba16().into(), ImageFormat::Png)),
        ("palette.png", include_bytes!("../../tests/visual/broken/palette.png").to_vec()),
        ("photo.jpg", written(made.to_rgb8().into(), ImageFormat::Jpeg)),
        ("gray.jpg", written(made.to_luma8().into(), ImageFormat::Jpeg)),
        ("progressive.jpg", include_bytes!("../../tests/visual/broken/progressive.jpg").to_vec()),
        ("cmyk.jpg", include_bytes!("../../tests/visual/broken/cmyk.jpg").to_vec()),
        ("still.gif", written(made.clone(), ImageFormat::Gif)),
        ("moving.gif", include_bytes!("../../tests/visual/broken/moving.gif").to_vec()),
        ("lossless.webp", written(made, ImageFormat::WebP)),
        ("lossy.webp", include_bytes!("../../tests/visual/broken/lossy.webp").to_vec()),
        ("alpha.webp", include_bytes!("../../tests/visual/broken/alpha.webp").to_vec()),
        ("moving.webp", include_bytes!("../../tests/visual/broken/moving.webp").to_vec()),
    ]
}

/// PNG `bytes` with its checksums made right again, without which most of
/// what's broken is never looked at
fn checked(bytes: &mut [u8]) {
    let mut at = 8;
    while let Some(length) = bytes.get(at..at + 4).map(|four| u32::from_be_bytes(four.try_into().unwrap()) as usize) {
        let end = at + 8 + length;
        if end + 4 > bytes.len() {
            return;
        }
        let sum = !bytes[at + 4..end].iter().fold(!0u32, |sum, byte| (0..8).fold(sum ^ *byte as u32, |sum, _| sum >> 1 ^ (0xedb88320 & (sum & 1).wrapping_neg())));
        bytes[end..end + 4].copy_from_slice(&sum.to_be_bytes());
        at = end + 4;
    }
}

/// `bytes` saying it's `w` by `h` pixels
pub fn sized(bytes: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    let after = |bytes: &[u8], mark: &[u8]| bytes.windows(mark.len()).position(|at| at == mark).map(|at| at + mark.len());
    if bytes.starts_with(b"\x89PNG") {
        bytes[16..20].copy_from_slice(&w.to_be_bytes());
        bytes[20..24].copy_from_slice(&h.to_be_bytes());
        checked(&mut bytes);
    } else if bytes.starts_with(b"GIF") {
        bytes[6..8].copy_from_slice(&(w as u16).to_le_bytes());
        bytes[8..10].copy_from_slice(&(h as u16).to_le_bytes());
    } else if let Some(at) = after(&bytes, b"VP8X") {
        bytes[at + 8..at + 11].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
        bytes[at + 11..at + 14].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
    } else if let Some(at) = after(&bytes, b"VP8L") {
        let said = u32::from_le_bytes(bytes[at + 5..at + 9].try_into().unwrap()) & !0xfffffff | (w - 1) | (h - 1) << 14;
        bytes[at + 5..at + 9].copy_from_slice(&said.to_le_bytes());
    } else if let Some(at) = after(&bytes, &[0x9d, 0x01, 0x2a]).filter(|_| bytes.starts_with(b"RIFF")) {
        bytes[at..at + 2].copy_from_slice(&(w as u16).to_le_bytes());
        bytes[at + 2..at + 4].copy_from_slice(&(h as u16).to_le_bytes());
    } else {
        let at = after(&bytes, &[0xff, 0xc0]).or(after(&bytes, &[0xff, 0xc2])).unwrap();
        bytes[at + 3..at + 5].copy_from_slice(&(h as u16).to_be_bytes());
        bytes[at + 5..at + 7].copy_from_slice(&(w as u16).to_be_bytes());
    }
    bytes
}

/// `bytes` broken in the way `seed` has it
fn broken(bytes: &[u8], seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e3779b97f4a7c15) | 1;
    let mut next = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 16) as usize % below.max(1)
    };
    let mut made = bytes.to_vec();
    if seed % 4 == 0 {
        made.truncate(next(bytes.len()));
    }
    if seed % 4 != 0 || seed % 8 == 0 {
        for _ in 0..1 + next(6) {
            // Half of them where it's said how the rest is to be read
            let within = if next(2) == 0 { made.len().min(700) } else { made.len() };
            let at = next(within);
            let Some(byte) = made.get_mut(at) else { break };
            *byte = match next(4) {
                0 => next(256) as u8,
                1 => [0, 0xff][next(2)],
                _ => *byte ^ 1 << next(8),
            };
        }
    }
    if seed % 16 == 5 {
        let (from, length, to) = (next(made.len()), next(200), next(made.len()));
        let copied = made[from..(from + length).min(made.len())].to_vec();
        made.splice(to..to, copied);
    }
    if made.starts_with(b"\x89PNG") && seed % 3 != 0 {
        checked(&mut made);
    }
    made
}

/// Broken files of every kind there is, shown at any size, are an error or
/// drawn in part, soon, and never a panic, which closes the app
#[test]
fn never_panics() {
    let files = files();
    let panics = Mutex::new(BTreeMap::<String, (u32, u64)>::new());
    let (slowest, worked) = (Mutex::new((Duration::ZERO, String::new())), Mutex::new(BTreeMap::<&str, u32>::new()));
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let (files, panics, slowest, worked) = (&files, &panics, &slowest, &worked);
            scope.spawn(move || {
                for seed in (thread..TRIED).step_by(4) {
                    for (name, bytes) in files {
                        let bytes = broken(bytes, seed);
                        type Way = fn(&[u8]) -> bool;
                        let ways: [(&str, Way); 5] = [
                            ("small", |bytes| run::ready(bytes, 1.0, None).is_ok()),
                            ("halved", |bytes| run::ready(bytes, 150.0, None).is_ok()),
                            ("whole", |bytes| run::ready(bytes, f64::INFINITY, None).is_ok()),
                            ("rows", |bytes| shrink::png_rows(bytes, |_| Some(0), |_, _| true).is_some()),
                            ("decoded", |bytes| shrink::whole(bytes).is_ok()),
                        ];
                        for (way, act) in ways {
                            let started = Instant::now();
                            match catch_unwind(AssertUnwindSafe(|| act(&bytes))) {
                                Ok(ok) => *worked.lock().unwrap().entry(name).or_default() += ok as u32,
                                Err(error) => {
                                    let said = error.downcast_ref::<String>().cloned().or(error.downcast_ref::<&str>().map(|said| said.to_string())).unwrap_or_default();
                                    panics.lock().unwrap().entry(format!("{name} {way}: {said}")).or_insert((0, seed)).0 += 1;
                                }
                            }
                            let took = started.elapsed();
                            let mut slowest = slowest.lock().unwrap();
                            if took > slowest.0 {
                                *slowest = (took, format!("{name} {way}, {seed}"));
                            }
                        }
                    }
                }
            });
        }
    });
    println!("drawn though broken: {:?}", worked.into_inner().unwrap());
    let slowest = slowest.into_inner().unwrap();
    println!("the slowest: {slowest:?}");
    let panics = panics.into_inner().unwrap();
    assert!(panics.is_empty(), "times and the first seed of each: {panics:#?}");
    assert!(slowest.0 < Duration::from_secs(20), "{slowest:?}");
}

/// There's nothing here to read AVIF with, which Figma has no images in
#[test]
fn no_avif() {
    let bytes = [&b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf"[..], &[0; 400]].concat();
    assert!(run::ready(&bytes, 100.0, None).is_err());
}
