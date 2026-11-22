//! System memory pressure (macOS and Linux)
//!
//! WKWebView and WebKitGTK have no API to trim a page like WebView2 does,
//! and freezing one (see `wkwebview`) keeps its memory. WebKit already
//! throttles timers in hidden pages and cleans up web processes with no
//! visible page; the one thing that frees a hidden Figma file's memory is
//! closing its webview. So while the system is short of memory, tabs go to
//! sleep sooner (see `tabs::rest_after`)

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
