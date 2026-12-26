//! What the GPU's driver keeps of the process's own memory, beside what it
//! mirrors of the GPU's. NVIDIA's has an allocator of its own (mimalloc),
//! which takes a GB of addresses at once and commits parts of it as it needs,
//! so it's in none of the heaps `heap` counts, and its shader compiler has
//! another. Most of it is for pipelines, then for command allocators, half a
//! megabyte each once a list's been recorded with them, however little is in
//! it. Each queue maps 12 MB more. None of these fail, they're for a recording
//! of a big file of your own, as `heap` is:
//! `renderer-tests driver:: --ignored --nocapture --test-threads=1`. A program
//! the driver hasn't seen by that name before has it compile all there is,
//! which takes far more, so run it twice

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::super::{gpu_census, present::Device};
use super::heap::{self, blocks, say_blocks, watch_blocks};
use super::stage::Till;
use super::Look;

const MB: f64 = 1048576.0;

/// MB committed and in memory of the driver's block, then of the one its
/// compiler has, which are in modules of their own
fn kept() -> [f64; 4] {
    let mut kept = [0.0; 4];
    for (base, sizes) in blocks().into_iter().filter(|(_, sizes)| sizes[0] >= 512 << 20 && sizes[0] < 2 << 30) {
        let at = if heap::reserved_by(base).iter().any(|name| name.contains("comp")) { 2 } else { 0 };
        kept[at] += sizes[1] as f64 / MB;
        kept[at + 1] += sizes[2] as f64 / MB;
    }
    kept
}

/// MB committed of what the kernel's side of the driver maps for the
/// processor to read too, in blocks of 32 MB no one here reserved
fn mapped() -> f64 {
    blocks().into_iter().filter(|(base, sizes)| sizes[0] == 32 << 20 && heap::reserved_by(*base).is_empty()).map(|(_, sizes)| sizes[1] as f64 / MB).sum()
}

fn settle() {
    std::thread::sleep(Duration::from_millis(1200));
}

type Make = unsafe extern "system" fn(*mut c_void, *const c_void, *const windows::core::GUID, *mut *mut c_void) -> windows::core::HRESULT;

static MAKES: OnceLock<[Make; 2]> = OnceLock::new();
/// Whether each pipeline's for compute, its programs' bytes, and what making
/// it added to the driver's block and its compiler's, committed and in memory
static PIPELINES: Mutex<Vec<(bool, usize, [f64; 4])>> = Mutex::new(Vec::new());

/// One at a time, or what each adds couldn't be told
unsafe fn made(kind: usize, programs: usize, this: *mut c_void, desc: *const c_void, iid: *const windows::core::GUID, out: *mut *mut c_void) -> windows::core::HRESULT {
    let mut made = PIPELINES.lock().unwrap();
    let before = kept();
    let result = unsafe { MAKES.wait()[kind](this, desc, iid, out) };
    let after = kept();
    made.push((kind == 1, programs, std::array::from_fn(|at| after[at] - before[at])));
    result
}

unsafe extern "system" fn graphics(this: *mut c_void, desc: *const c_void, iid: *const windows::core::GUID, out: *mut *mut c_void) -> windows::core::HRESULT {
    let of = unsafe { &*desc.cast::<D3D12_GRAPHICS_PIPELINE_STATE_DESC>() };
    unsafe { made(0, of.VS.BytecodeLength + of.PS.BytecodeLength, this, desc, iid, out) }
}

unsafe extern "system" fn compute(this: *mut c_void, desc: *const c_void, iid: *const windows::core::GUID, out: *mut *mut c_void) -> windows::core::HRESULT {
    let of = unsafe { &*desc.cast::<D3D12_COMPUTE_PIPELINE_STATE_DESC>() };
    unsafe { made(1, of.CS.BytecodeLength, this, desc, iid, out) }
}

/// Has what each pipeline takes from here on kept for `say_pipelines`
fn watch_pipelines(device: &ID3D12Device) {
    use super::super::super::shader_cache::replace;
    MAKES.get_or_init(|| unsafe {
        let table = device.vtable();
        let put = |slot: *const c_void, with: Make| std::mem::transmute::<*const c_void, Make>(replace(slot as *mut *const c_void, with as *const c_void).unwrap());
        [put(std::ptr::addr_of!(table.CreateGraphicsPipelineState).cast(), graphics), put(std::ptr::addr_of!(table.CreateComputePipelineState).cast(), compute)]
    });
}

fn say_pipelines() {
    let mut all = std::mem::take(&mut *PIPELINES.lock().unwrap());
    all.sort_by(|a, b| b.2[0].total_cmp(&a.2[0]));
    for (compute, what) in [(true, "compute"), (false, "graphics")] {
        let of = || all.iter().filter(|made| made.0 == compute);
        let sum = |at: usize| of().map(|(_, _, added)| added[at]).sum::<f64>();
        println!("driver: {} {what} pipelines, {} KB of programs, {:.1} MB of the driver's, {:.1} of it in memory, its compiler's {:.1}, the most {:.1?}", of().count(), of().map(|made| made.1).sum::<usize>() >> 10, sum(0), sum(1), sum(2), of().take(6).map(|made| made.2[0]).collect::<Vec<_>>());
    }
}

/// Who has the big blocks, and what each part of starting adds to them
#[test]
#[ignore = "only says what it takes"]
fn starts() {
    use super::super::super::vello;
    use super::super::Gpu;
    watch_blocks();
    let say = |what: &str| {
        settle();
        println!("driver: {what}: private {:.1}", heap::private() as f64 / MB);
        say_blocks();
    };
    say("nothing");
    let device = Device::open().unwrap();
    say("the GPU's opened");
    let mut gpu = Gpu::new(&device, 64, 64).unwrap();
    say("Skia's and Vello's devices");
    watch_pipelines(&device.device);
    let opened = gpu.vello.take();
    let made = vello::start(&gpu.device, gpu.adapters.vello.clone(), opened).recv().unwrap().unwrap();
    say("Vello");
    say_pipelines();
    drop(made);
    say("Vello let go of");
}

#[link(name = "d3dcompiler")]
extern "system" {
    fn D3DCompile(source: *const u8, size: usize, name: *const u8, defines: *const u8, include: *const u8, entry: *const u8, target: *const u8, flags: u32, more: u32, code: *mut Option<ID3DBlob>, errors: *mut Option<ID3DBlob>) -> windows::core::HRESULT;
}

/// Another each time, by when it is too, or the driver would have it already
fn program(at: usize) -> ID3DBlob {
    let salt = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as usize % 99_991;
    let lines: String = (0..60).map(|line| format!("v = v * {}.5 + sin(v.yzxw) * k.x; if (v.x > {}) v.y += values[i.x + {line}];\n", at + line, salt + line)).collect();
    let source = format!("cbuffer c : register(b0) {{ uint4 k; }} RWStructuredBuffer<float> values : register(u0);\n[numthreads(64, 1, 1)] void main(uint3 i : SV_DispatchThreadID) {{ float4 v = i.xyzx;\n{lines} values[i.x] = v.x + v.y; }}");
    let (mut code, none) = (None, std::ptr::null());
    unsafe { D3DCompile(source.as_ptr(), source.len(), none, none, none, c"main".as_ptr().cast(), c"cs_5_0".as_ptr().cast(), 0, 0, &mut code, std::ptr::null_mut()) }.ok().unwrap();
    code.unwrap()
}

fn buffer(size: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    }
}

/// What the driver's blocks grow by for many of each thing made with it, and
/// what's left of that once they're let go of
#[test]
#[ignore = "only says what it takes"]
fn each() {
    type Kept = Vec<windows::core::IUnknown>;
    watch_blocks();
    // Before `shader_cache` would keep them on disk
    let programs: Vec<ID3DBlob> = (0..40).map(program).collect();
    let device: ID3D12Device = Device::open().unwrap().device;
    let default = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let direct = D3D12_COMMAND_LIST_TYPE_DIRECT;
    let resource = |desc: &D3D12_RESOURCE_DESC| {
        let mut made: Option<ID3D12Resource> = None;
        unsafe { device.CreateCommittedResource(&default, D3D12_HEAP_FLAG_NONE, desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.unwrap();
        made.unwrap()
    };
    let pair = [resource(&buffer(1 << 20)), resource(&buffer(1 << 20))];
    // A list with `count` copies recorded, never run
    let recorded = |count: u64, reset: bool| -> Kept {
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(direct).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, direct, &allocator, None).unwrap();
            for at in 0..count {
                list.CopyBufferRegion(&pair[0], at % 4096 * 4, &pair[1], at % 4096 * 4, 4);
            }
            list.Close().unwrap();
            if reset {
                allocator.Reset().unwrap();
                list.Reset(&allocator, None).unwrap();
                list.Close().unwrap();
            }
            vec![allocator.cast().unwrap(), list.cast().unwrap()]
        }
    };
    let descriptors = |kind, count, flags| -> Kept {
        let heap: ID3D12DescriptorHeap = unsafe { device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: count, Flags: flags, NodeMask: 0 }) }.unwrap();
        vec![heap.cast().unwrap()]
    };
    let signature = |constants: u32| -> ID3D12RootSignature {
        let parameters = [D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: constants } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }, D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }];
        let desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 2, pParameters: parameters.as_ptr(), ..Default::default() };
        let mut blob = None;
        unsafe {
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).unwrap();
            let blob = blob.unwrap();
            device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize())).unwrap()
        }
    };
    let shared = signature(4);
    let compute = |at: usize| -> Kept {
        let code = &programs[at];
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: unsafe { std::mem::transmute_copy(&shared) },
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: unsafe { code.GetBufferPointer() }, BytecodeLength: unsafe { code.GetBufferSize() } },
            ..Default::default()
        };
        vec![unsafe { device.CreateComputePipelineState::<ID3D12PipelineState>(&desc) }.unwrap().cast().unwrap()]
    };
    let texture = |side: u32| D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: side as u64, Height: side, DepthOrArraySize: 1, MipLevels: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..Default::default() };
    let (seen, unseen) = (D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, D3D12_DESCRIPTOR_HEAP_FLAG_NONE);
    let views = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    type Make<'a> = Box<dyn Fn(usize) -> Kept + 'a>;
    let ways: Vec<(&str, usize, Make)> = vec![
        ("allocators", 64, Box::new(|_| vec![unsafe { device.CreateCommandAllocator::<ID3D12CommandAllocator>(direct) }.unwrap().cast().unwrap()])),
        ("allocators with an empty list", 64, Box::new(|_| recorded(0, false))),
        ("times 16 lists of one allocator", 4, Box::new(|_| unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(direct).unwrap();
            let lists = (0..16).map(|_| {
                let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, direct, &allocator, None).unwrap();
                list.Close().unwrap();
                list.cast().unwrap()
            });
            lists.chain([allocator.cast().unwrap()]).collect()
        })),
        ("times 16 allocators of one list", 4, Box::new(|_| unsafe {
            let allocators: Vec<ID3D12CommandAllocator> = (0..16).map(|_| device.CreateCommandAllocator(direct).unwrap()).collect();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, direct, &allocators[0], None).unwrap();
            list.Close().unwrap();
            for allocator in &allocators[1..] {
                list.Reset(allocator, None).unwrap();
                list.CopyBufferRegion(&pair[0], 0, &pair[1], 0, 4);
                list.Close().unwrap();
            }
            allocators.iter().map(|allocator| allocator.cast().unwrap()).chain([list.cast().unwrap()]).collect()
        })),
        ("allocators with a copying one", 64, Box::new(|_| unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None).unwrap();
            vec![allocator.cast().unwrap(), list.cast().unwrap()]
        })),
        ("lists of 10000 copies", 16, Box::new(|_| recorded(10_000, false))),
        ("lists of 10000 copies, reset", 16, Box::new(|_| recorded(10_000, true))),
        ("queues", 2, Box::new(|_| vec![unsafe { device.CreateCommandQueue::<ID3D12CommandQueue>(&Default::default()) }.unwrap().cast().unwrap()])),
        ("fences", 256, Box::new(|_| vec![unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.unwrap().cast().unwrap()])),
        ("heaps of 2048 descriptors seen", 32, Box::new(|_| descriptors(views, 2048, seen))),
        ("heaps of 4096 descriptors", 32, Box::new(|_| descriptors(views, 4096, unseen))),
        ("a heap of a million descriptors seen", 1, Box::new(|_| descriptors(views, 1_000_000, seen))),
        ("signatures", 64, Box::new(|at| vec![signature(5 + at as u32 % 50).cast().unwrap()])),
        ("compute pipelines", 40, Box::new(compute)),
        ("buffers of 64 KB", 1000, Box::new(|_| vec![resource(&buffer(64 << 10)).cast().unwrap()])),
        ("textures of 256 by 256", 1000, Box::new(|_| vec![resource(&texture(256)).cast().unwrap()])),
    ];
    settle();
    println!("\ndriver: the device alone: {:.1?} MB committed and in memory, and its compiler's", kept());
    for (what, count, make) in &ways {
        let (before, private, had) = (kept(), heap::private(), mapped());
        let made: Vec<Kept> = (0..*count).map(make).collect();
        settle();
        let (held, private_held, has) = (kept(), heap::private(), mapped());
        drop(made);
        settle();
        // What it's given back it looks at as it's next asked for something
        drop(recorded(1, false));
        settle();
        let (after, private_after) = (kept(), heap::private());
        let mb = |now: usize| (now as f64 - private as f64) / MB;
        println!("driver: {count} {what}: {:+.1} MB, its compiler {:+.1}, mapped {:+.1}, private {:+.1}; let go of {:+.1}, {:+.1}, private {:+.1}", held[0] - before[0], held[2] - before[2], has - had, mb(private_held), after[0] - before[0], after[2] - before[2], mb(private_after));
    }
    nudges(&device);
}

/// How many command lists there are, and allocators, with LIGMA_NATIVE_CENSUS=1
fn lists() -> [usize; 2] {
    let report = gpu_census::report();
    ["command list", "command allocator"].map(|kind| {
        let of = |line: &str| line.split_once(" MB")?.1.trim_start().split_once(' ').filter(|(_, what)| what.starts_with(kind))?.0.parse::<usize>().ok();
        report.lines().filter_map(of).sum()
    })
}

/// What makes the driver look at what of its memory it may give back, tried
/// one after another at rest: a thread that has it make each of these, then
/// goes
fn nudges(device: &ID3D12Device) {
    let ways: [(&str, fn(&ID3D12Device)); 4] = [
        ("nothing", |_| {}),
        ("a fence", |device| drop(unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) })),
        ("an allocator and list", |device| unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            drop(device.CreateCommandList::<_, _, ID3D12GraphicsCommandList>(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None));
        }),
        ("a heap of descriptors", |device| drop(unsafe { device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 4096, ..Default::default() }) })),
    ];
    for (what, act) in ways {
        for time in 1..=2 {
            let (before, private) = (kept(), heap::private());
            let began = Instant::now();
            std::thread::scope(|scope| scope.spawn(|| act(device)).join().unwrap());
            let took = began.elapsed();
            settle();
            let after = kept();
            println!("driver: nudged by {what}, {time}: the driver's {:.1} to {:.1}, in memory {:.1} to {:.1}, its compiler's {:.1} to {:.1}, private {:+.1}, in {:.2} ms", before[0], after[0], before[1], after[1], before[2], after[2], (heap::private() as f64 - private as f64) / MB, took.as_secs_f64() * 1e3);
        }
    }
}

/// A big file open in a tab, and another opened, moved over, closed and left
/// alone, over and over: what the driver, the heaps and the process hold
/// after each. LIGMA_VISUAL_OWN as in `heap`, and LIGMA_VISUAL_TABS how many
#[test]
#[ignore = "only says what it takes"]
fn tabs() {
    let set = |name: &str, or: usize| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(or);
    let own = std::env::var("LIGMA_VISUAL_OWN").unwrap_or("scenes/dense|-10|-10|0.05".into());
    let parts: Vec<&str> = own.split('|').collect();
    let at = |index: usize| parts[index].parse::<f64>().unwrap();
    let look = Look::new(at(1), at(2), at(3), (1920, 1080));
    super::stage::FETCHES.store(8, std::sync::atomic::Ordering::Relaxed);
    watch_blocks();
    let watched = std::env::var_os("LIGMA_VISUAL_EACH").is_some();
    if watched {
        watch_pipelines(&Device::open().unwrap().device);
    }
    let mut rounds: Vec<[f64; 6]> = Vec::new();
    super::open(parts[0], true, |open| {
        let fixture = open.fixture.clone();
        let stage = open.tab();
        println!();
        let mut rested = |stage: &super::Stage, what: &str| {
            std::thread::sleep(Duration::from_millis(3800));
            stage.sleep();
            std::thread::sleep(Duration::from_millis(1500));
            let ([committed, inside, compiler, _], [private, used, heaps]) = (kept(), heap::heaps());
            let gpu = super::memory::gpu_used() as f64 / MB;
            let held = [committed, inside, private as f64 / MB, used as f64 / MB, heaps as f64 / MB, gpu];
            let [lists, allocators] = lists();
            println!("driver: {what}: {:.1} mapped, {lists} lists of {allocators} allocators, the driver's {:.1}, {:.1} of it in memory, its compiler's {compiler:.1}, private {:.1}, heaps {:.1} in use of {:.1}, the GPU's {:.0}", mapped(), held[0], held[1], held[2], held[3], held[4], held[5]);
            println!("  {}", heap::kinds(0));
            rounds.push(held);
        };
        rested(stage, "nothing open");
        if watched {
            say_pipelines();
        }
        say_blocks();
        stage.send(&fixture.frames[0], |header| look.put(header));
        stage.rest(Till::Still);
        rested(stage, "open");
        if watched {
            say_pipelines();
        }
        say_blocks();
        // The one there is for the GPU, so the same as the renderer's
        let device = std::env::var_os("LIGMA_VISUAL_NUDGE").map(|_| Device::open().unwrap().device);
        if let Some(device) = &device {
            nudges(device);
        }
        let (first, last) = stage.here();
        let began = Instant::now();
        for number in 1..=set("LIGMA_VISUAL_TABS", 20) {
            let other = format!("other {number}");
            stage.tab(&other).send(&fixture.frames[0], |header| look.put(header));
            stage.rest(Till::Still);
            for step in 0..200 {
                if let Some(look) = super::steady::moved(look, step as f64 / 50.0) {
                    stage.look(look);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            stage.rest(Till::Still);
            stage.back(first.clone(), last.clone());
            stage.look(look);
            stage.closed(&other);
            rested(stage, &format!("{number} more tabs closed, {:.0} s", began.elapsed().as_secs_f64()));
        }
        if let Some(device) = &device {
            nudges(device);
        }
        say_blocks();
        if gpu_census::on() {
            println!("{}", gpu_census::report());
        }
    });
    // By how much each goes up a tab, once the first five have settled
    let settled = &rounds[rounds.len().min(7)..];
    let middle = (settled.len() as f64 - 1.0) / 2.0;
    let slope = |at: usize| settled.iter().enumerate().map(|(x, held)| (x as f64 - middle) * held[at]).sum::<f64>() / settled.iter().enumerate().map(|(x, _)| (x as f64 - middle).powi(2)).sum::<f64>();
    if settled.len() > 2 {
        println!("driver: MB more a tab after the first five: the driver's {:+.2}, {:+.2} in memory, private {:+.2}, heaps {:+.2} in use of {:+.2}, the GPU's {:+.2}", slope(0), slope(1), slope(2), slope(3), slope(4), slope(5));
    }
}
