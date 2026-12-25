//! The GPU removed or reset while the renderer draws, as by a driver update or
//! crash, or Vello stopping after an error

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory4};

use super::super::super::present::Device;
use super::super::super::validation::EXPECTED;
use super::super::super::vello::FAIL_START;
use super::super::{Gpu, FAIL_VELLO, LOSE_VELLO, STOP_VELLO};
use super::stage::{Fixture, Stage};
use super::{data, near, Look};

/// The GPU this process draws with, which there's one of however often it's
/// opened
fn gpu() -> windows::core::Result<ID3D12Device> {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }?;
    super::super::hardware_adapter(&factory).map(|(_, device)| device)
}

/// Taken from a renderer again and again, at rest, as it moves and as it
/// starts, the GPU's missed at once, nothing crashes, and the next renderer
/// draws the same, with nothing left of those before
#[test]
fn removed() {
    super::close();
    let mut held = Vec::new();
    for scene in ["shaders", "glass_layers"] {
        let fixture = Fixture::open(&data().join(format!("scenes/{scene}.zip")));
        let look = Look { size: (900, 700), ..super::scenes::first(scene) }.on_pixels();
        let open = || {
            let mut stage = Stage::open(&fixture, true, None);
            stage.tab("lost");
            stage.send(&fixture.frames[0], |header| look.put(header));
            stage
        };
        let truth = open().still();
        for after in [None, Some(0), Some(7), Some(20), Some(45), Some(90), Some(160), Some(300), None] {
            let test = format!("lost::removed::{scene} after {after:?}");
            let mut stage = open();
            match after {
                Some(after) => std::thread::sleep(Duration::from_millis(after)),
                None => {
                    super::check(&test, &stage.still(), "drawn before", &truth, &near(scene));
                    held.push(super::soak::handles());
                    stage.look(look.moved(300.0, 0.0));
                }
            }
            *EXPECTED.lock().unwrap() = Some(Vec::new());
            let at = Instant::now();
            unsafe { gpu().unwrap().cast::<ID3D12Device5>().unwrap().RemoveDevice() }
            while !stage.lost() {
                assert!(at.elapsed() < Duration::from_secs(2), "{test}: not noticed");
                std::thread::sleep(Duration::from_millis(1));
            }
            let noticed = at.elapsed();
            // Another's opened while the last still has it, as in the app
            let ending = std::thread::spawn(move || drop(stage));
            Device::open().unwrap_or_else(|error| panic!("{test}: not opened again: {error}"));
            println!("{test}: noticed in {noticed:.0?}, opened again in {:.0?}", at.elapsed() - noticed);
            ending.join().unwrap();
            // Lists can't be opened again on a GPU that's gone, so what's
            // still recorded goes into closed ones, the spare for one more
            let found = EXPECTED.lock().unwrap().take().unwrap();
            let wrong: Vec<_> = found.iter().filter(|found| !["ERROR #547:", "ERROR #527:"].iter().any(|closed| found.starts_with(closed))).collect();
            assert!(wrong.is_empty(), "{test}: {wrong:#?}");
        }
    }
    println!("lost::removed: handles and threads at rest: {held:?}");
    let grew = held[held.len() - 1].0.saturating_sub(held[1].0);
    assert!(grew < 60, "lost::removed: {grew} handles left behind: {held:?}");
}

/// Skia uses what it makes without asking whether it was, so on a GPU that's
/// gone there's something for each, of any size it grows to
#[test]
fn spared() {
    super::close();
    let device = Device::open().unwrap();
    let gpu = Gpu::new(&device, 64, 64).unwrap();
    let on = &device.device;
    *EXPECTED.lock().unwrap() = Some(Vec::new());
    unsafe { on.cast::<ID3D12Device5>().unwrap().RemoveDevice() }
    let direct = D3D12_COMMAND_LIST_TYPE_DIRECT;
    let allocator: ID3D12CommandAllocator = unsafe { on.CreateCommandAllocator(direct) }.expect("an allocator");
    let _: ID3D12GraphicsCommandList = unsafe { on.CreateCommandList(0, direct, &allocator, None) }.expect("a list");
    let _: ID3D12Fence = unsafe { on.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
    let kinds = [D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, D3D12_DESCRIPTOR_HEAP_TYPE_DSV];
    for (at, kind) in kinds.into_iter().enumerate() {
        for size in [32, 256, 2048] {
            for flags in [D3D12_DESCRIPTOR_HEAP_FLAG_NONE, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE].into_iter().take(if at < 2 { 2 } else { 1 }) {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: size, Flags: flags, NodeMask: 0 };
                let made: windows::core::Result<ID3D12DescriptorHeap> = unsafe { on.CreateDescriptorHeap(&desc) };
                assert!(made.is_ok(), "no heap of {size} of {kind:?} {flags:?}: {made:?}");
            }
        }
    }
    // Neither does one that starts on it crash
    assert!(Gpu::new(&device, 64, 64).is_err(), "started on a GPU that's gone");
    drop(gpu);
    EXPECTED.lock().unwrap().take();
}

/// How many of its tiles Skia drew
fn by_skia(stage: &Stage) -> usize {
    stage.sizes().iter().find(|(name, _)| *name == "tiles of Skia's").unwrap().1
}

/// Opens `scene` once `trouble` is set off, and once it's still again it has
/// to be as without, by Vello but for `left` tiles
fn troubled(test: &str, scene: &str, left: usize, trouble: impl FnOnce()) {
    let look = Look { size: (900, 700), ..super::scenes::first(scene) }.on_pixels();
    super::open(&format!("scenes/{scene}"), true, |open| {
        let truth = open.fresh(look);
        trouble();
        let stage = open.start(look);
        let shown = stage.still();
        assert_eq!(by_skia(stage), left, "{test}: tiles left as Skia drew them");
        super::check(test, &shown, "drawn without", &truth, &near(scene));
    });
}

/// Vello stops with tiles not yet checked, which Skia draws meanwhile
#[test]
fn vello_stopped() {
    troubled("lost::vello_stopped", "interface", 0, || STOP_VELLO.store(true, Ordering::SeqCst));
    assert!(!STOP_VELLO.load(Ordering::SeqCst), "lost::vello_stopped: it never stopped");
}

/// Vello can't make a buffer or texture anymore as it draws, which it says
/// rather than close Ligma
#[test]
fn vello_lost() {
    for scene in ["blurs", "patterns", "images", "glass_layers", "gradients"] {
        troubled(&format!("lost::vello_lost::{scene}"), scene, 0, || LOSE_VELLO.store(true, Ordering::SeqCst));
        assert!(!LOSE_VELLO.load(Ordering::SeqCst), "lost::vello_lost::{scene}: it never was");
    }
}

/// Vello can't draw a tile, for something that passes
#[test]
fn vello_failed_twice() {
    troubled("lost::vello_failed_twice", "interface", 0, || *FAIL_VELLO.lock().unwrap() = ("shared texture", 2));
    assert_eq!(FAIL_VELLO.lock().unwrap().1, 0, "lost::vello_failed_twice: it never failed");
}

/// A tile Vello never could draw isn't tried again and again
#[test]
fn vello_never_could() {
    troubled("lost::vello_never_could", "interface", 1, || *FAIL_VELLO.lock().unwrap() = ("atlas full", 1));
}

/// Vello doesn't start, and does the next time
#[test]
fn vello_didnt_start() {
    super::close();
    FAIL_START.store(1, Ordering::SeqCst);
    troubled("lost::vello_didnt_start", "interface", 0, || {});
    assert_eq!(FAIL_START.load(Ordering::SeqCst), 0, "lost::vello_didnt_start: it started");
}
