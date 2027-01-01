//! GPU memory each process has on the card now, as Windows' `GPU Process
//! Memory(*)\Local Usage` counts it, for Ligma's own process, where the native
//! renderer draws, and for WebView2's processes under it, where Figma draws.
//! Not the dedicated figure Task Manager shows, which counts memory meant
//! for the card whether it's there or not, memory the driver keeps after
//! it's freed too, and so climbs past what's used after a busy moment

use std::time::{Duration, Instant};

use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryVideoMemoryInfo, D3DKMT_CLOSEADAPTER, D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL,
    D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYVIDEOMEMORYINFO,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, WaitForSingleObject, PROCESS_QUERY_INFORMATION, PROCESS_SYNCHRONIZE};

/// The process list is read again after this even if none of the processes
/// found has ended, and sooner while none of them uses the card
const WALK_AGAIN: Duration = Duration::from_secs(30);
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// Asked of the driver process by process, which takes microseconds.
/// Windows' counters go through every process on the card, 20 ms of
/// processor time each time they're read
pub struct GpuMemory {
    adapters: Adapters,
    /// WebView2's processes under Ligma, and when they were found, as
    /// reading the process list takes the kernel 10 ms or more on a busy
    /// machine
    under: Vec<Process>,
    walked: Option<Instant>,
}

struct Process(HANDLE);

/// The computer's cards, and when they were found
struct Adapters(Vec<u32>, Instant);

// The handles are only used from the thread that samples
unsafe impl Send for GpuMemory {}

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    /// Ligma's own process: the native renderer
    pub ligma: u64,
    /// WebView2's processes under Ligma, nearly all of it its GPU process:
    /// Figma's renderer, and the tab bar and other pages
    pub webview: u64,
}

impl Adapters {
    fn find() -> Self {
        let mut found = Vec::new();
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory1>();
            for index in 0.. {
                let Some(adapter) = factory.as_ref().ok().and_then(|factory| factory.EnumAdapters1(index).ok()) else { break };
                let Ok(is) = adapter.GetDesc1() else { continue };
                if is.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let mut open = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: is.AdapterLuid, ..Default::default() };
                if D3DKMTOpenAdapterFromLuid(&mut open).is_ok() {
                    found.push(open.hAdapter);
                }
            }
        }
        Self(found, Instant::now())
    }

    /// Bytes `process` has on each, or None where one doesn't say
    fn asked(&self, process: HANDLE) -> impl Iterator<Item = Option<u64>> + '_ {
        self.0.iter().map(move |&adapter| {
            let mut info = D3DKMT_QUERYVIDEOMEMORYINFO { hProcess: process, hAdapter: adapter, MemorySegmentGroup: D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL, ..Default::default() };
            unsafe { D3DKMTQueryVideoMemoryInfo(&mut info) }.is_ok().then_some(info.CurrentUsage)
        })
    }
}

impl Drop for Adapters {
    fn drop(&mut self) {
        for &adapter in &self.0 {
            unsafe {
                let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter });
            }
        }
    }
}

impl GpuMemory {
    pub fn new() -> Option<Self> {
        let adapters = Adapters::find();
        (!adapters.0.is_empty()).then(|| Self { adapters, under: Vec::new(), walked: None })
    }

    /// Bytes `process` has on the card it has the most on, as a virtual display
    /// can list the card it's drawn on as another, with the same memory
    fn of(&self, process: HANDLE) -> u64 {
        self.adapters.asked(process).flatten().max().unwrap_or(0)
    }

    pub fn sample(&mut self) -> Sample {
        // A card's another to Windows once its driver's been updated, and what
        // it was says nothing from then on
        let me = unsafe { GetCurrentProcess() };
        let say = self.adapters.asked(me).flatten().count();
        if say < self.adapters.0.len().max(1) && self.adapters.1.elapsed() > if say == 0 { LOOK_AGAIN } else { WALK_AGAIN } {
            self.adapters = Adapters::find();
        }
        let mut webview = self.pages();
        let since = self.walked.map(|at| at.elapsed());
        let ended = |Process(process): &Process| unsafe { WaitForSingleObject(*process, 0) } != WAIT_TIMEOUT;
        if since.is_none_or(|since| since > WALK_AGAIN || (webview == 0 && since > LOOK_AGAIN)) || self.under.iter().any(ended) {
            // From one query of Windows', as Toolhelp's snapshot takes tens
            // of milliseconds
            let pages = super::monitor::pages(&super::monitor::system_processes(&mut Vec::new(), 0));
            self.under = pages.into_iter().filter_map(Process::open).collect();
            self.walked = Some(Instant::now());
            webview = self.pages();
        }
        Sample { ligma: self.of(me), webview }
    }

    fn pages(&self) -> u64 {
        self.under.iter().map(|Process(process)| self.of(*process)).sum()
    }
}

impl Process {
    fn open(pid: u32) -> Option<Self> {
        unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }.ok().map(Self)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D12::{
        D3D12CreateDevice, ID3D12Device, ID3D12Heap, D3D12_HEAP_DESC, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT,
    };

    /// Memory taken on the card counts as Ligma's own, and no longer once
    /// it's given back, also after the cards are others than at the start
    #[test]
    fn counts_what_is_taken() {
        let Some(mut memory) = GpuMemory::new() else { return };
        let mut device: Option<ID3D12Device> = None;
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device) }.is_err() {
            return;
        }
        let device = device.unwrap();
        let size = 96 << 20;
        let counts = |memory: &mut GpuMemory| {
            let before = memory.sample().ligma;
            let properties = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut heap: Option<ID3D12Heap> = None;
            unsafe { device.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: size, Properties: properties, ..Default::default() }, &mut heap) }.unwrap();
            let taken = memory.sample().ligma;
            drop(heap);
            let after = memory.sample().ligma;
            // A card of the computer's own memory alone has none it counts here
            match taken == before || ((size * 9 / 10..size * 2).contains(&taken.saturating_sub(before)) && after < taken - size / 2) {
                true => Ok(()),
                false => Err(format!("{before}, {taken} with {size} more, {after} once it's given back")),
            }
        };
        // Other tests take some meanwhile too
        let often = |memory: &mut GpuMemory| (0..10).map(|_| counts(memory)).find(Result::is_ok).unwrap_or_else(|| counts(memory));
        assert_eq!(often(&mut memory), Ok(()));
        let started = Instant::now();
        for _ in 0..100 {
            memory.sample();
        }
        eprintln!("{:.3} ms a sample", started.elapsed().as_secs_f64() * 10.0);
        let used = memory.sample().ligma;
        // None is handle 0, while one that's closed can be another test's by now
        for adapter in &mut memory.adapters.0 {
            let _ = unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: std::mem::take(adapter) }) };
        }
        assert_eq!(memory.sample().ligma, 0, "of cards that are gone");
        memory.adapters.1 -= LOOK_AGAIN;
        // Other tests may take or give back all there was meanwhile
        let mut both = (used, memory.sample().ligma);
        for _ in 0..10 {
            if (both.0 > 0) == (both.1 > 0) {
                break;
            }
            both = (GpuMemory::new().unwrap().sample().ligma, memory.sample().ligma);
        }
        assert_eq!(both.1 > 0, both.0 > 0, "once they're found again: {both:?}");
    }
}
