//! System memory pressure
//!
//! WKWebView and Chromium on Linux have no API to trim a page like WebView2
//! does, and freezing one (see `wkwebview` and `electron::try_suspend`)
//! keeps its memory.
//! The one thing that frees a hidden Figma file's memory is closing its
//! webview. So while the system is short of memory, tabs go to sleep sooner
//! (see `tabs::sleep_after`). On Windows hidden tabs are trimmed instead (see
//! `tabs::trim_hidden`)

/// How short the system is on memory
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pressure {
    Normal,
    Warn,
    Critical,
}

/// Reads `kern.memorystatus_vm_pressure_level`, the level behind
/// `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE` (1 normal, 2 warn, 4 critical)
#[cfg(target_os = "macos")]
pub fn current() -> Pressure {
    let mut level: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let result = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&mut level as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    match level {
        _ if result != 0 => Pressure::Normal,
        4 => Pressure::Critical,
        2 => Pressure::Warn,
        _ => Pressure::Normal,
    }
}

/// How much of the memory is still available (`MemAvailable` in
/// /proc/meminfo, what the kernel could hand out without swapping): under
/// a tenth warns, under a twentieth is critical
#[cfg(target_os = "linux")]
pub fn current() -> Pressure {
    let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") else {
        return Pressure::Normal;
    };
    let field = |name: &str| -> Option<u64> {
        let line = meminfo.lines().find(|line| line.starts_with(name))?;
        line[name.len()..].trim().trim_end_matches("kB").trim().parse().ok()
    };
    let (Some(total), Some(available)) = (field("MemTotal:"), field("MemAvailable:")) else {
        return Pressure::Normal;
    };
    match available * 100 / total.max(1) {
        0..5 => Pressure::Critical,
        5..10 => Pressure::Warn,
        _ => Pressure::Normal,
    }
}

/// How much of the memory is still available, by the same limits as on
/// Linux. Windows' own notice of low memory comes too late to be of use, at
/// some 64 MB left for every 4 GB
#[cfg(windows)]
pub fn current() -> Pressure {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut memory = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_err() {
        return Pressure::Normal;
    }
    of_available(memory.ullAvailPhys, memory.ullTotalPhys)
}

#[cfg(windows)]
fn of_available(available: u64, total: u64) -> Pressure {
    match available * 100 / total.max(1) {
        0..5 => Pressure::Critical,
        5..10 => Pressure::Warn,
        _ => Pressure::Normal,
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn only_short_with_under_a_tenth_left() {
        let gb = 1u64 << 30;
        assert!(of_available(10 * gb, 32 * gb) == Pressure::Normal);
        assert!(of_available(16 * gb / 10 + gb / 10, 16 * gb) == Pressure::Normal);
        assert!(of_available(gb, 16 * gb) == Pressure::Warn);
        assert!(of_available(gb / 2, 16 * gb) == Pressure::Critical);
        assert!(of_available(0, 0) == Pressure::Critical);
    }
}
