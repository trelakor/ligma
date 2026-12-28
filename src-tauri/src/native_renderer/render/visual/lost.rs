//! The GPU removed or reset while the renderer draws, as by a driver update or
//! crash, or Vello stopping after an error

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, Interface};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory4};

use super::super::super::clocks::{driver, Clocks, SleepMode};
use super::super::super::committed::LOSE;
use super::super::super::present::Device;
use super::super::super::spares::{is_elsewhere, spare, BUFFER};
use super::super::super::uploads::copied_in_test;
use super::super::super::validation::EXPECTED;
use super::super::super::vello::FAIL_START;
use super::super::{Gpu, FAIL_VELLO, LOSE_VELLO, STOP_VELLO};
use super::stage::{Fixture, Stage};
use super::{data, near, Look, Set};

/// The GPU this process draws with, which there's one of however often it's
/// opened
fn gpu() -> windows::core::Result<ID3D12Device> {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }?;
    super::super::hardware_adapter(&factory).map(|(_, device)| device)
}

/// Waits till this process has next to nothing running for a while, returning
/// how long till then
fn idle() -> Duration {
    let started = Instant::now();
    let (mut since, mut last) = (started, super::steady::cpu_time());
    while since.elapsed() < Duration::from_millis(500) {
        assert!(started.elapsed() < Duration::from_secs(60), "never at rest");
        std::thread::sleep(Duration::from_millis(50));
        let now = super::steady::cpu_time();
        // It's counted in steps of 16 ms, one of which may be any thread's
        // waking up
        if now - last > 0.02 {
            (since, last) = (Instant::now(), now);
        }
    }
    since - started
}

/// Taken from a renderer again and again, at rest, as it moves and as it
/// starts, the GPU's missed at once, nothing crashes, and the next renderer
/// draws the same, with nothing left of those before
#[test]
fn removed() {
    super::close();
    // Windows' own renderer goes on with what it draws once it's removed,
    // and crashes as that's let go of, so there it's only while at rest, with
    // nothing being drawn behind what's shown either
    let software = std::env::var_os("LIGMA_VISUAL_SOFTWARE").is_some();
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
                Some(_) if software => {
                    stage.still();
                }
                Some(after) => std::thread::sleep(Duration::from_millis(after)),
                None => {
                    super::check(&test, &stage.still(), "drawn before", &truth, &near(scene));
                    held.push(super::soak::handles());
                    if !software {
                        stage.look(look.moved(300.0, 0.0));
                    }
                }
            }
            if software {
                println!("{test}: nothing running after {:.0?}", idle());
            }
            *EXPECTED.lock().unwrap() = Some(Vec::new());
            let at = Instant::now();
            let gone = gpu().unwrap();
            unsafe { gone.cast::<ID3D12Device5>().unwrap().RemoveDevice() }
            if software {
                stage.look(look.moved(300.0, 0.0));
            }
            while !stage.lost() {
                assert!(at.elapsed() < Duration::from_secs(2), "{test}: not noticed");
                std::thread::sleep(Duration::from_millis(1));
            }
            let noticed = at.elapsed();
            let why = super::super::super::hung::why(&gone);
            drop(gone);
            // Empty, as D3D12 only fills it in where the GPU got stuck, but
            // there
            assert!(why.contains("lists recorded"), "{test}: {why}");
            // Another's opened while the last still has it, as in the app
            let ending = std::thread::spawn(move || drop(stage));
            Device::open().unwrap_or_else(|error| panic!("{test}: not opened again: {error}"));
            println!("{test}: noticed in {noticed:.0?}, opened again in {:.0?}", at.elapsed() - noticed);
            ending.join().unwrap();
            // Lists can't be opened again on a GPU that's gone, so what's
            // still recorded goes into closed ones, the spare for one more,
            // whose one allocator is every list's by then. So any of these
            // of a list or allocator that's open or closed as it shouldn't
            // be is said. And what's recorded takes the spare buffer to be
            // as big as was asked for. Nor can the spare fence be shared, which
            // Vello starting meanwhile asks for
            let found = EXPECTED.lock().unwrap().take().unwrap();
            let expected = |found: &String| ["#527:", "#540:", "#543:", "#547:", "#837:", "#1041:"].iter().any(|open| found.starts_with(&format!("ERROR {open}"))) || found.contains("'Ligma spare buffer'") || found.contains(&format!("only has {BUFFER} bytes"));
            let wrong: Vec<_> = found.iter().filter(|found| !expected(found)).collect();
            assert!(wrong.is_empty(), "{test}: {wrong:#?}");
        }
    }
    println!("lost::removed: handles and threads at rest: {held:?}");
    let grew = held[held.len() - 1].0.saturating_sub(held[1].0);
    assert!(grew < 60, "lost::removed: {grew} handles left behind: {held:?}");
}

/// What the GPU may still be copying is kept for good where it can't be told
/// when it's done, but on one that's gone, which can't be opened again till
/// all of it is let go of. Where only being woken for it fails it's waited for
#[test]
fn kept_while_copied() {
    super::close();
    let device = Device::open().unwrap().device;
    assert_eq!(copied_in_test(&device, 0), (Some(true), 2));
    assert_eq!(copied_in_test(&device, 2), (Some(true), 2), "not waited for");
    assert_eq!(copied_in_test(&device, 1), (None, 0), "let go of as it may still be copied");
    *EXPECTED.lock().unwrap() = Some(Vec::new());
    assert_eq!(copied_in_test(&device, 3), (None, 2), "kept on a GPU that's gone");
    EXPECTED.lock().unwrap().take();
}

/// Skia uses what it makes without asking whether it was, so on a GPU that's
/// gone there's something for each, of any size it grows to
#[test]
fn spared() {
    super::close();
    let device = Device::open().unwrap();
    let gpu = Gpu::new(&device, 64, 64).unwrap();
    let on = &device.device;
    // One with memory of its own, and one in a heap
    let upload = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: 100_000,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let heap = D3D12_HEAP_DESC { SizeInBytes: 1 << 20, Properties: upload, Alignment: 0, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS };
    let (mut own, mut placed, mut held) = (None::<ID3D12Resource>, None::<ID3D12Resource>, None::<ID3D12Heap>);
    unsafe {
        on.CreateCommittedResource(&upload, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut own).unwrap();
        on.CreateHeap(&heap, &mut held).unwrap();
        on.CreatePlacedResource(held.as_ref().unwrap(), 0, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut placed).unwrap();
    }
    *EXPECTED.lock().unwrap() = Some(Vec::new());
    // The spare buffer's too small for what's written, so it's written
    // elsewhere even where D3D12 could map it, as just as the GPU goes
    let (spare, mut at) = (spare().unwrap(), std::ptr::null_mut());
    unsafe { spare.Map(0, Some(&D3D12_RANGE::default()), Some(&mut at)) }.unwrap();
    assert!(is_elsewhere(at), "D3D12 mapped the spare buffer itself");
    unsafe { spare.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 100_000 })) }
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
    for (buffer, kind) in [(own.unwrap(), "of its own"), (placed.unwrap(), "in a heap")] {
        let mut at = std::ptr::null_mut();
        unsafe { buffer.Map(0, Some(&D3D12_RANGE::default()), Some(&mut at)) }.unwrap_or_else(|error| panic!("nowhere to write in place of memory {kind}: {error}"));
        unsafe { at.cast::<u8>().write_bytes(1, 100_000) }
        // Never mapped by D3D12, so its checks would say
        unsafe { buffer.Unmap(0, None) }
    }
    // Neither does one that starts on it crash
    assert!(Gpu::new(&device, 64, 64).is_err(), "started on a GPU that's gone");
    drop(gpu);
    let unmapped: Vec<String> = EXPECTED.lock().unwrap().take().unwrap().into_iter().filter(|found| found.contains("::Unmap:")).collect();
    assert!(unmapped.is_empty(), "{unmapped:#?}");
}

/// The GPU's lost as what's being drawn takes more memory for its shaders'
/// constants than anything before, which Skia writes to all the same
#[test]
fn needs_more_constants() {
    use skia_safe::gradient::{shaders, Colors, Gradient, Interpolation};
    use skia_safe::{gpu, AlphaType, Color4f, ColorType, ImageInfo, Paint, Point, Rect, TileMode};
    super::close();
    let mut on = Gpu::new(&Device::open().unwrap(), 256, 256).unwrap();
    let info = ImageInfo::new((256, 256), ColorType::RGBA8888, AlphaType::Premul, None);
    let mut surface = gpu::surfaces::render_target(&mut on.context, gpu::Budgeted::No, &info, 1, None, None, false, None).unwrap();
    let mut draw = |context: &mut gpu::DirectContext, times: u32| {
        for at in 0..times {
            // Each with constants of its own, and none drawn with another
            let ends = (Point::new(0.0, 0.0), Point::new(1.0 + at as f32, 200.0));
            let mut paint = Paint::default();
            let colors = [Color4f::new(1.0, at as f32 / 4096.0, 0.0, 0.5), Color4f::new(0.0, 0.0, 1.0, 1.0)];
            paint.set_shader(shaders::linear_gradient(ends, &Gradient::new(Colors::new(&colors, None, TileMode::Clamp, None), Interpolation::default()), None));
            surface.canvas().draw_rect(Rect::from_wh(100.0, 100.0), &paint);
        }
        let _ = context.flush_and_submit();
    };
    draw(&mut on.context, 8);
    if super::software() {
        idle();
    }
    *EXPECTED.lock().unwrap() = Some(Vec::new());
    let _lose = Set::to(&LOSE, 256 << 10);
    // Each takes 256 bytes or more, and there are 128 KiB to begin with
    draw(&mut on.context, 700);
    assert_eq!(LOSE.load(Ordering::SeqCst), 0, "no more room was asked for");
    drop(surface);
    drop(on);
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
    let _stops = Set::to(&STOP_VELLO, false);
    troubled("lost::vello_stopped", "interface", 0, || STOP_VELLO.store(true, Ordering::SeqCst));
    assert!(!STOP_VELLO.load(Ordering::SeqCst), "lost::vello_stopped: it never stopped");
}

/// Vello can't make a buffer or texture anymore as it draws, which it says
/// rather than close Ligma
#[test]
fn vello_lost() {
    for scene in ["blurs", "patterns", "images", "glass_layers", "gradients"] {
        let _lost = Set::to(&LOSE_VELLO, false);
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
    let _fails = Set::to(&FAIL_START, 1);
    troubled("lost::vello_didnt_start", "interface", 0, || {});
    assert_eq!(FAIL_START.load(Ordering::SeqCst), 0, "lost::vello_didnt_start: it started");
}

/// The GPU's clocks are asked for anew of one opened after it was lost, and
/// nothing more of the one that's gone. A driver that says no isn't asked
/// again, and none is with battery saver on
#[test]
fn clocks() {
    let moves = |clocks: &mut Clocks| (0..5).for_each(|x| clocks.view(x as f64, 0.0, 9.0, 9.0));
    static CALLS: Mutex<Vec<(usize, u8)>> = Mutex::new(Vec::new());
    unsafe extern "C" fn yes(device: *mut c_void, mode: *const SleepMode) -> i32 {
        CALLS.lock().unwrap().push((device as usize, (*mode).boost));
        0
    }
    unsafe extern "C" fn no(device: *mut c_void, mode: *const SleepMode) -> i32 {
        yes(device, mode);
        -1
    }
    // One there isn't, and one without the call
    assert!([w!("ligma-none.dll"), w!("version.dll")].iter().all(|library| unsafe { driver(*library) }.is_none()));
    let calls = || std::mem::take(&mut *CALLS.lock().unwrap());
    super::close();
    let device = Device::open().unwrap();
    let at = device.device.as_raw() as usize;
    let mut clocks = Clocks::with(&device.device, no, || false);
    moves(&mut clocks);
    std::thread::sleep(Duration::from_millis(1100));
    clocks.rest();
    moves(&mut clocks);
    drop(clocks);
    assert_eq!(calls(), [(at, 1)], "asked again of a driver that said no");
    let mut clocks = Clocks::with(&device.device, yes, || true);
    moves(&mut clocks);
    drop(clocks);
    assert_eq!(calls(), [], "asked with battery saver on");
    let mut clocks = Clocks::with(&device.device, yes, || false);
    moves(&mut clocks);
    while CALLS.lock().unwrap().is_empty() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(calls(), [(at, 1)]);
    // Looked at on and on where it stopped, as while nothing's shown of it
    let stopped = Instant::now();
    while CALLS.lock().unwrap().is_empty() {
        assert!(stopped.elapsed() < Duration::from_secs(3), "still asked for with the view still");
        clocks.view(4.0, 0.0, 9.0, 9.0);
        clocks.rest();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(calls(), [(at, 0)]);
    moves(&mut clocks);
    while CALLS.lock().unwrap().is_empty() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(calls(), [(at, 1)]);
    if super::software() {
        idle();
    }
    *EXPECTED.lock().unwrap() = Some(Vec::new());
    unsafe { device.device.cast::<ID3D12Device5>().unwrap().RemoveDevice() }
    drop(clocks);
    assert_eq!(calls(), [], "asked of a GPU that's gone");
    drop(device);
    let device = Device::open().unwrap();
    let at = device.device.as_raw() as usize;
    let mut clocks = Clocks::with(&device.device, yes, || false);
    moves(&mut clocks);
    drop(clocks);
    assert_eq!(calls(), [(at, 1), (at, 0)], "not asked of the one opened after");
    EXPECTED.lock().unwrap().take();
}
