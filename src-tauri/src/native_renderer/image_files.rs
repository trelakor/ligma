//! The files of images Figma's pages have let go of (see image_files.js),
//! read back from Ligma's originals on disk. Nothing's written for it: an
//! image that isn't there stays with the page
//!
//! Off unless `LIGMA_IMAGE_FILES` is set

use crate::native_renderer::fast::HashMap;
use std::fs::File;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::webview2::{Answer, Shared};

/// Memory shared with the page, which a file's given back through, as a
/// response's bytes take 25 ms for each MB. Most in one part, as each takes a
/// trip through the browser: 1 ms, but tens on a busy computer. Of a size
/// nothing else that's shared with a tab has
pub const PART_BYTES: usize = 4 << 20;

/// What a page asks: which of `files`, digests of their bytes by image hash,
/// it can have back
#[derive(serde::Deserialize)]
struct Asked {
    page: String,
    files: HashMap<String, String>,
}

/// A file as looked at for one digest: held open, so nothing writes to it or
/// removes it for as long as the page may want it, or None if it's another
type Held = (String, Option<File>);

/// The page a tab has now, by an ID of its own, and the files it may have
/// let go of
#[derive(Default)]
struct Page {
    id: String,
    files: HashMap<String, Held>,
}

#[derive(Default)]
pub struct Pages(Mutex<HashMap<String, Page>>);

impl Pages {
    /// Answers what tab `tab`'s page asks with the hashes of those held, and
    /// gives the ones to `look` at first, which `path` has, and whether it's
    /// the first this page asks
    fn ask(&self, tab: &str, body: &[u8], path: impl Fn(&str) -> Option<PathBuf>) -> Option<(Vec<u8>, Look, bool)> {
        let asked: Asked = serde_json::from_slice(body).ok()?;
        let mut pages = self.0.lock().unwrap();
        let page = pages.entry(tab.into()).or_default();
        let first = page.id != asked.page;
        if first {
            *page = Page { id: asked.page.clone(), files: HashMap::default() };
        }
        let (mut ready, mut look) = (Vec::new(), Vec::new());
        for (hash, digest) in asked.files {
            match page.files.get(&hash) {
                Some((held, file)) if *held == digest => {
                    if file.is_some() {
                        ready.push(hash);
                    }
                }
                _ => look.extend(path(&hash).map(|path| (hash, digest, path))),
            }
        }
        Some((serde_json::to_vec(&ready).ok()?, Look { tab: tab.into(), page: asked.page, files: look }, first))
    }

    /// Holds those of `look` that are what the page has. Off the main
    /// thread, as it reads them all
    fn hold(&self, look: Look) {
        for (hash, digest, path) in look.files {
            let file = open(&path).filter(|file| whole(file).is_some_and(|bytes| hex(&Sha256::digest(bytes)) == digest));
            let mut pages = self.0.lock().unwrap();
            let Some(page) = pages.get_mut(&look.tab).filter(|page| page.id == look.page) else { return };
            // One held already may be let go of by the page
            if !page.files.get(&hash).is_some_and(|(_, file)| file.is_some()) {
                page.files.insert(hash, (digest, file));
            }
        }
    }

    /// Lets go of those of tabs that aren't `open`. That's asked with nothing
    /// locked, as the main thread waits for this to give a file back
    fn let_go_closed(&self, open: impl Fn(&str) -> bool) {
        let mut gone: Vec<String> = self.0.lock().unwrap().keys().cloned().collect();
        gone.retain(|tab| !open(tab));
        self.0.lock().unwrap().retain(|tab, _| !gone.contains(tab));
    }

    /// The bytes of image `hash` for tab `tab`'s page
    fn read(&self, tab: &str, hash: &str) -> Option<Vec<u8>> {
        whole(self.0.lock().unwrap().get(tab)?.files.get(hash)?.1.as_ref()?)
    }

    /// Those from `at` on, as many as `to` has room for
    fn read_part(&self, tab: &str, hash: &str, at: u64, to: &mut [u8]) -> Option<()> {
        let pages = self.0.lock().unwrap();
        let file = pages.get(tab)?.files.get(hash)?.1.as_ref()?;
        let left = file.metadata().ok()?.len().checked_sub(at)?;
        let len = left.min(to.len() as u64) as usize;
        fill(file, at, &mut to[..len])
    }
}

struct Look {
    tab: String,
    page: String,
    files: Vec<(String, String, PathBuf)>,
}

fn open(path: &Path) -> Option<File> {
    std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(path).ok()
}

fn whole(file: &File) -> Option<Vec<u8>> {
    let mut bytes = vec![0; file.metadata().ok()?.len() as usize];
    fill(file, 0, &mut bytes)?;
    Some(bytes)
}

fn fill(file: &File, from: u64, bytes: &mut [u8]) -> Option<()> {
    let mut at = 0;
    while at < bytes.len() {
        match file.seek_read(&mut bytes[at..], from + at as u64).ok()? {
            0 => return None,
            read => at += read,
        }
    }
    Some(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn pages() -> &'static Pages {
    static PAGES: std::sync::OnceLock<Pages> = std::sync::OnceLock::new();
    PAGES.get_or_init(Pages::default)
}

/// Answers what tab `tab`'s page asks, `path` being where an image's original
/// is once all of it is. The first time, `share` is to share `PART_BYTES`
/// with the page
pub fn ask(tab: &str, body: &[u8], path: impl Fn(&str) -> Option<PathBuf>, share: impl FnOnce()) -> Answer {
    let Some((answer, look, first)) = pages().ask(tab, body, path) else { return Answer::Refused };
    if first {
        share();
    }
    if !look.files.is_empty() {
        std::thread::spawn(move || pages().hold(look));
    }
    Answer::Bytes(answer)
}

/// Gives tab `tab`'s page the file `asked` for: all of it as `<hash>`, or as
/// `<hash>-<number>-<at>` what's from there on in the memory `shared` with it
/// under that number. On the main thread, the only one that lets go of that
pub fn read(tab: &str, asked: &str, shared: impl Fn(u32) -> Option<Shared>) -> Answer {
    let Some((hash, part)) = asked.split_once('-') else {
        return pages().read(tab, asked).map_or(Answer::Refused, Answer::Bytes);
    };
    let put = || {
        let (number, at) = part.split_once('-')?;
        let memory = shared(number.parse().ok()?)?;
        // The page waits for this, so it isn't at it
        let memory = unsafe { std::slice::from_raw_parts_mut(memory.ptr, memory.len) };
        pages().read_part(tab, hash, at.parse().ok()?, memory)
    };
    put().map_or(Answer::Refused, |_| Answer::Taken)
}

/// Tab `tab` is closed, or has another webview
pub fn page_gone(tab: &str) {
    pages().0.lock().unwrap().remove(tab);
}

/// The files of the images in `asked`, one after the other, for tab `tab`'s
/// page to have before it's to wait for them
pub fn read_all(tab: &str, asked: &[u8]) -> Answer {
    let read = |hashes: Vec<String>| hashes.iter().map(|hash| pages().read(tab, hash)).collect::<Option<Vec<_>>>();
    serde_json::from_slice(asked).ok().and_then(read).map_or(Answer::Refused, |files| Answer::Bytes(files.concat()))
}

/// Lets go of those of tabs with no page, asleep ones too
pub fn let_go_closed(open: impl Fn(&str) -> bool) {
    pages().let_go_closed(open);
}

/// Lets go of them all, as Ligma quits
pub fn quit() {
    pages().0.lock().unwrap().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_has_only_the_very_bytes_back_and_nothing_can_take_them() {
        let dir = std::env::temp_dir().join(format!("ligma-image-files-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(dir.join("same"), &bytes).unwrap();
        std::fs::write(dir.join("other"), &bytes[1..]).unwrap();
        let pages = Pages::default();
        let digest = hex(&Sha256::digest(&bytes));
        let ask = |page: &str| {
            let body = serde_json::json!({ "page": page, "files": { "same": digest, "other": digest, "gone": digest } }).to_string();
            let path = |hash: &str| Some(dir.join(hash)).filter(|path| path.exists());
            let (answer, look, _) = pages.ask("tab", body.as_bytes(), path).unwrap();
            let asked = look.files.len();
            pages.hold(look);
            (serde_json::from_slice::<Vec<String>>(&answer).unwrap(), asked)
        };
        assert_eq!(ask("1"), (vec![], 2), "said before it was looked at");
        // Those that aren't the same aren't read again each time
        assert_eq!(ask("1"), (vec!["same".into()], 0));
        assert_eq!(pages.read("tab", "same").as_ref(), Some(&bytes));
        let mut part = [0; 60_000];
        assert_eq!(pages.read_part("tab", "same", 0, &mut part), Some(()));
        assert!(part == bytes[..60_000]);
        assert_eq!(pages.read_part("tab", "same", 60_000, &mut part), Some(()));
        assert!(part[..40_000] == bytes[60_000..], "the rest of it");
        assert_eq!((pages.read_part("tab", "same", 100_001, &mut part), pages.read_part("tab", "other", 0, &mut part)), (None, None));
        assert_eq!((pages.read("tab", "other"), pages.read("tab", "gone"), pages.read("another", "same")), (None, None, None));
        assert!(std::fs::remove_file(dir.join("same")).is_err() && std::fs::write(dir.join("same"), b"x").is_err(), "it could be taken away");
        // The tab's next page has let go of none
        assert_eq!(ask("2"), (vec![], 2));
        // Once the tab's asleep there's no page to have them
        pages.let_go_closed(|tab| tab == "tab");
        assert!(pages.read("tab", "same").is_some());
        pages.let_go_closed(|tab| tab == "another");
        assert!(pages.read("tab", "same").is_none() && std::fs::remove_file(dir.join("same")).is_ok(), "still held");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
