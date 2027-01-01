//! Dev tools: with LIGMA_NATIVE_D3D_DEBUG set, D3D12 checks everything asked
//! of it, and with it set to 2 what the GPU does too, which is slow. What it
//! finds goes to the trace, and what's wrong rather than only slow to the
//! log too. In tests, that fails the one running (scripts/test-renderer.mjs)

use crate::native_renderer::fast::HashMap;
use std::ffi::{c_void, CStr};
use std::sync::Mutex;

use windows::core::{Interface, GUID, PCSTR};
use windows::Win32::Graphics::Direct3D12::*;

use super::render::trace;

/// What it reports that's harmless, by id, each with why
const HARMLESS: &[(D3D12_MESSAGE_ID, &str)] = &[
    // GetGPUDescriptorHandleForHeapStart, not in the bindings yet
    (D3D12_MESSAGE_ID(1315), "Skia asks where shaders see each table of descriptors it makes, those they can't see too, which gives nothing, and only uses it of those they can"),
    // GPU_BASED_VALIDATION_INCOMPATIBLE_TEXTURE_BARRIER_LAYOUT, not in the bindings yet
    (D3D12_MESSAGE_ID(1358), "Said of any texture used from two queues at once that a shader writes, which stays in the common layout whatever state it's put in. Without that flag the same isn't"),
];

/// Marks a device already listened to: D3D12 has one for each GPU in a
/// process, whoever asks for it, wgpu too
const LISTENING: GUID = GUID::from_u128(0x6f1b7c52_3f0e_4a86_9d0a_5b0c2f6d8e11);

/// Turns the checks on if they're asked for, before any device is made, as
/// turning them on later removes those there are. True if they are
pub fn enable() -> bool {
    let Some(level) = std::env::var("LIGMA_NATIVE_D3D_DEBUG").ok().filter(|_| super::dev()) else {
        return false;
    };
    let mut debug: Option<ID3D12Debug> = None;
    let Some(debug) = unsafe { D3D12GetDebugInterface(&mut debug) }.ok().and(debug) else {
        missing("D3D12's debug layer isn't installed, it comes with Windows' optional feature Graphics Tools");
        return false;
    };
    unsafe { debug.EnableDebugLayer() };
    static CARRYING_ON: std::sync::Once = std::sync::Once::new();
    CARRYING_ON.call_once(|| _ = unsafe { AddVectoredExceptionHandler(1, carry_on) });
    let gpu = level == "2" && debug.cast::<ID3D12Debug1>().is_ok_and(|debug| {
        unsafe { debug.SetEnableGPUBasedValidation(true) };
        true
    });
    log::info!("native renderer: D3D12 validation on{}", if gpu { ", with the GPU's" } else { "" });
    true
}

/// Hears of all that's found on `device` from now on, on the thread that
/// asked for what's wrong, as it does
pub fn listen(device: &ID3D12Device) {
    let mut size = 1u32;
    let mut there = 0u8;
    if unsafe { device.GetPrivateData(&LISTENING, &mut size, Some((&raw mut there).cast())) }.is_ok() && size > 0 {
        return;
    }
    let listening = device.cast::<ID3D12InfoQueue1>().and_then(|queue| unsafe {
        let mut cookie = 0;
        queue.RegisterMessageCallback(Some(heard), D3D12_MESSAGE_CALLBACK_IGNORE_FILTERS, std::ptr::null_mut(), &mut cookie)?;
        device.SetPrivateData(&LISTENING, 1, Some((&raw const there).cast()))
    });
    if let Err(error) = listening {
        missing(&format!("what D3D12's debug layer finds can't be heard: {error}"));
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn AddVectoredExceptionHandler(first: u32, handler: unsafe extern "system" fn(*const *const [u32; 2]) -> i32) -> *mut c_void;
}

/// D3D12 stops the process where something's let go of that the GPU still
/// uses, once it's said so. It goes on instead, as it would without the checks,
/// for the rest to be found too
unsafe extern "system" fn carry_on(exception: *const *const [u32; 2]) -> i32 {
    const STOPPED: u32 = 0x87d;
    // The second's whether it can't go on
    let [code, never] = unsafe { **exception };
    if code == STOPPED && never & 1 == 0 { -1 } else { 0 }
}

fn missing(why: &str) {
    log::warn!("native renderer: {why}");
    #[cfg(test)]
    tell("MISSING", 0, why, "");
}

/// Called with locks of whoever called D3D12 held, so it only writes
unsafe extern "system" fn heard(_: D3D12_MESSAGE_CATEGORY, severity: D3D12_MESSAGE_SEVERITY, id: D3D12_MESSAGE_ID, text: PCSTR, _: *mut c_void) {
    let severity = match severity {
        D3D12_MESSAGE_SEVERITY_CORRUPTION => "CORRUPTION",
        D3D12_MESSAGE_SEVERITY_ERROR => "ERROR",
        D3D12_MESSAGE_SEVERITY_WARNING => "WARNING",
        _ => return,
    };
    if text.is_null() || HARMLESS.iter().any(|(harmless, _)| *harmless == id) {
        return;
    }
    let text = unsafe { CStr::from_ptr(text.0.cast()) }.to_string_lossy();
    trace(|| format!("D3D12 {severity} #{}: {text}", id.0));
    if severity == "WARNING" {
        return;
    }
    // The first few of each, as something wrong each frame would fill it
    static TIMES: Mutex<Option<HashMap<i32, u32>>> = Mutex::new(None);
    let times = {
        let mut times = TIMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let times = times.get_or_insert_default().entry(id.0).or_default();
        *times += 1;
        *times
    };
    let from = if times <= 3 { from() } else { String::new() };
    log::warn!("native renderer: D3D12 {severity} #{}: {text}{from}", id.0);
    #[cfg(test)]
    tell(severity, id.0, &text, &from);
}

/// The calls of ours that led here
fn from() -> String {
    let trace = std::backtrace::Backtrace::force_capture().to_string();
    let mut lines = trace.lines().map(str::trim).peekable();
    let mut from = String::new();
    let mut count = 0;
    while let Some(line) = lines.next() {
        let at = lines.next_if(|line| line.starts_with("at ")).unwrap_or_default();
        let ours = ["native_renderer", "vello", "wgpu"].iter().any(|name| line.contains(name)) && !line.contains("validation::");
        if ours && count < 16 {
            count += 1;
            let file = at.rsplit(['\\', '/']).next().unwrap_or_default();
            from += &format!("\n  {} {file}", line.split_once(": ").map_or(line, |(_, name)| name));
        }
    }
    from
}

/// While it's some, what's found goes here rather than failing the test
#[cfg(test)]
pub static EXPECTED: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// To test-renderer.mjs, past what the test harness keeps to itself, on a
/// line of its own
#[cfg(test)]
pub fn tell(severity: &str, id: i32, text: &str, from: &str) {
    use std::io::Write;
    if let Some(expected) = EXPECTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        return expected.push(format!("{severity} #{id}: {text}"));
    }
    let thread = std::thread::current().name().unwrap_or("a thread of something else's").to_string();
    let line = serde_json::json!({ "severity": severity, "id": id, "text": text.trim(), "thread": thread, "from": from });
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(format!("\nD3D12 {line}\n").as_bytes());
    let _ = out.flush();
}
