//! Image fills' original bytes, and small copies of them, on disk by the
//! SHA-1 of the original that Figma names them by, so they're had without the
//! page. Asked of it, each read holds Figma's frames up, and waits on Figma to
//! download it, some 0.9 s for each of a file's 1,900 images and 12 at a time:
//! three minutes each time it was opened. WebView2's own cache doesn't hold a
//! file's 2 GB of them. Kept between runs, those used longest ago going past
//! `MOST`

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// Bytes kept at most, and of the disk's free space no more than a quarter.
/// The copies `keep_at` keeps come out of half as much of their own, as
/// they'd push out originals, which take far longer to have again
const MOST: u64 = 4 << 30;
/// Bytes added since the last look at how much is kept before the next
const LOOK_EVERY: u64 = 512 << 20;

/// Characters of each hash `known` gives, enough to tell them apart
const KNOWN_BY: usize = 12;

static ADDED: AtomicU64 = AtomicU64::new(0);

fn dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let temp = std::env::temp_dir();
        if cfg!(test) {
            let dir = temp.join(format!("ligma-test-images-{}", std::process::id()));
            std::fs::create_dir_all(&dir).ok()?;
            return Some(dir);
        }
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("dev.ligma.client").join("native-images");
        std::fs::create_dir_all(&dir).ok()?;
        let tidied = dir.clone();
        let _ = std::thread::Builder::new().name("native-image-store".into()).spawn(move || {
            // Where earlier versions kept them while they ran
            for entry in std::fs::read_dir(&temp).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with("ligma-originals-") {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
            tidy(&tidied, most(&tidied));
        });
        Some(dir)
    })
    .as_deref()
}

/// Where image `hash`'s original bytes are, or would be
pub fn path(hash: &str) -> Option<PathBuf> {
    (!hash.is_empty() && hash.bytes().all(|c| c.is_ascii_alphanumeric())).then(|| dir().map(|dir| dir.join(hash))).flatten()
}

/// Times an image is halved at most in copies kept of it
const LEVELS: u32 = 8;

/// Where a copy of image `hash` halved `level` times is
fn path_at(hash: &str, level: u32) -> Option<PathBuf> {
    path(hash).filter(|_| level < LEVELS).map(|path| path.with_extension(format!("at{level}")))
}

/// Keeps image `hash`'s original bytes, if they aren't yet
pub fn keep(hash: &str, bytes: &[u8]) {
    write(path(hash), bytes);
}

/// `keep` on a thread of its own, as the page hands them over on the main
/// thread
pub fn keep_soon(hash: &str, bytes: Vec<u8>) {
    static TO: OnceLock<std::sync::mpsc::Sender<(String, Vec<u8>)>> = OnceLock::new();
    let to = TO.get_or_init(|| {
        let (send, receive) = std::sync::mpsc::channel::<(String, Vec<u8>)>();
        let _ = std::thread::Builder::new().name("native-image-keep".into()).spawn(move || {
            for (hash, bytes) in receive {
                keep(&hash, &bytes);
            }
        });
        send
    });
    let _ = to.send((hash.to_string(), bytes));
}

/// And a copy of it halved `level` times
pub fn keep_at(hash: &str, level: u32, bytes: &[u8]) {
    write(path_at(hash, level), bytes);
}

pub fn read_at(hash: &str, level: u32) -> Option<Vec<u8>> {
    std::fs::read(path_at(hash, level)?).ok()
}

fn write(path: Option<PathBuf>, bytes: &[u8]) {
    let Some(path) = path.filter(|path| !path.exists()) else { return };
    // Written whole before it's there to be read, each writer's apart
    static PARTS: AtomicU64 = AtomicU64::new(0);
    let part = path.with_extension(format!("part-{}-{}", std::process::id(), PARTS.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&part, bytes).is_err() || std::fs::rename(&part, &path).is_err() {
        let _ = std::fs::remove_file(&part);
        return;
    }
    if ADDED.fetch_add(bytes.len() as u64, Ordering::Relaxed) + bytes.len() as u64 > LOOK_EVERY {
        ADDED.store(0, Ordering::Relaxed);
        if let Some(dir) = dir() {
            tidy(dir, most(dir));
        }
    }
}

/// All that's kept of image `hash`
fn all(hash: &str) -> impl Iterator<Item = PathBuf> {
    let (path, copies) = (path(hash), hash.to_string());
    path.clone().map(|path| path.with_extension("small")).into_iter().chain((0..LEVELS).filter_map(move |level| path_at(&copies, level))).chain(path)
}

pub fn read(hash: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path(hash)?).ok()?;
    used(hash);
    Some(bytes)
}

pub fn forget(hash: &str) {
    for path in all(hash) {
        let _ = std::fs::remove_file(path);
    }
}

/// Marks image `hash` used now, once each run, as when a file was last read
/// isn't kept by Windows
pub fn used(hash: &str) {
    static USED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    if !USED.lock().unwrap().get_or_insert_default().insert(hash.to_string()) {
        return;
    }
    for path in all(hash) {
        if let Ok(file) = std::fs::File::options().write(true).open(path) {
            let _ = file.set_modified(SystemTime::now());
        }
    }
}

/// The start of the hash of each image kept, one after another, for page.js
/// to have Ligma answer Figma's own downloads of them
pub fn known() -> String {
    let mut known = String::new();
    for entry in dir().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if let Some(name) = name.to_str().filter(|name| name.len() == 40 && name.bytes().all(|c| c.is_ascii_hexdigit())) {
            known.push_str(&name[..KNOWN_BY]);
        }
    }
    known
}

/// Bytes to keep of those in `dir`, by the room on its disk
fn most(dir: &Path) -> u64 {
    let wide = windows::core::HSTRING::from(dir);
    let mut free = 0;
    match unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&wide, Some(&mut free), None, None) } {
        Ok(()) => MOST.min((free + size(dir)) / 4),
        Err(_) => MOST,
    }
}

fn files(dir: &Path) -> impl Iterator<Item = (PathBuf, u64, SystemTime)> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|entry| {
        let about = entry.metadata().ok()?;
        Some((entry.path(), about.len(), about.modified().ok()?))
    })
}

fn size(dir: &Path) -> u64 {
    files(dir).map(|(_, bytes, _)| bytes).sum()
}

fn is_copy(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.to_string_lossy().starts_with("at"))
}

fn tidy(dir: &Path, most: u64) {
    let (copies, rest) = files(dir).partition(|(path, ..)| is_copy(path));
    trim(rest, most);
    trim(copies, most / 2);
}

/// Lets go of those of `all` used longest ago till there's `most` or less,
/// and then some, so it isn't at it each time one's added
fn trim(mut all: Vec<(PathBuf, u64, SystemTime)>, most: u64) {
    let mut held: u64 = all.iter().map(|(_, bytes, _)| bytes).sum();
    if held <= most {
        return;
    }
    all.sort_by_key(|(.., used)| *used);
    for (path, bytes, _) in all {
        if held <= most / 10 * 9 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            held -= bytes;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn keeps_reads_and_forgets() {
        let hash = "00112233445566778899aabbccddeeff00112233";
        keep(hash, b"an image");
        assert_eq!(read(hash).as_deref(), Some(&b"an image"[..]));
        assert!(known().contains(&hash[..KNOWN_BY]));
        forget(hash);
        assert_eq!(read(hash), None);
        assert!(!known().contains(&hash[..KNOWN_BY]));
        // Never outside its folder
        assert_eq!(path("../settings"), None);
        assert_eq!(path(""), None);
    }

    #[test]
    fn those_used_longest_ago_go() {
        let dir = std::env::temp_dir().join(format!("ligma-test-tidy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for age in 0..20u64 {
            let (age, path) = (age % 10, dir.join(if age < 10 { format!("{age}") } else { format!("{}.at1", age % 10) }));
            std::fs::write(&path, vec![0; 100]).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(SystemTime::now() - Duration::from_secs(60 * age)).unwrap();
        }
        tidy(&dir, 2000);
        assert_eq!(size(&dir), 2000);
        tidy(&dir, 500);
        let mut left: Vec<String> = files(&dir).map(|(path, ..)| path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, ["0", "0.at1", "1", "1.at1", "2", "3"]);
    }
}
