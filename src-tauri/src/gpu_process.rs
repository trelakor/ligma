//! Restarts WebKit's GPU process before the canvas goes blank (macOS only)
//!
//! Every page is drawn by one GPU process, which lives as long as Ligma
//! does. macOS lets a process hold 16,384 IOSurfaces, and WebKit's keeps
//! some it's done with, so after days of use it can run out. From then on
//! nothing new is drawn, which looks like an empty file, and reloading the
//! page doesn't help as the process stays the same
//!
//! Stopping it does: WebKit starts another, and pages draw again by
//! themselves, Figma's canvas included, without reloading or losing
//! anything. So Ligma counts its surfaces, and does that while nobody is
//! using the computer, or sooner if it's about to run out

use std::ffi::c_int;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

/// A few hundred is usual
const MANY: usize = 8_000;
/// So close to the limit that it can't wait for a break
const TOO_MANY: usize = 15_000;
const BREAK: Duration = Duration::from_secs(60);
/// Between restarts, should one ever not help
const AGAIN_AFTER: Duration = Duration::from_secs(60 * 60);

static RESTARTED: Mutex<Option<Instant>> = Mutex::new(None);

/// Call periodically
pub fn check(app: &AppHandle) {
    let Some(webview) = app.webviews().into_values().next() else {
        return;
    };
    crate::wkwebview::gpu_process(&webview, |pid| {
        // Not on the main thread, as counting takes a while when there are many
        std::thread::spawn(move || {
            let mut restarted = RESTARTED.lock().unwrap();
            let count = surfaces(pid);
            if !due(count, idle(), restarted.map(|at| at.elapsed())) || !is_gpu_process(pid) {
                return;
            }
            log::info!("Restarting WebKit's GPU process, which holds {count} surfaces");
            unsafe { libc::kill(pid, libc::SIGKILL) };
            *restarted = Some(Instant::now());
        });
    });
}

fn due(count: usize, idle: Duration, since: Option<Duration>) -> bool {
    since.is_none_or(|since| since >= AGAIN_AFTER) && (count >= TOO_MANY || (count >= MANY && idle >= BREAK))
}

/// `struct proc_regioninfo` in <sys/proc_info.h>, with what's not used here
/// as padding
#[repr(C)]
#[derive(Default)]
struct Region {
    _before: [u32; 8],
    tag: u32,
    _after: [u32; 11],
    address: u64,
    size: u64,
}

const PROC_PIDREGIONINFO: c_int = 7;
const VM_MEMORY_IOSURFACE: u32 = 88;
const PAGE: u64 = 0x4000;

/// How many IOSurfaces the process has in its memory
fn surfaces(pid: i32) -> usize {
    let size = std::mem::size_of::<Region>() as c_int;
    let (mut count, mut address, mut failed) = (0, 0u64, 0);
    // The end of the memory answers with an error, as does a region that
    // goes away meanwhile, so a few are stepped over
    while failed < 4 {
        let mut region = Region::default();
        let read = unsafe { libc::proc_pidinfo(pid, PROC_PIDREGIONINFO, address, (&mut region as *mut Region).cast(), size) };
        let next = region.address.saturating_add(region.size);
        if read != size || next <= address {
            failed += 1;
            address = (address / PAGE + 1).saturating_mul(PAGE);
            continue;
        }
        failed = 0;
        count += usize::from(region.tag == VM_MEMORY_IOSURFACE);
        address = next;
    }
    count
}

/// Whether `pid` is still WebKit's, as ids are used again
fn is_gpu_process(pid: i32) -> bool {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    path.get(..length.max(0) as usize).is_some_and(|path| path.ends_with(b"/com.apple.WebKit.GPU"))
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
}

/// Since the last key, click or movement anywhere
fn idle() -> Duration {
    const COMBINED_SESSION_STATE: i32 = 0;
    const ANY_INPUT: u32 = !0;
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT) };
    Duration::try_from_secs_f64(seconds).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn waits_for_a_break_unless_it_cant() {
        assert!(!due(300, 60 * MINUTE, None));
        assert!(!due(MANY, Duration::ZERO, None));
        assert!(due(MANY, MINUTE, None));
        assert!(due(TOO_MANY, Duration::ZERO, None));
        assert!(!due(TOO_MANY, MINUTE, Some(MINUTE)));
        assert!(due(TOO_MANY, Duration::ZERO, Some(60 * MINUTE)));
    }

    #[test]
    fn reads_another_processs_memory() {
        assert_eq!(std::mem::size_of::<Region>(), 96);
        assert_eq!((std::mem::offset_of!(Region, tag), std::mem::offset_of!(Region, address)), (32, 80));
        let pid = std::process::id() as i32;
        assert!(surfaces(pid) < MANY);
        assert!(!is_gpu_process(pid));
        assert_eq!(surfaces(-1), 0);
    }
}
