//! Logs and problem reports. Ligma logs to `ligma.log` in its log folder.
//! Report opens a new GitHub issue in the browser, filled in with Ligma's
//! version, the system, the problem and the log's last lines, for the user
//! to read and edit before submitting. A report too long for a link is
//! also put on the clipboard to paste. Nothing is sent otherwise, and the
//! log keeps no Figma file names or links. A panic or crash is remembered,
//! so the next launch offers to report it, as is running out of memory

use std::path::PathBuf;
use std::sync::OnceLock;

use log::LevelFilter;
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Runtime, Url};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy};
use tauri_plugin_opener::OpenerExt;

const NEW_ISSUE: &str = "https://github.com/trelakor/ligma/issues/new";
const LOG_NAME: &str = "ligma";
const CRASH_FILE: &str = "crashed.txt";
/// The log's last lines in a report
const LOG_LINES: usize = 60;
/// Windows may cut links past 2083 characters when opening them, so a
/// longer report leaves out older log lines to fit
const MAX_URL: usize = 2000;

/// How what's remembered of running out of memory starts
const OUT_OF_MEMORY: &str = "Ligma ran out of memory";

/// Where a panic is remembered, set once the app's folders are known
static CRASH_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn log_plugin<R: Runtime>() -> TauriPlugin<R> {
    let mut builder = tauri_plugin_log::Builder::new()
        .clear_targets()
        .target(Target::new(TargetKind::LogDir { file_name: Some(LOG_NAME.into()) }))
        .level(LevelFilter::Info)
        // Says which installer the updater ran, and how
        .level_for("tauri_plugin_updater", LevelFilter::Debug)
        .max_file_size(1_000_000)
        .rotation_strategy(RotationStrategy::KeepOne)
        .timezone_strategy(TimezoneStrategy::UseLocal);
    if cfg!(debug_assertions) {
        builder = builder.target(Target::new(TargetKind::Stdout));
    }
    builder.build()
}

/// Logs panics and crashes, and remembers the last to offer a report next
/// launch
pub fn catch_panics(app: &AppHandle) {
    if let Ok(dir) = app.path().app_config_dir() {
        let _ = CRASH_PATH.set(dir.join(CRASH_FILE));
    }
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("{info}");
        remember(&info.to_string());
        default(info);
    }));
    #[cfg(windows)]
    crashes::catch();
    log::info!("Ligma {} on {}", app.package_info().version, system());
}

fn remember(problem: &str) {
    if let Some(path) = CRASH_PATH.get() {
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, problem);
    }
}

/// Crashes outside Rust, as one in a graphics driver, which otherwise end
/// the app with nothing in the log
#[cfg(windows)]
pub use crashes::{got_by, out_of_memory};

#[cfg(windows)]
mod crashes {
    use std::ffi::c_void;
    use std::fmt::Write as _;
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::OnceLock;

    #[repr(C)]
    struct Record {
        code: u32,
        _flags: u32,
        _inner: *const Record,
        address: *const c_void,
        parameters: u32,
        information: [usize; 15],
    }

    #[repr(C)]
    struct Pointers {
        record: *const Record,
        _context: *const c_void,
    }

    /// Takes the exception's `Pointers`
    type Filter = unsafe extern "system" fn(*const c_void) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
        fn GetModuleHandleExW(flags: u32, address: *const u16, module: *mut *mut u8) -> i32;
        fn GetModuleFileNameW(module: *mut u8, name: *mut u16, size: u32) -> u32;
        fn RtlCaptureStackBackTrace(skip: u32, most: u32, frames: *mut usize, hash: *mut u32) -> u16;
        fn GetCurrentThreadId() -> u32;
    }

    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    const ACCESS_VIOLATION: u32 = 0xc000_0005;

    /// One set before, as a library's, still called after
    static BEFORE: OnceLock<Option<Filter>> = OnceLock::new();

    pub fn catch() {
        let before = unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
        let _ = BEFORE.set(before);
        // There may be no memory to open it with later
        if let Some(path) = super::CRASH_PATH.get() {
            let _ = path.parent().map(std::fs::create_dir_all);
            if let Ok(file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = NOTE.set(file);
            }
        }
    }

    /// An address as the module it's in and how far into it, like
    /// "nvwgf2umx.dll+0x1a2b3c", told without asking for memory
    struct Place(usize);

    impl std::fmt::Display for Place {
        fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
            let mut module = std::ptr::null_mut();
            if unsafe { GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, self.0 as *const u16, &mut module) } == 0 {
                return write!(out, "{:#x}", self.0);
            }
            let mut name = [0u16; 260];
            let length = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
            let path = &name[..length.min(name.len())];
            let file = path.rsplit(|&unit| unit == b'\\' as u16).next().unwrap_or(path);
            char::decode_utf16(file.iter().copied()).try_for_each(|c| out.write_char(c.unwrap_or(char::REPLACEMENT_CHARACTER)))?;
            write!(out, "+{:#x}", self.0 - module as usize)
        }
    }

    /// `CRASH_PATH`, open to write to
    static NOTE: OnceLock<std::fs::File> = OnceLock::new();
    /// Times memory was refused, and the thread writing that down, or 0
    static REFUSED: AtomicU32 = AtomicU32::new(0);
    static WRITING: AtomicU32 = AtomicU32::new(0);
    /// Written down at most, as Ligma may go on without
    const NOTED: u32 = 8;

    /// Writes down that Windows had no `bytes` to give, as Rust ends the app
    /// next with nothing in the log, unless it's something Ligma can do
    /// without. Nothing here asks for memory till all else is written
    pub fn out_of_memory(bytes: usize) {
        use windows::Win32::System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetCurrentProcess,
        };
        let Some(mut note) = NOTE.get() else { return };
        let me = unsafe { GetCurrentThreadId() };
        match WRITING.compare_exchange(0, me, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => {}
            // Refused again as it writes
            Err(writing) if writing == me => return,
            // Ending now would cut off the one that's writing
            Err(_) => {
                for _ in 0..100 {
                    if WRITING.load(Ordering::SeqCst) == 0 {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                return;
            }
        }
        if REFUSED.fetch_add(1, Ordering::SeqCst) < NOTED {
            let mut held = PROCESS_MEMORY_COUNTERS_EX::default();
            let mut all = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            unsafe {
                let _ = GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut held).cast(), size_of_val(&held) as u32);
                let _ = GlobalMemoryStatusEx(&mut all);
            }
            let (held, left) = (held.PrivateUsage >> 20, all.ullAvailPageFile >> 20);
            let _ = write!(note, "{} for {bytes} bytes, with {held} MB held by Ligma and {left} MB left for all apps", super::OUT_OF_MEMORY);
            let mut frames = [0; 32];
            let count = unsafe { RtlCaptureStackBackTrace(1, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
            for &frame in &frames[..count as usize] {
                let _ = write!(note, "\n  {}", Place(frame));
            }
            // One that isn't Rust's is given a name to have none
            let _ = writeln!(note, "\non thread {}", std::thread::current().name().unwrap_or("unnamed"));
        }
        WRITING.store(0, Ordering::SeqCst);
    }

    /// Ligma's quitting as it should, so what memory it was refused, it did
    /// without
    pub fn got_by() {
        if REFUSED.load(Ordering::SeqCst) > 0 {
            super::remember("");
        }
    }

    unsafe extern "system" fn crashed(pointers: *const c_void) -> i32 {
        if let Some(record) = unsafe { pointers.cast::<Pointers>().as_ref().and_then(|pointers| pointers.record.as_ref()) } {
            let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
            let mut problem = format!("Ligma crashed with {:#010x} in {} on thread {thread}", record.code, Place(record.address as usize));
            if record.code == ACCESS_VIOLATION && record.parameters >= 2 {
                let doing = match record.information[0] {
                    0 => "reading",
                    1 => "writing",
                    _ => "running",
                };
                problem += &format!(", {doing} {:#x}", record.information[1]);
            }
            // Before looking further, which may be what ends it: a thread out
            // of stack has little left for this
            super::remember(&problem);
            problem += &format!("\n{}", std::backtrace::Backtrace::force_capture());
            super::remember(&problem);
            log::error!("{problem}");
            log::logger().flush();
        }
        match BEFORE.get().copied().flatten() {
            Some(before) => unsafe { before(pointers) },
            // On to Windows, which ends the app as before
            None => 0,
        }
    }
}

/// Offers to report a panic from the last run, if there was one
pub fn offer_last_crash(app: &AppHandle) {
    let Some(path) = CRASH_PATH.get() else {
        return;
    };
    let problem = std::fs::read_to_string(path).unwrap_or_default();
    if problem.is_empty() {
        return;
    }
    // Not deleted, as it's open to write the next to
    let _ = std::fs::write(path, "");
    // Which it couldn't be as it happened
    if problem.starts_with(OUT_OF_MEMORY) {
        log::error!("The last time it ran, {problem}");
    }
    offer(
        app,
        "Ligma Ran Into a Problem",
        "Something went wrong in Ligma last time it ran. Reporting it helps fix it.".into(),
        problem,
    );
}

/// An error prompt that offers to report `problem`
pub fn offer(app: &AppHandle, title: &str, message: String, problem: String) {
    let handle = app.clone();
    crate::prompt::show(app, title, message, &["Close", "Report…"], move |choice| {
        if choice == Some(1) {
            open(&handle, Some(&problem));
        }
    });
}

/// Opens a new GitHub issue in the browser, filled in for `problem`, or for
/// the user to describe one
pub fn open(app: &AppHandle, problem: Option<&str>) {
    let title = problem
        .and_then(|problem| problem.lines().next())
        .map(|line| line.chars().take(100).collect::<String>())
        .unwrap_or_default();
    let log_path = app.path().app_log_dir().map(|dir| dir.join(format!("{LOG_NAME}.log")));
    let log = log_path
        .as_ref()
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let lines: Vec<&str> = log.lines().collect();
    let all = lines.len().saturating_sub(LOG_LINES);
    // The report from log line `first` on, with the problem cut to `chars`
    let body = |first: usize, chars: usize, note: &str| {
        let mut body = format!(
            "<!-- What were you doing when it happened? -->\n\n\n{note}**Ligma** {}\n**System** {}\n",
            app.package_info().version,
            system()
        );
        if let Some(problem) = problem {
            let problem: String = problem.chars().take(chars).collect();
            body += &format!("\n**Problem**\n```text\n{}\n```\n", redact(&problem));
        }
        if first < lines.len() {
            body += &format!(
                "\n<details><summary>Log</summary>\n\n```text\n{}\n```\n\n</details>\n",
                redact(&lines[first..].join("\n"))
            );
        }
        if let Ok(path) = &log_path {
            body += &format!("\nFull log: `{}`\n", redact(&path.display().to_string()));
        }
        body
    };
    let url = |body: &str| Url::parse_with_params(NEW_ISSUE, [("title", title.as_str()), ("body", body)]).ok();
    let full = body(all, 2000, "");
    let mut link = url(&full);
    // Too long for a link: the full report goes on the clipboard, and the
    // link keeps what fits
    if link.as_ref().is_some_and(|link| link.as_str().len() > MAX_URL) {
        let _ = app.clipboard().write_text(full);
        let note = "<!-- The full report, with more of the log, is on your clipboard. Paste it here in place of what's below -->\n\n";
        let mut first = all;
        loop {
            link = url(&body(first, 300, note));
            if link.as_ref().is_none_or(|link| link.as_str().len() <= MAX_URL) || first >= lines.len() {
                break;
            }
            first += 1;
        }
    }
    if let Some(link) = link {
        log::info!("Opening a problem report");
        let _ = app.opener().open_url(link.as_str(), None::<&str>);
    }
}

/// Hides the user's name in paths and any Figma links
fn redact(text: &str) -> String {
    let mut text = text.to_string();
    for var in ["USERPROFILE", "HOME"] {
        if let Some(home) = std::env::var_os(var).map(|home| home.to_string_lossy().into_owned()) {
            if home.len() > 3 {
                // Also as `{:?}` prints it, with backslashes doubled
                text = text.replace(&home.replace('\\', "\\\\"), "~").replace(&home, "~");
            }
        }
    }
    text.split_inclusive(char::is_whitespace)
        .map(|word| {
            if word.contains("figma.com/") {
                let space = &word[word.trim_end().len()..];
                format!("<figma link>{space}")
            } else {
                word.to_string()
            }
        })
        .collect()
}

/// The OS, its version and the processor, like "Windows 11 24H2 (26100) x86_64"
fn system() -> String {
    let arch = std::env::consts::ARCH;
    #[cfg(windows)]
    {
        let key = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let get = |name: &str| key.as_ref().ok().and_then(|key| key.get_string(name).ok());
        let build = get("CurrentBuild").unwrap_or_default();
        // Windows 11 still says "Windows 10" in ProductName
        let name = if build.parse::<u32>().is_ok_and(|build| build >= 22000) {
            "Windows 11"
        } else {
            "Windows 10"
        };
        let release = get("DisplayVersion").unwrap_or_default();
        format!("{name} {release} ({build}) {arch}")
    }
    #[cfg(target_os = "macos")]
    {
        let version = std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .unwrap_or_default();
        format!("macOS {version} {arch}")
    }
    // The distribution's name and version, like "Fedora Linux 44 (KDE
    // Plasma Desktop Edition)", from os-release
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let release = std::fs::read_to_string("/etc/os-release").or_else(|_| std::fs::read_to_string("/usr/lib/os-release"));
        let name = release.ok().and_then(|release| {
            let line = release.lines().find(|line| line.starts_with("PRETTY_NAME="))?;
            Some(line["PRETTY_NAME=".len()..].trim_matches('"').to_owned())
        });
        let session = std::env::var("XDG_SESSION_TYPE").map(|session| format!(", {session}")).unwrap_or_default();
        format!("{}{session} {arch}", name.unwrap_or_else(|| "Linux".to_owned()))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::alloc::{GlobalAlloc, Layout, System};

    use super::*;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetErrorMode(mode: u32) -> u32;
    }
    const SEM_FAILCRITICALERRORS: u32 = 0x1;
    const SEM_NOGPFAULTERRORBOX: u32 = 0x2;

    /// What `then` comes to once this process has all it may, which is a little
    /// more than it had, down to the last few bytes
    fn with_no_memory_left<T>(then: impl FnOnce() -> T) -> T {
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateJobObjectW(security: *const u8, name: *const u16) -> isize;
            fn SetInformationJobObject(job: isize, kind: i32, limits: *const usize, size: u32) -> i32;
            fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        }
        const EXTENDED_LIMITS: i32 = 9;
        const PROCESS_MEMORY: usize = 0x100;
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION, its flags and a process's most
        let mut limits = [0usize; 18];
        (limits[2], limits[14]) = (PROCESS_MEMORY, 64 << 20);
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            assert!(SetInformationJobObject(job, EXTENDED_LIMITS, limits.as_ptr(), size_of_val(&limits) as u32) != 0);
            assert!(AssignProcessToJobObject(job, -1) != 0);
            // Blocks left over of one size aren't given for another
            for size in [1 << 20, 1 << 16, 1 << 12].into_iter().chain((8..=1024).rev().step_by(8)) {
                while !System.alloc(Layout::from_size_align(size, 8).unwrap()).is_null() {}
            }
        }
        then()
    }

    /// What a process that crashes as `how` leaves to report
    fn left_by(how: &str) -> String {
        let path = std::env::temp_dir().join(format!("ligma-crash-test-{how}-{}", std::process::id()));
        let _ = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "report::tests::crash", "--ignored"])
            .envs([("LIGMA_TEST_CRASH", how.as_ref()), ("LIGMA_TEST_CRASH_FILE", path.as_os_str())])
            .output()
            .unwrap();
        let left = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        left
    }

    #[test]
    #[ignore = "crashes, for the tests below to run"]
    fn crash() {
        let (Some(how), Some(path)) = (std::env::var_os("LIGMA_TEST_CRASH"), std::env::var_os("LIGMA_TEST_CRASH_FILE")) else {
            return;
        };
        #[allow(unconditional_recursion)]
        fn deep(from: &[u8; 512]) -> u8 {
            let here = std::hint::black_box([from[0].wrapping_add(1); 512]);
            deep(&here).wrapping_add(here[1])
        }
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
        let _ = CRASH_PATH.set(path.into());
        crashes::catch();
        let work = move || match how.to_str().unwrap() {
            "overflow" => _ = std::hint::black_box(deep(&[0; 512])),
            "memory" => {
                let given = with_no_memory_left(|| unsafe { crate::patient::Patient(System).alloc(Layout::new::<[u8; 48]>()) });
                // Not by a panic, which takes memory
                if !given.is_null() {
                    std::process::abort();
                }
                std::alloc::handle_alloc_error(Layout::new::<[u8; 48]>());
            }
            _ => unsafe { std::hint::black_box(8 as *mut u32).write_volatile(1) },
        };
        let _ = std::thread::Builder::new().name("crashing".into()).spawn(work).unwrap().join();
    }

    #[test]
    fn a_crash_is_remembered() {
        let left = left_by("write");
        assert!(left.starts_with("Ligma crashed with 0xc0000005") && left.contains("on thread crashing, writing 0x8"), "{left}");
        assert!(left.contains("0: "), "where it was: {left}");
    }

    #[test]
    fn running_out_of_stack_is_remembered() {
        let left = left_by("overflow");
        assert!(left.starts_with("Ligma crashed with 0xc00000fd") && left.contains("on thread crashing"), "{left}");
    }

    /// With none left for writing that down either
    #[test]
    fn running_out_of_memory_is_remembered() {
        let left = left_by("memory");
        assert!(left.starts_with("Ligma ran out of memory for 48 bytes, with "), "{left}");
        assert!(left.lines().filter(|line| line.contains(".exe+0x")).count() > 2, "where it was: {left}");
        assert!(left.ends_with("on thread crashing\n"), "{left}");
    }
}
