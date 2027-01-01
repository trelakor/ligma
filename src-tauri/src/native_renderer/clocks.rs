//! Has the graphics driver bring the GPU's clocks up as the view sets off.
//! After a few seconds at rest they're at a seventh of what they can be,
//! where each tile drawn takes longer than a frame may, and with the view
//! moving again it takes the driver up to half a second to bring them back
//! by itself. NVIDIA's takes it from an app that wants them up, for its
//! device alone and for as long as it says: nothing's written to the
//! driver's settings, and it ends with the process. Others have no such
//! call, and nothing's done there

use std::ffi::c_void;
use std::sync::OnceLock;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{s, w, Interface, PCWSTR};
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

/// How long after the view last moved they're left to go down, past a
/// moment's stop within a drag or between two turns of the wheel
const HELD: Duration = Duration::from_secs(1);

const NVIDIA: u32 = 0x10de;

/// NV_SET_SLEEP_MODE_PARAMS_V1
#[repr(C)]
pub struct SleepMode {
    version: u32,
    /// Has the driver start frames later, which made some late
    low_latency: u8,
    pub boost: u8,
    interval_us: u32,
    use_markers: u8,
    reserved: [u8; 31],
}

const _: () = assert!(size_of::<SleepMode>() == 44);

pub type SetSleepMode = unsafe extern "C" fn(*mut c_void, *const SleepMode) -> i32;

/// NvAPI_D3D_SetSleepMode, None where Windows has no `library` or it hasn't
/// the call
pub unsafe fn driver(library: PCWSTR) -> Option<SetSleepMode> {
    let module = LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
    let query: unsafe extern "C" fn(u32) -> *const c_void = std::mem::transmute(GetProcAddress(module, s!("nvapi_QueryInterface"))?);
    // NvAPI_Initialize and NvAPI_D3D_SetSleepMode, by the ids in NVIDIA's
    // header
    let [initialize, set] = [0x0150_e828, 0xac1c_a9e0].map(|id| query(id));
    if initialize.is_null() || set.is_null() {
        return None;
    }
    let initialize: unsafe extern "C" fn() -> i32 = std::mem::transmute(initialize);
    (initialize() == 0).then(|| std::mem::transmute(set))
}

/// Whether Windows' battery saver is on
fn saving() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.SystemStatusFlag == 1
}

/// The device and the call it's asked by, once it's found
struct Asked(ID3D12Device, Option<SetSleepMode>);

// D3D12 devices are free-threaded
unsafe impl Send for Asked {}

impl Asked {
    /// Whether the driver took it. Not asked of a device that's gone
    fn ask(&self, up: bool) -> bool {
        let (device, Some(set)) = (&self.0, self.1) else { return false };
        if unsafe { device.GetDeviceRemovedReason() }.is_err() {
            return false;
        }
        let mode = SleepMode { version: size_of::<SleepMode>() as u32 | 1 << 16, low_latency: 0, boost: up as u8, interval_us: 0, use_markers: 0, reserved: [0; 31] };
        let said = unsafe { set(device.as_raw(), &mode) };
        #[cfg(test)]
        ASKED.lock().unwrap().push((up, said));
        said == 0
    }
}

pub struct Clocks {
    /// None where the driver takes no such thing
    device: Option<ID3D12Device>,
    set: Option<SetSleepMode>,
    saving: fn() -> bool,
    /// Where the view was as of the last that came, shown or not, as one
    /// that isn't stays another than what's shown
    at: Option<[f64; 4]>,
    /// When the view last moved, till it's been still a while
    moved: Option<Instant>,
    /// Asks for them in this move, on a thread of its own, as the first time
    /// it's a few frames and later ones half of one. Gives back what it was
    /// asked by, if the driver took it
    asking: Option<JoinHandle<Option<Asked>>>,
}

impl Clocks {
    pub fn new(device: &ID3D12Device, vendor: u32) -> Self {
        Clocks { device: (vendor == NVIDIA).then(|| device.clone()), set: None, saving, at: None, moved: None, asking: None }
    }

    /// As on a driver whose call is `set`, with battery saver on or not
    #[cfg(test)]
    pub fn with(device: &ID3D12Device, set: SetSleepMode, saving: fn() -> bool) -> Self {
        let mut clocks = Clocks::new(device, NVIDIA);
        (clocks.set, clocks.saving) = (Some(set), saving);
        clocks
    }

    /// The view's here, as it is each time it's looked at
    pub fn view(&mut self, x: f64, y: f64, w: f64, h: f64) {
        if self.at.replace([x, y, w, h]).is_some_and(|was| was != [x, y, w, h]) {
            self.moved();
        }
    }

    fn moved(&mut self) {
        let sets_off = self.moved.replace(Instant::now()).is_none();
        #[cfg(test)]
        MOVING.store(true, std::sync::atomic::Ordering::SeqCst);
        if !sets_off || (self.saving)() {
            return;
        }
        let Some(device) = &self.device else { return };
        let mut asked = Asked(device.clone(), self.set);
        #[cfg(test)]
        THREADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.asking = std::thread::Builder::new()
            .name("ligma gpu clocks".into())
            .spawn(move || {
                #[cfg(test)]
                THREADS_BEGUN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                static DRIVER: OnceLock<Option<SetSleepMode>> = OnceLock::new();
                asked.1 = asked.1.or_else(|| *DRIVER.get_or_init(|| unsafe { driver(w!("nvapi64.dll")) }));
                asked.ask(true).then_some(asked)
            })
            .ok();
    }

    /// Lets them go down once the view's been still a while. Called as often
    /// as there's a moment to
    pub fn rest(&mut self) {
        if self.moved.is_some_and(|at| at.elapsed() >= HELD) {
            self.still();
        }
    }

    fn still(&mut self) {
        self.moved = None;
        // Done long since, unless it's being let go of
        match self.asking.take().map(JoinHandle::join) {
            Some(Ok(Some(asked))) => drop(asked.ask(false)),
            // Not asked again, as it'd say the same each time
            Some(_) => self.device = None,
            None => {}
        }
        #[cfg(test)]
        MOVING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Drop for Clocks {
    fn drop(&mut self) {
        self.still();
    }
}

/// Whether the view's moving as far as this goes, on any make of GPU
#[cfg(test)]
pub static MOVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many threads were started to ask, and for the heaps, which nothing
/// drawn waits for
#[cfg(test)]
pub static THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many of those have begun, which takes a while with every core busy
#[cfg(test)]
pub static THREADS_BEGUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What the driver was asked for, and said
#[cfg(test)]
pub static ASKED: std::sync::Mutex<Vec<(bool, i32)>> = std::sync::Mutex::new(Vec::new());
