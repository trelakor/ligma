//! Small images of files with thousands of them, many to a texture. The GPU
//! keeps a texture in blocks of 32 pixels square, its smaller copies in more,
//! so one of 37 pixels alone took three times what's in it, in all hundreds
//! of megabytes. Vello copies them from there into its atlas. Skia can't draw
//! from part of a texture, so the few it draws are taken out again, see
//! `wants_alone`

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

use super::fast::{HashMap, HashSet};

/// How wide and high each sheet is: 1 MiB, with nothing left over
const SIDE: u32 = 512;
/// The longest side of an image that's put in one
const LONGEST: u32 = 96;
/// Fewest sheets `Sheets::gather` empties
const GATHER_FROM: usize = 4;
/// How long after an image is let go of its place is given to another, and a
/// sheet with none goes. The GPU may be drawing from it yet, and one that
/// takes 2 seconds over anything is reset by Windows
const LEFT: Duration = Duration::from_secs(3);

/// Images Skia is to draw, so they're to be in textures of their own
static ALONE: Mutex<Vec<String>> = Mutex::new(Vec::new());
static ANY_ALONE: AtomicBool = AtomicBool::new(false);
/// Whether no images are put in sheets
#[cfg(test)]
pub static NONE: AtomicBool = AtomicBool::new(false);

struct Sheet {
    texture: ID3D12Resource,
    /// How wide and high each place in it is
    place: (u32, u32),
    free: Vec<u16>,
    /// Those let go of, and when
    left: VecDeque<(Instant, u16)>,
    used: usize,
    /// Those in it are to be put in others, see `Sheets::gather`
    leaving: bool,
}

// D3D12's are free-threaded
unsafe impl Send for Sheet {}

type All = Arc<Mutex<Vec<Option<Sheet>>>>;

/// Those of each device, by where it is
static SHARED: Mutex<Vec<(usize, Weak<Mutex<Vec<Option<Sheet>>>>)>> = Mutex::new(Vec::new());

/// Those of a device, the same for all that put images in them
pub struct Sheets {
    device: ID3D12Device,
    all: All,
}

/// An image in a sheet, with its smaller copies beside it
pub struct Cell {
    all: All,
    sheet: usize,
    slot: u16,
    pub texture: ID3D12Resource,
    at: (u32, u32),
    pub size: (u32, u32),
    pub levels: u32,
}

unsafe impl Send for Cell {}
unsafe impl Sync for Cell {}

impl Drop for Cell {
    fn drop(&mut self) {
        let mut all = self.all.lock().unwrap();
        if let Some(sheet) = all[self.sheet].as_mut() {
            sheet.used -= 1;
            sheet.left.push_back((Instant::now(), self.slot));
        }
    }
}

/// How big level `level` of an image `size` big is
fn level_size(size: (u32, u32), level: u32) -> (u32, u32) {
    ((size.0 >> level).max(1), (size.1 >> level).max(1))
}

/// How big an image with its smaller copies is: those one under another to
/// the right of it
fn whole((w, h): (u32, u32), levels: u32) -> (u32, u32) {
    let under: u32 = (1..levels).map(|level| level_size((w, h), level).1).sum();
    (w + if levels > 1 { level_size((w, h), 1).0 } else { 0 }, h.max(under))
}

impl Cell {
    /// Where level `level` is in the sheet, and how big
    pub fn level(&self, level: u32) -> ((u32, u32), (u32, u32)) {
        let size = level_size(self.size, level);
        let above: u32 = (1..level).map(|level| level_size(self.size, level).1).sum();
        let at = if level == 0 { self.at } else { (self.at.0 + self.size.0, self.at.1 + above) };
        (at, size)
    }
}

/// Whether an image `size` big goes in a sheet: only with thousands, which
/// have them kept smaller than others, see `run::floor_of`
pub fn wants((w, h): (u32, u32)) -> bool {
    #[cfg(test)]
    if NONE.load(Ordering::Relaxed) {
        return false;
    }
    w.max(h) <= LONGEST && super::run::kept_smaller()
}

/// Image `key` is one Skia is to draw
pub fn wants_alone(key: &str) {
    let mut alone = ALONE.lock().unwrap();
    if !alone.iter().any(|had| had == key) {
        alone.push(key.to_string());
    }
    ANY_ALONE.store(true, Ordering::Release);
}

/// Those `wants_alone` was told of since the last time
pub fn take_alone() -> Vec<String> {
    if !ANY_ALONE.swap(false, Ordering::Acquire) {
        return Vec::new();
    }
    std::mem::take(&mut *ALONE.lock().unwrap())
}

impl Sheets {
    pub fn new(device: &ID3D12Device) -> Self {
        let mut shared = SHARED.lock().unwrap();
        shared.retain(|(_, all)| all.strong_count() > 0);
        let at = device.as_raw() as usize;
        let all = shared.iter().filter(|(of, _)| *of == at).find_map(|(_, all)| all.upgrade()).unwrap_or_else(|| {
            let all = All::default();
            shared.push((at, Arc::downgrade(&all)));
            all
        });
        Self { device: device.clone(), all }
    }

    /// Room for an image `size` big and its smaller copies, `levels` in all.
    /// Its texture is always in the common state, from which copies on any
    /// queue take it and leave it, those of others in it at once too
    pub fn place(&self, size: (u32, u32), levels: u32) -> Option<Arc<Cell>> {
        let (w, h) = whole(size, levels);
        // In steps, for those nearly as big to share theirs
        let step = |side: u32| if side <= 32 { side.next_multiple_of(4) } else { side.next_multiple_of(8) };
        let place = (step(w), step(h));
        if place.0 > SIDE || place.1 > SIDE {
            return None;
        }
        let across = SIDE / place.0;
        let mut all = self.all.lock().unwrap();
        // The fullest, for the others to empty
        let room = |sheet: &Sheet| sheet.place == place && !sheet.leaving && (!sheet.free.is_empty() || sheet.left.front().is_some_and(|(at, _)| at.elapsed() > LEFT));
        let found = all.iter().enumerate().filter_map(|(index, sheet)| Some((index, sheet.as_ref().filter(|sheet| room(sheet))?.used))).max_by_key(|(_, used)| *used);
        let index = match found {
            Some((index, _)) => index,
            None => {
                let texture = self.make().map_err(|error| log::warn!("native renderer: a sheet of images: {error}")).ok()?;
                let sheet = Sheet { texture, place, free: (0..(across * (SIDE / place.1)) as u16).rev().collect(), left: VecDeque::new(), used: 0, leaving: false };
                match all.iter().position(Option::is_none) {
                    Some(index) => {
                        all[index] = Some(sheet);
                        index
                    }
                    None => {
                        all.push(Some(sheet));
                        all.len() - 1
                    }
                }
            }
        };
        let sheet = all[index].as_mut()?;
        let slot = sheet.free.pop().or_else(|| sheet.left.pop_front().map(|(_, slot)| slot))?;
        sheet.used += 1;
        let at = (slot as u32 % across * place.0, slot as u32 / across * place.1);
        Some(Arc::new(Cell { all: self.all.clone(), sheet: index, slot, texture: sheet.texture.clone(), at, size, levels }))
    }

    fn make(&self) -> windows::core::Result<ID3D12Resource> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: SIDE as u64,
            Height: SIDE,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            // One's copied into it as others in it are copied from
            Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        unsafe { self.device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }?;
        let made = made.ok_or_else(windows::core::Error::empty)?;
        let _ = unsafe { made.SetName(windows::core::w!("Ligma images")) };
        Ok(made)
    }

    /// The sheets those in are to be put in others from, by their textures, for
    /// them to go: the emptiest, where enough would
    pub fn gather(&self) -> HashSet<usize> {
        let mut all = self.all.lock().unwrap();
        all.iter_mut().flatten().for_each(|sheet| sheet.leaving = false);
        let mut kinds: HashMap<(u32, u32), Vec<&mut Sheet>> = HashMap::default();
        for sheet in all.iter_mut().flatten().filter(|sheet| sheet.used > 0) {
            kinds.entry(sheet.place).or_default().push(sheet);
        }
        let spare = |place: &(u32, u32), sheets: &[&mut Sheet]| {
            let used: usize = sheets.iter().map(|sheet| sheet.used).sum();
            sheets.len() - used.div_ceil((SIDE / place.0 * (SIDE / place.1)) as usize)
        };
        let (held, going) = kinds.iter().fold((0, 0), |(held, going), (place, sheets)| (held + sheets.len(), going + spare(place, sheets)));
        let mut from = HashSet::default();
        if going < GATHER_FROM.max(held / 8) {
            return from;
        }
        for (place, sheets) in &mut kinds {
            let going = spare(place, sheets);
            sheets.sort_by_key(|sheet| sheet.used);
            for sheet in &mut sheets[..going] {
                sheet.leaving = true;
                from.insert(sheet.texture.as_raw() as usize);
            }
        }
        from
    }

    /// How many sheets there are, and images in them
    pub fn held(&self) -> (usize, usize) {
        self.all.lock().unwrap().iter().flatten().fold((0, 0), |(sheets, images), sheet| (sheets + 1, images + sheet.used))
    }

    /// Frees those with no images left, once the GPU's done with them
    pub fn tidy(&self) {
        let mut all = self.all.lock().unwrap();
        for sheet in all.iter_mut() {
            if sheet.as_ref().is_some_and(|sheet| sheet.used == 0 && sheet.left.back().is_none_or(|(at, _)| at.elapsed() > LEFT)) {
                *sheet = None;
            }
        }
    }
}

/// How many sheets there are, and images in them
#[cfg(test)]
pub fn held() -> (usize, usize) {
    let shared: Vec<_> = SHARED.lock().unwrap().iter().filter_map(|(_, all)| all.upgrade()).collect();
    shared.iter().fold((0, 0), |sum, all| all.lock().unwrap().iter().flatten().fold(sum, |(sheets, images), sheet| (sheets + 1, images + sheet.used)))
}

/// The sheet `cell` is in, for a copy to or from it
pub fn location(cell: &Cell) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // Borrowed, not dropped
        pResource: unsafe { std::mem::transmute_copy(&cell.texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    }
}

/// Which of the keys is one to be drawn alone, kept for as long as the file is
pub type Alone = HashSet<String>;

#[cfg(test)]
mod tests {
    use super::*;

    /// No level of an image is over another, and all are within its place
    #[test]
    fn levels_apart() {
        for size in [(37, 37), (37, 28), (75, 56), (5, 90), (90, 5), (1, 1), (64, 2), (33, 96)] {
            let levels = 32 - u32::max(size.0, size.1).leading_zeros();
            let (w, h) = whole(size, levels);
            let mut taken = vec![false; (w * h) as usize];
            let mut above = 0;
            for level in 0..levels {
                let (lw, lh) = level_size(size, level);
                let (x, y) = if level == 0 { (0, 0) } else { (size.0, above) };
                above += if level == 0 { 0 } else { lh };
                for at in (y..y + lh).flat_map(|y| (x..x + lw).map(move |x| (x, y))) {
                    assert!(at.0 < w && at.1 < h, "{size:?} level {level} past its place {w}x{h}");
                    assert!(!std::mem::replace(&mut taken[(at.1 * w + at.0) as usize], true), "{size:?} level {level} over another");
                }
            }
        }
    }
}
