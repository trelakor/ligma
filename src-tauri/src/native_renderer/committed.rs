//! A memory allocator for Skia that gives textures and buffers memory of
//! their own, freed the moment Skia lets go of them. Skia's own allocator
//! carves them out of heaps it grows to 32, 64 and 128 MB and never gives
//! back while anything at all is left in them, which held hundreds of MB
//! for a few images
//!
//! Memory of its own takes at least a 64 KiB page, and making it takes the
//! driver a while, up to a millisecond, so resources up to 1 MiB, and
//! render targets up to 32, share heaps of their kind instead, each freed
//! once nothing is left in it: textures small enough to be placed at 4 KiB,
//! masks and tables Skia makes by the thousand, other textures, render
//! targets small and big, and buffers to upload through. Every texture
//! starts out all transparent, wherever its memory comes from: Skia reads
//! parts of some before it writes them, as a blur does of a new layer or of
//! the copy of what's behind it, which in memory used before showed another
//! image's pixels. A render target placed in memory used before is cleared,
//! another texture copied zeros into, and one of its own is made zeroed
//! (see `Clears`)
//!
//! Skia takes C++ objects here, `GrD3DMemoryAllocator` and `GrD3DAlloc`, so
//! this lays them out as MSVC does: a vtable, starting with
//! `~SkRefCntBase` and `internal_dispose`, then the reference count

use std::ffi::c_void;
use std::sync::atomic::AtomicI32;
use std::sync::{Arc, Mutex};

use skia_safe::gpu::d3d::MemoryAllocator;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::ID3DDestructionNotifier;
use windows::Win32::Graphics::Direct3D12::{
    ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12DescriptorHeap, ID3D12Device, ID3D12Fence, D3D12_DESCRIPTOR_HEAP_DESC,
    D3D12_DESCRIPTOR_HEAP_TYPE_RTV, ID3D12GraphicsCommandList, ID3D12Heap, ID3D12Resource,
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_RESOURCE_ALIASING_BARRIER, D3D12_RESOURCE_BARRIER,
    D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_FLAG_NONE, D3D12_RESOURCE_BARRIER_TYPE_ALIASING, D3D12_CLEAR_VALUE, D3D12_FEATURE_D3D12_OPTIONS7, D3D12_FEATURE_DATA_D3D12_OPTIONS7, D3D12_HEAP_DESC,
    D3D12_HEAP_FLAGS, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES,
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    D3D12_RESOURCE_STATES, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
    D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// Its memory isn't cleared first, for heaps, whose resources are each
/// cleared as they're placed
const NOT_ZEROED: D3D12_HEAP_FLAGS = D3D12_HEAP_FLAGS(0x1000);

/// Most bytes of zeros kept to clear textures from, a band of rows at a time
const ZEROS_MAX: u64 = 4 << 20;

/// A kind of resource placed in shared heaps: the heaps', their size, or as
/// many times it as what's bigger takes, the steps resources are placed in,
/// and the largest placed
struct Kind {
    heap: D3D12_HEAP_TYPE,
    flags: D3D12_HEAP_FLAGS,
    slab: u64,
    slot: u64,
    largest: u64,
}

const TINY_TEXTURES: usize = 0;
const TEXTURES: usize = 1;
const TARGETS: usize = 2;
const MID_TARGETS: usize = 3;
const BIG_TARGETS: usize = 4;
const UPLOADS: usize = 5;

/// How long a heap left empty is kept for what's made next
const EMPTY_KEPT: std::time::Duration = std::time::Duration::from_secs(1);

// What's small gets small heaps, as one that lasts keeps its whole heap: a
// tour of a big file left 6 MB spread over 32 MB of them. Big targets are few
// at a time, and heaps for the largest there could be stood mostly empty
static KINDS_PLACED: [Kind; 6] = [
    Kind { heap: D3D12_HEAP_TYPE_DEFAULT, flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, slab: 1 << 20, slot: 4 << 10, largest: 64 << 10 },
    Kind { heap: D3D12_HEAP_TYPE_DEFAULT, flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, slab: 1 << 20, slot: 64 << 10, largest: 1 << 20 },
    Kind { heap: D3D12_HEAP_TYPE_DEFAULT, flags: D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, slab: 2 << 20, slot: 64 << 10, largest: 1 << 20 },
    Kind { heap: D3D12_HEAP_TYPE_DEFAULT, flags: D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, slab: 8 << 20, slot: 64 << 10, largest: 4 << 20 },
    Kind { heap: D3D12_HEAP_TYPE_DEFAULT, flags: D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, slab: 8 << 20, slot: 1 << 20, largest: 32 << 20 },
    Kind { heap: D3D12_HEAP_TYPE_UPLOAD, flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, slab: 4 << 20, slot: 64 << 10, largest: 1 << 20 },
];

#[repr(C)]
struct Vtable {
    destroy: unsafe extern "system" fn(*mut Allocator, u32) -> *mut c_void,
    dispose: unsafe extern "system" fn(*mut Allocator),
    create: unsafe extern "system" fn(*mut Allocator, *mut *mut c_void, D3D12_HEAP_TYPE, *const D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, *mut *mut Alloc, *const D3D12_CLEAR_VALUE) -> *mut *mut c_void,
    alias: unsafe extern "system" fn(*mut Allocator, *mut *mut c_void, *mut c_void, u64, *const D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, *const D3D12_CLEAR_VALUE) -> *mut *mut c_void,
}

/// The GPU's lost as a buffer this big is asked for, for a test
#[cfg(test)]
pub static LOSE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[repr(C)]
struct Allocator {
    vtable: &'static Vtable,
    refs: AtomicI32,
    device: ID3D12Device,
    zeroed_only: bool,
    pools: [Arc<Mutex<Pool>>; 6],
    /// None if it couldn't be set up, and render targets get memory of
    /// their own, which starts cleared
    clears: Option<Arc<Mutex<Clears>>>,
}

/// Clears textures as they're placed, to transparent, on the queue Skia
/// draws with, ahead of anything Skia sends it that uses them: render
/// targets cleared, others copied zeros into. Depth and stencil, which
/// Skia clears before it uses, are discarded instead. Each goes in a
/// command list of its own, sent at once, as Skia gives no word of when it
/// sends its own. `SIGNALLED` of them come from a command allocator, then
/// the next from another the GPU's done with, as one never gives back the
/// memory it took for the most lists it ever held
struct Clears {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    /// Each with the fence value once the GPU's done with what it holds,
    /// the last being the one in use
    allocators: std::collections::VecDeque<(ID3D12CommandAllocator, u64)>,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    sent: u64,
    /// Where a target's view is made to clear it through, read as the
    /// clear's recorded
    views: ID3D12DescriptorHeap,
    /// Zeros to copy from, as big as the biggest texture copied into yet
    zeros: Option<(ID3D12Resource, u64)>,
    /// Zeros outgrown, let go once the GPU passes the fence value with each
    outgrown: Vec<(u64, ID3D12Resource)>,
    /// What Skia let go of before the GPU had cleared it, each with the heap
    /// it's in. Skia only waits for the work it sent itself, and heaps freed
    /// while they're written to lose the GPU
    leaving: Vec<(u64, ID3D12Resource, ID3D12Heap)>,
}

// D3D12 devices, queues and resources are free-threaded, and the rest is
// only used with `Clears` locked
unsafe impl Send for Clears {}

/// Lists sent for each word from the GPU of how far it's come
const SIGNALLED: u64 = 8;

/// Command allocators kept besides those in use
const SPARE: usize = 2;

impl Clears {
    fn new(device: &ID3D12Device, queue: &ID3D12CommandQueue) -> windows::core::Result<Self> {
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            list.Close()?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let views = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() })?;
            let allocators = std::collections::VecDeque::from([(allocator, SIGNALLED)]);
            Ok(Clears { device: device.clone(), queue: queue.clone(), allocators, list, fence, sent: 0, views, zeros: None, outgrown: Vec::new(), leaving: Vec::new() })
        }
    }

    /// `resource`, a render target or depth buffer just placed, in `state`:
    /// what clearing and discarding take, or a resolve's destination for what
    /// Skia draws antialiased into
    fn clear(&mut self, resource: &ID3D12Resource, depth: bool, state: D3D12_RESOURCE_STATES) -> windows::core::Result<()> {
        unsafe {
            self.begin(resource)?;
            let takes = if depth { D3D12_RESOURCE_STATE_DEPTH_WRITE } else { D3D12_RESOURCE_STATE_RENDER_TARGET };
            if state != takes {
                self.list.ResourceBarrier(&[transition(resource, state, takes)]);
            }
            if depth {
                self.list.DiscardResource(resource, None);
            } else {
                let view = self.views.GetCPUDescriptorHandleForHeapStart();
                self.device.CreateRenderTargetView(resource, None, view);
                self.list.ClearRenderTargetView(view, &[0.0; 4], None);
            }
            if state != takes {
                self.list.ResourceBarrier(&[transition(resource, takes, state)]);
            }
            self.send()
        }
    }

    /// `resource`, a texture just placed with one level as `desc` says, in
    /// `state`, made all zeros
    fn zero(&mut self, resource: &ID3D12Resource, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> windows::core::Result<()> {
        unsafe {
            let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            let mut total = 0u64;
            self.device.GetCopyableFootprints(desc, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total));
            if total == 0 || total == u64::MAX {
                return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG));
            }
            let done = self.fence.GetCompletedValue();
            self.outgrown.retain(|(until, _)| *until > done);
            // Copied a band of rows at a time from zeros no bigger than
            // this, rather than as many as the biggest texture takes
            let pitch = footprint.Footprint.RowPitch as u64;
            let rows = footprint.Footprint.Height.max(1);
            let band = ((ZEROS_MAX / pitch.max(1)) as u32).clamp(1, rows);
            let needed = pitch * band as u64;
            if !self.zeros.as_ref().is_some_and(|(_, size)| *size >= needed) {
                let size = needed.max(1 << 20);
                let buffer = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                let properties = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
                let mut zeros: Option<ID3D12Resource> = None;
                self.device.CreateCommittedResource(&properties, D3D12_HEAP_FLAG_NONE, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut zeros)?;
                let zeros = zeros.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_OUTOFMEMORY))?;
                // Made zeroed, but written so it's sure to be
                let mut at = std::ptr::null_mut();
                zeros.Map(0, None, Some(&mut at))?;
                std::ptr::write_bytes(at as *mut u8, 0, size as usize);
                zeros.Unmap(0, None);
                if let Some((old, _)) = self.zeros.replace((zeros, size)) {
                    self.outgrown.push((self.sent + 1, old));
                }
            }
            let Some((zeros, _)) = &self.zeros else { return Ok(()) };
            let zeros = zeros.clone();
            self.begin(resource)?;
            let moving = state != D3D12_RESOURCE_STATE_COPY_DEST;
            if moving {
                self.list.ResourceBarrier(&[transition(resource, state, D3D12_RESOURCE_STATE_COPY_DEST)]);
            }
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(resource),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let mut top = 0;
            while top < rows {
                let mut part = footprint;
                part.Footprint.Height = band.min(rows - top);
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&zeros),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: part },
                };
                self.list.CopyTextureRegion(&to, 0, top, 0, &from, None);
                top += part.Footprint.Height;
            }
            if moving {
                self.list.ResourceBarrier(&[transition(resource, D3D12_RESOURCE_STATE_COPY_DEST, state)]);
            }
            self.send()
        }
    }

    /// Starts a command list for `resource`, just placed
    unsafe fn begin(&mut self, resource: &ID3D12Resource) -> windows::core::Result<()> {
        self.tidy();
        let until = (self.sent / SIGNALLED + 1) * SIGNALLED;
        if self.allocators.back().is_none_or(|(_, held)| *held != until) {
            let done = self.fence.GetCompletedValue();
            let allocator = match self.allocators.front() {
                Some((oldest, held)) if *held <= done => {
                    oldest.Reset()?;
                    let oldest = oldest.clone();
                    self.allocators.pop_front();
                    // The rest the GPU's done with were for a burst
                    while self.allocators.len() > SPARE && self.allocators.front().is_some_and(|(_, held)| *held <= done) {
                        self.allocators.pop_front();
                    }
                    oldest
                }
                _ => self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?,
            };
            self.allocators.push_back((allocator, until));
        }
        let Some((allocator, _)) = self.allocators.back() else { return Ok(()) };
        self.list.Reset(allocator, None)?;
        self.list.ResourceBarrier(&[aliasing(resource)]);
        Ok(())
    }

    /// Keeps `resource`, cleared by the list sent `at`th, and its `heap` till
    /// the GPU's done with them, if it isn't yet
    fn leave(&mut self, at: u64, resource: ID3D12Resource, heap: ID3D12Heap) {
        if unsafe { self.fence.GetCompletedValue() } >= at {
            return;
        }
        // Not to wait for more to be cleared, which may be long
        let _ = unsafe { self.queue.Signal(&self.fence, self.sent) };
        self.leaving.push((self.sent, resource, heap));
    }

    /// Lets go of what's left that the GPU's done with
    fn tidy(&mut self) {
        if !self.leaving.is_empty() {
            let done = unsafe { self.fence.GetCompletedValue() };
            self.leaving.retain(|(until, ..)| *until > done);
        }
    }

    unsafe fn send(&mut self) -> windows::core::Result<()> {
        self.list.Close()?;
        self.queue.ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>()?)]);
        self.sent += 1;
        // Not after each, which took as long as sending it. What waits for
        // one waits for the next that is
        match self.sent % SIGNALLED {
            0 => self.queue.Signal(&self.fence, self.sent),
            _ => Ok(()),
        }
    }
}

impl Drop for Clears {
    /// Not before the GPU's done with what it sent, which nobody else
    /// waits for. One that's lost says it's done with everything
    fn drop(&mut self) {
        unsafe {
            if self.fence.GetCompletedValue() < self.sent && self.queue.Signal(&self.fence, self.sent).is_ok() {
                // Without an event it returns once it's there
                let _ = self.fence.SetEventOnCompletion(self.sent, Default::default());
            }
        }
    }
}

/// Lets go of a texture as `desc` says as Skia does of one it never drew
/// with, before the GPU got to clearing it: whether its heap was freed by
/// then, and whether it was once the GPU had
#[cfg(test)]
pub fn leave_in_test(device: &ID3D12Device, queue: &ID3D12CommandQueue, desc: &D3D12_RESOURCE_DESC) -> (bool, bool) {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    unsafe extern "system" fn freed(flag: *mut c_void) {
        (*(flag as *const AtomicBool)).store(true, SeqCst);
    }
    static FREED: AtomicBool = AtomicBool::new(false);
    unsafe {
        let stall: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        queue.Wait(&stall, 1).unwrap();
        let skias = allocator(device, queue);
        let this = &**(&skias as *const MemoryAllocator as *const *mut Allocator);
        let mut allocation = std::ptr::null_mut();
        let resource = placed(this, D3D12_HEAP_TYPE_DEFAULT, desc, D3D12_RESOURCE_STATE_RENDER_TARGET, &mut allocation, None).unwrap();
        let heap = (*allocation).pool.lock().unwrap().slabs[(*allocation).slab].as_ref().unwrap().heap.clone();
        heap.cast::<ID3DDestructionNotifier>().unwrap().RegisterDestructionCallback(Some(freed), &FREED as *const AtomicBool as *const c_void).unwrap();
        drop((heap, resource));
        unref(allocation);
        trim();
        let early = FREED.load(SeqCst);
        stall.Signal(1).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !FREED.load(SeqCst) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(1));
            trim();
        }
        (early, FREED.load(SeqCst))
    }
}

/// MB of the heap a texture as `desc` says is placed in, the only one there
#[cfg(test)]
pub fn heap_in_test(device: &ID3D12Device, queue: &ID3D12CommandQueue, desc: &D3D12_RESOURCE_DESC) -> u64 {
    unsafe {
        let skias = allocator(device, queue);
        let this = &**(&skias as *const MemoryAllocator as *const *mut Allocator);
        let mut allocation = std::ptr::null_mut();
        let resource = placed(this, D3D12_HEAP_TYPE_DEFAULT, desc, D3D12_RESOURCE_STATE_RENDER_TARGET, &mut allocation, None).unwrap();
        let size = (*allocation).pool.lock().unwrap().slabs[(*allocation).slab].as_ref().unwrap().heap.GetDesc().SizeInBytes;
        drop(resource);
        unref(allocation);
        size >> 20
    }
}

/// Clears `resource`, a render target, as many times as `bursts` says, the
/// GPU done with each burst before the next, and sends back how many command
/// allocators were in use at most, and are at the end
#[cfg(test)]
pub fn clear_in_test(device: &ID3D12Device, queue: &ID3D12CommandQueue, resource: &ID3D12Resource, bursts: &[usize]) -> (usize, usize) {
    let mut most = 0;
    let mut clears = Clears::new(device, queue).unwrap();
    for &times in bursts {
        for _ in 0..times {
            clears.clear(resource, false, D3D12_RESOURCE_STATE_RENDER_TARGET).unwrap();
            most = most.max(clears.allocators.len());
        }
        // However busy it is with what else runs
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while unsafe { clears.fence.GetCompletedValue() } < clears.sent / SIGNALLED * SIGNALLED {
            assert!(std::time::Instant::now() < until, "the GPU never came to the end of {times} clears");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    let left = clears.allocators.len();
    // It's done with those since it last signalled too, before they go
    unsafe { queue.Signal(&clears.fence, clears.sent + 1) }.unwrap();
    unsafe { clears.fence.SetEventOnCompletion(clears.sent + 1, Default::default()) }.unwrap();
    (most, left)
}

/// A barrier taking all of `resource`, borrowed, from `before` to `after`
pub(super) unsafe fn transition(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: std::mem::transmute_copy(resource),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

/// A barrier before `resource`, borrowed, is first used in memory others
/// were placed in
pub(super) unsafe fn aliasing(resource: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Aliasing: std::mem::ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                pResourceBefore: std::mem::ManuallyDrop::new(None),
                pResourceAfter: std::mem::transmute_copy(resource),
            }),
        },
    }
}

static VTABLE: Vtable = Vtable { destroy, dispose, create, alias };

/// A small texture's place in a shared heap, as Skia holds it
#[repr(C)]
struct Alloc {
    vtable: &'static AllocVtable,
    refs: AtomicI32,
    pool: Arc<Mutex<Pool>>,
    slab: usize,
    first: usize,
    count: usize,
    /// A texture cleared: which list did, itself and its heap, for `leave`
    cleared: Option<(u64, ID3D12Resource, ID3D12Heap, Arc<Mutex<Clears>>)>,
}

#[repr(C)]
struct AllocVtable {
    destroy: unsafe extern "system" fn(*mut Alloc, u32) -> *mut c_void,
    dispose: unsafe extern "system" fn(*mut Alloc),
}

static ALLOC_VTABLE: AllocVtable = AllocVtable { destroy: destroy_alloc, dispose: dispose_alloc };

struct Pool {
    kind: &'static Kind,
    /// Heaps can be made without clearing them first
    not_zeroed: bool,
    slabs: Vec<Option<Slab>>,
    /// The heap of each small image placed, by its resource's address
    images: crate::native_renderer::fast::HashMap<usize, usize>,
}

struct Slab {
    heap: ID3D12Heap,
    used: Vec<bool>,
    in_use: usize,
    /// When it was last left empty
    emptied: std::time::Instant,
    /// What's in it is being moved to others, so nothing's placed there
    leaving: bool,
}

impl Pool {
    /// `count` slots in a row, in a heap made if none has room
    fn take(&mut self, device: &ID3D12Device, count: usize) -> Option<(usize, usize, ID3D12Heap)> {
        // The fullest first, so those with little in them empty and go
        let mut order: Vec<usize> = (0..self.slabs.len()).filter(|index| self.slabs[*index].as_ref().is_some_and(|slab| !slab.leaving)).collect();
        order.sort_by_key(|index| std::cmp::Reverse(self.slabs[*index].as_ref().map_or(0, |slab| slab.in_use)));
        for index in order {
            let Some(slab) = &mut self.slabs[index] else { continue };
            let slots = slab.used.len();
            if slots - slab.in_use < count {
                continue;
            }
            let mut run = 0;
            for slot in 0..slots {
                run = if slab.used[slot] { 0 } else { run + 1 };
                if run == count {
                    let first = slot + 1 - count;
                    slab.used[first..=slot].fill(true);
                    slab.in_use += count;
                    return Some((index, first, slab.heap.clone()));
                }
            }
        }
        // Skia keeps a little to upload through for good, placed first, so its
        // first heap is only big enough for the largest there is
        let size = if self.kind.heap == D3D12_HEAP_TYPE_UPLOAD && self.slabs.iter().all(Option::is_none) { self.kind.largest } else { (count as u64 * self.kind.slot).next_multiple_of(self.kind.slab) };
        let not_zeroed = if self.not_zeroed && self.kind.heap == D3D12_HEAP_TYPE_DEFAULT { NOT_ZEROED.0 } else { 0 };
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: size,
            Properties: D3D12_HEAP_PROPERTIES { Type: self.kind.heap, ..Default::default() },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAGS(self.kind.flags.0 | not_zeroed),
        };
        let _purpose = super::gpu_census::purpose("skia shared");
        let mut heap: Option<ID3D12Heap> = None;
        unsafe { device.CreateHeap(&desc, &mut heap) }.map_err(|error| log::warn!("native renderer: GPU memory: {error}")).ok()?;
        let heap = heap?;
        let mut used = vec![false; (size / self.kind.slot) as usize];
        used[..count].fill(true);
        let slab = Slab { heap: heap.clone(), used, in_use: count, emptied: std::time::Instant::now(), leaving: false };
        let index = match self.slabs.iter().position(Option::is_none) {
            Some(index) => {
                self.slabs[index] = Some(slab);
                index
            }
            None => {
                self.slabs.push(Some(slab));
                self.slabs.len() - 1
            }
        };
        Some((index, 0, heap))
    }

    /// Gives back slots, and a heap left empty unless it's the only one
    /// with room
    fn give(&mut self, index: usize, first: usize, count: usize) {
        if self.free(index, first, count) {
            let others_have_room = self.slabs.iter().enumerate().any(|(other, slab)| other != index && slab.as_ref().is_some_and(|slab| slab.in_use < slab.used.len()));
            if others_have_room {
                self.slabs[index] = None;
            }
        }
    }

    /// Gives back slots, and whether that left their heap empty
    fn free(&mut self, index: usize, first: usize, count: usize) -> bool {
        if super::gpu_census::on() {
            PLACED.lock().unwrap().remove(&(self as *const Pool as usize, index, first));
        }
        let Some(Some(slab)) = self.slabs.get_mut(index) else {
            return false;
        };
        slab.used[first..first + count].fill(false);
        slab.in_use -= count;
        if slab.in_use == 0 {
            slab.emptied = std::time::Instant::now();
        }
        slab.in_use == 0
    }

    /// Frees the heaps left empty, or left empty for `kept`
    fn trim(&mut self, kept: std::time::Duration) {
        for slab in &mut self.slabs {
            if slab.as_ref().is_some_and(|slab| slab.in_use == 0 && slab.emptied.elapsed() >= kept) {
                *slab = None;
            }
        }
    }
}

/// Dev tools: what's placed, by pool, heap and first slot
#[allow(clippy::type_complexity)]
static PLACED: std::sync::LazyLock<Mutex<crate::native_renderer::fast::HashMap<(usize, usize, usize), (String, u64)>>> = std::sync::LazyLock::new(Default::default);

/// The pools of the allocators made, to trim
static POOLS: Mutex<Vec<std::sync::Weak<Mutex<Pool>>>> = Mutex::new(Vec::new());

/// The clears of the allocators made, to let go of what's left with them
static CLEARS: Mutex<Vec<std::sync::Weak<Mutex<Clears>>>> = Mutex::new(Vec::new());

fn tidy_clears() {
    CLEARS.lock().unwrap().retain(|clears| clears.upgrade().inspect(|clears| clears.lock().unwrap().tidy()).is_some());
}

/// Frees heaps left empty for a while
pub fn tidy() {
    tidy_clears();
    let pools: Vec<_> = POOLS.lock().unwrap().iter().filter_map(std::sync::Weak::upgrade).collect();
    for pool in pools {
        pool.lock().unwrap().trim(EMPTY_KEPT);
    }
}

/// Dev tools: MB of each kind's heaps, MB placed in them, and what takes the
/// most of that
#[cfg(test)]
pub fn holds() -> (Vec<(u64, u64)>, Vec<(String, u64, usize)>) {
    let pools: Vec<_> = POOLS.lock().unwrap().iter().filter_map(std::sync::Weak::upgrade).collect();
    let heaps = pools
        .iter()
        .map(|pool| {
            let pool = pool.lock().unwrap();
            let used: usize = pool.slabs.iter().flatten().map(|slab| slab.in_use).sum();
            let slots: usize = pool.slabs.iter().flatten().map(|slab| slab.used.len()).sum();
            ((slots as u64 * pool.kind.slot) >> 20, (used as u64 * pool.kind.slot) >> 20)
        })
        .collect();
    let mut by: crate::native_renderer::fast::HashMap<String, (u64, usize)> = crate::native_renderer::fast::HashMap::default();
    for (what, bytes) in PLACED.lock().unwrap().values() {
        let entry = by.entry(what.clone()).or_default();
        entry.0 += bytes;
        entry.1 += 1;
    }
    let mut by: Vec<_> = by.into_iter().map(|(what, (bytes, count))| (what, bytes >> 10, count)).collect();
    by.sort_by_key(|(_, bytes, _)| std::cmp::Reverse(*bytes));
    by.truncate(10);
    (heaps, by)
}

/// Dev tools: KB of heaps small images are placed in, and KB of images there
#[cfg(test)]
pub fn small_images() -> (usize, usize) {
    let pools: Vec<_> = POOLS.lock().unwrap().iter().filter_map(std::sync::Weak::upgrade).collect();
    let slabs = |pool: &Arc<Mutex<Pool>>| {
        let pool = pool.lock().unwrap();
        let small = std::ptr::eq(pool.kind, &SMALL_IMAGES);
        pool.slabs.iter().flatten().filter(|_| small).fold((0, 0), |(all, used), slab| (all + slab.used.len(), used + slab.in_use))
    };
    let (all, used) = pools.iter().map(slabs).fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
    (all * SMALL_IMAGES.slot as usize >> 10, used * SMALL_IMAGES.slot as usize >> 10)
}

/// Dev tools: MB of heaps Skia uploads through
#[cfg(test)]
pub fn uploads() -> u64 {
    let pools: Vec<_> = POOLS.lock().unwrap().iter().filter_map(std::sync::Weak::upgrade).collect();
    let bytes = pools.iter().map(|pool| {
        let pool = pool.lock().unwrap();
        let slots: usize = pool.slabs.iter().flatten().map(|slab| slab.used.len()).sum();
        if pool.kind.heap == D3D12_HEAP_TYPE_UPLOAD { slots as u64 * pool.kind.slot } else { 0 }
    });
    bytes.sum::<u64>() >> 20
}

/// Frees heaps nothing is placed in, kept meanwhile for what's made next
pub fn trim() {
    tidy_clears();
    let mut pools = POOLS.lock().unwrap();
    pools.retain(|pool| pool.strong_count() > 0);
    let mut kept = Vec::new();
    for pool in pools.iter().filter_map(std::sync::Weak::upgrade) {
        let mut pool = pool.lock().unwrap();
        pool.trim(std::time::Duration::ZERO);
        // Dev tools: each kind's heaps, and how full each is
        let full: Vec<String> = pool.slabs.iter().flatten().map(|slab| format!("{}/{}", slab.in_use, slab.used.len())).collect();
        if !full.is_empty() {
            kept.push(format!("{}MB slabs {full:?}", pool.kind.slab >> 20));
        }
    }
    if !super::gpu_census::on() {
        return;
    }
    let mut by: crate::native_renderer::fast::HashMap<String, (u64, usize)> = crate::native_renderer::fast::HashMap::default();
    for (what, bytes) in PLACED.lock().unwrap().values() {
        let entry = by.entry(what.clone()).or_default();
        entry.0 += bytes;
        entry.1 += 1;
    }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|(_, (bytes, _))| std::cmp::Reverse(*bytes));
    let top: Vec<String> = by.iter().take(12).map(|(what, (bytes, count))| format!("{what} {}KB x{count}", bytes >> 10)).collect();
    super::render::trace(|| format!("skia heaps: {} placed: {top:?}", kept.join(", ")));
}

static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MAKING_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Dev tools: resources made so far, and the ms that took
pub fn made() -> (u64, f64) {
    use std::sync::atomic::Ordering::Relaxed;
    (MADE.load(Relaxed), MAKING_NS.load(Relaxed) as f64 / 1e6)
}

/// Older Windows can't skip clearing
fn zeroed_only(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
    unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS7, &mut options as *mut _ as *mut c_void, std::mem::size_of_val(&options) as u32) }.is_err()
}

/// Up to 128 pixels square with their mipmaps, of which a page shows
/// hundreds
static SMALL_IMAGES: Kind = Kind { heap: D3D12_HEAP_TYPE_DEFAULT, flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, slab: 1 << 20, slot: 4 << 10, largest: 96 << 10 };

/// Shared heaps for small images with their mipmaps, copied to the GPU in
/// `uploads.rs`, which would take at least 64 KiB each. Nothing's cleared,
/// as every pixel is copied over
pub struct SmallImages {
    device: ID3D12Device,
    pool: Arc<Mutex<Pool>>,
}

/// Slots given back once the resource placed in them is gone
struct Slots {
    pool: Arc<Mutex<Pool>>,
    slab: usize,
    first: usize,
    count: usize,
    /// The resource's address
    at: usize,
}

impl SmallImages {
    /// Those of `device`, the same heaps for all that make them there
    pub fn new(device: &ID3D12Device) -> Self {
        static SHARED: Mutex<Vec<(usize, std::sync::Weak<Mutex<Pool>>)>> = Mutex::new(Vec::new());
        let mut shared = SHARED.lock().unwrap();
        shared.retain(|(_, pool)| pool.strong_count() > 0);
        if let Some(pool) = shared.iter().filter(|(of, _)| *of == device.as_raw() as usize).find_map(|(_, pool)| pool.upgrade()) {
            return Self { device: device.clone(), pool };
        }
        let pool = Arc::new(Mutex::new(Pool { kind: &SMALL_IMAGES, not_zeroed: !zeroed_only(device), slabs: Vec::new(), images: Default::default() }));
        POOLS.lock().unwrap().push(Arc::downgrade(&pool));
        shared.push((device.as_raw() as usize, Arc::downgrade(&pool)));
        Self { device: device.clone(), pool }
    }

    /// A texture as `desc` says, if it's small enough, in the common state.
    /// Its place is given back once nothing holds it: Vello and Skia each
    /// hold it till the GPU's done with it, and neither knows of the other
    pub fn place(&self, desc: &D3D12_RESOURCE_DESC) -> Option<ID3D12Resource> {
        if small_tiles(desc) > 16 {
            return None;
        }
        let desc = D3D12_RESOURCE_DESC { Alignment: SMALL_IMAGES.slot, ..*desc };
        let info = unsafe { self.device.GetResourceAllocationInfo(0, &[desc]) };
        if info.Alignment != SMALL_IMAGES.slot || info.SizeInBytes > SMALL_IMAGES.largest || info.SizeInBytes == 0 {
            return None;
        }
        let count = info.SizeInBytes.div_ceil(SMALL_IMAGES.slot) as usize;
        let (slab, first, heap) = self.pool.lock().unwrap().take(&self.device, count)?;
        let mut resource: Option<ID3D12Resource> = None;
        let made = unsafe { self.device.CreatePlacedResource(&heap, first as u64 * SMALL_IMAGES.slot, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource) };
        let at = resource.as_ref().map_or(0, |resource| resource.as_raw() as usize);
        if at != 0 {
            self.pool.lock().unwrap().images.insert(at, slab);
        }
        let slots = Box::into_raw(Box::new(Slots { pool: self.pool.clone(), slab, first, count, at }));
        let told = made.and_then(|_| resource.as_ref().ok_or_else(windows::core::Error::empty)?.cast::<ID3DDestructionNotifier>()).and_then(|notifier| unsafe { notifier.RegisterDestructionCallback(Some(gone), slots.cast()) });
        if let Err(error) = told {
            log::warn!("native renderer: GPU memory: {error}");
            drop(resource);
            unsafe { gone(slots.cast()) };
            return None;
        }
        resource
    }

    /// How many heaps there are, and how many slots of them are in use
    pub fn held(&self) -> (usize, usize) {
        let pool = self.pool.lock().unwrap();
        pool.slabs.iter().flatten().fold((0, 0), |(heaps, used), slab| (heaps + 1, used + slab.in_use))
    }

    /// Has nothing more placed in the emptiest heaps, where a quarter of all
    /// there are would do without, and returns the images in them, by their
    /// resources' addresses, to be moved to others. A heap's only freed once
    /// all in it is gone, so as those of thousands of images are let go of
    /// here and there, a few left in each held nearly all of them
    pub fn gather(&self) -> crate::native_renderer::fast::HashSet<usize> {
        let mut pool = self.pool.lock().unwrap();
        pool.slabs.iter_mut().flatten().for_each(|slab| slab.leaving = false);
        let (heaps, used) = pool.slabs.iter().flatten().fold((0, 0), |(heaps, used), slab| (heaps + 1, used + slab.in_use));
        let slots = SMALL_IMAGES.slab as usize / SMALL_SLOT;
        if heaps - used.div_ceil(slots).min(heaps) < GATHER_FROM.max(heaps / 4) {
            return Default::default();
        }
        pool.slabs.iter_mut().flatten().for_each(|slab| slab.leaving = slab.in_use <= slab.used.len() * 3 / 4);
        pool.images.iter().filter(|(_, slab)| pool.slabs[**slab].as_ref().is_some_and(|slab| slab.leaving)).map(|(at, _)| *at).collect()
    }
}

/// Bytes of each slot `SmallImages::held` counts
pub const SMALL_SLOT: usize = SMALL_IMAGES.slot as usize;

/// Fewest heaps, 1 MiB each, `SmallImages::gather` empties
const GATHER_FROM: usize = 8;

/// Called as the resource placed in `slots` goes. A heap left empty is freed
/// by `tidy`, as the resource isn't done with it yet
unsafe extern "system" fn gone(slots: *mut c_void) {
    let slots = Box::from_raw(slots.cast::<Slots>());
    let mut pool = slots.pool.lock().unwrap();
    pool.images.remove(&slots.at);
    pool.free(slots.slab, slots.first, slots.count);
}

/// An allocator for a Skia context on `device` drawing with `queue`
pub fn allocator(device: &ID3D12Device, queue: &ID3D12CommandQueue) -> MemoryAllocator {
    let zeroed_only = zeroed_only(device);
    let pools: [Arc<Mutex<Pool>>; 6] = std::array::from_fn(|kind| Arc::new(Mutex::new(Pool { kind: &KINDS_PLACED[kind], not_zeroed: !zeroed_only, slabs: Vec::new(), images: Default::default() })));
    POOLS.lock().unwrap().extend(pools.iter().map(Arc::downgrade));
    let clears = Clears::new(device, queue).map_err(|error| log::warn!("native renderer: clears: {error}")).ok().map(|clears| Arc::new(Mutex::new(clears)));
    CLEARS.lock().unwrap().extend(clears.iter().map(Arc::downgrade));
    let allocator = Box::into_raw(Box::new(Allocator { vtable: &VTABLE, refs: AtomicI32::new(1), device: device.clone(), zeroed_only, pools, clears }));
    // A handle is a pointer to the object, which it now owns
    unsafe { std::mem::transmute::<*mut Allocator, MemoryAllocator>(allocator) }
}

unsafe extern "system" fn destroy(this: *mut Allocator, flags: u32) -> *mut c_void {
    if flags & 1 != 0 {
        drop(Box::from_raw(this));
    } else {
        std::ptr::drop_in_place(this);
    }
    this as *mut c_void
}

unsafe extern "system" fn dispose(this: *mut Allocator) {
    drop(Box::from_raw(this));
}

unsafe extern "system" fn destroy_alloc(this: *mut Alloc, flags: u32) -> *mut c_void {
    release_slots(&mut *this);
    if flags & 1 != 0 {
        drop(Box::from_raw(this));
    } else {
        std::ptr::drop_in_place(this);
    }
    this as *mut c_void
}

unsafe extern "system" fn dispose_alloc(this: *mut Alloc) {
    release_slots(&mut *this);
    drop(Box::from_raw(this));
}

fn release_slots(alloc: &mut Alloc) {
    // What's placed there next is cleared after it, on the same queue
    if let Some((at, resource, heap, clears)) = alloc.cleared.take() {
        clears.lock().unwrap().leave(at, resource, heap);
    }
    alloc.pool.lock().unwrap().give(alloc.slab, alloc.first, alloc.count);
}

/// `createResource`: up to 1 MiB, in a shared heap, anything else a
/// committed resource, its own memory. Skia gets no allocation object back
/// for those, as for a texture it wraps
unsafe extern "system" fn create(
    this: *mut Allocator,
    out: *mut *mut c_void,
    heap: D3D12_HEAP_TYPE,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    allocation: *mut *mut Alloc,
    clear: *const D3D12_CLEAR_VALUE,
) -> *mut *mut c_void {
    *out = std::ptr::null_mut();
    let this = &*this;
    let started = std::time::Instant::now();
    let _made = Made(started);
    let clear = (!clear.is_null()).then_some(clear);
    let upload = heap == D3D12_HEAP_TYPE_UPLOAD && (*desc).Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
    #[cfg(test)]
    if upload && LOSE.compare_exchange((*desc).Width, 0, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst).is_ok() {
        this.device.cast::<windows::Win32::Graphics::Direct3D12::ID3D12Device5>().unwrap().RemoveDevice();
    }
    if let Some(resource) = placed(this, heap, &*desc, state, allocation, clear) {
        *out = resource.into_raw();
        tally(heap, &*desc, true, started);
        return out;
    }
    // Only made by Skia making mipmaps on the GPU, which it mustn't be
    // asked to (see `draw::sampled`)
    if (*desc).Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 != 0 {
        super::render::trace(|| "Skia made mipmaps on the GPU".to_string());
    }
    let _tally = Tally(heap, *desc, started);
    let properties = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
    // Made zeroed, see the top
    let mut resource: Option<ID3D12Resource> = None;
    match this.device.CreateCommittedResource(&properties, D3D12_HEAP_FLAG_NONE, desc, state, clear, &mut resource) {
        Ok(()) => {
            if let Some(resource) = resource {
                let _ = resource.SetName(windows::core::w!("Ligma committed"));
                *out = resource.into_raw();
            }
        }
        Err(error) => {
            log::warn!("native renderer: GPU memory: {error}");
            if let Some(spare) = upload.then(|| super::spares::buffer(&this.device, (*desc).Width)).flatten() {
                *out = spare.into_raw();
            }
        }
    }
    out
}

struct Made(std::time::Instant);

impl Drop for Made {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        MADE.fetch_add(1, Relaxed);
        MAKING_NS.fetch_add(self.0.elapsed().as_nanos() as u64, Relaxed);
    }
}

/// Dev tools: resources made while tracing, by kind, with their count and
/// the ns they took
static KINDS: std::sync::Mutex<Option<crate::native_renderer::fast::HashMap<String, (u64, u64)>>> = std::sync::Mutex::new(None);

struct Tally(D3D12_HEAP_TYPE, D3D12_RESOURCE_DESC, std::time::Instant);

impl Drop for Tally {
    fn drop(&mut self) {
        tally(self.0, &self.1, false, self.2);
    }
}

fn tally(heap: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, placed: bool, started: std::time::Instant) {
    if !super::render::tracing() {
        return;
    }
    let kind = if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        format!("buffer heap={} {}KB", heap.0, desc.Width >> 10)
    } else {
        format!("texture {}x{} format={} flags={} samples={} placed={placed}", desc.Width, desc.Height, desc.Format.0, desc.Flags.0, desc.SampleDesc.Count)
    };
    let ns = started.elapsed().as_nanos() as u64;
    let mut kinds = KINDS.lock().unwrap();
    let entry = kinds.get_or_insert_with(Default::default).entry(kind).or_default();
    entry.0 += 1;
    entry.1 += ns;
}

/// Dev tools: the kinds of resource made since last asked, most time first
pub fn take_kinds() -> String {
    let Some(kinds) = KINDS.lock().unwrap().take() else {
        return String::new();
    };
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
    kinds.iter().map(|(kind, (count, ns))| format!("{count}x {kind} {:.1}ms", *ns as f64 / 1e6)).collect::<Vec<_>>().join("; ")
}

/// The resource placed in a shared heap of its kind, if it's one placed
unsafe fn placed(
    this: &Allocator,
    heap: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    allocation: *mut *mut Alloc,
    clear: Option<*const D3D12_CLEAR_VALUE>,
) -> Option<ID3D12Resource> {
    // Mipmapped images have memory of their own
    if allocation.is_null() || desc.SampleDesc.Count > 1 || desc.MipLevels > 1 {
        return None;
    }
    let targets = desc.Flags.0 & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0 | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0) != 0;
    let mut desc = *desc;
    // Textures placed are cleared, which takes `clears`
    let texture = heap == D3D12_HEAP_TYPE_DEFAULT && desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    if texture && this.clears.is_none() {
        return None;
    }
    let kind = if heap == D3D12_HEAP_TYPE_UPLOAD && desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        UPLOADS
    } else if heap != D3D12_HEAP_TYPE_DEFAULT || desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        return None;
    } else if targets {
        let size = this.device.GetResourceAllocationInfo(0, &[desc]).SizeInBytes;
        if size > KINDS_PLACED[MID_TARGETS].largest {
            BIG_TARGETS
        } else if size > KINDS_PLACED[TARGETS].largest {
            MID_TARGETS
        } else {
            TARGETS
        }
    } else {
        // Placed at 4 KiB if it's small enough to be, which takes it being
        // 64 KiB at most, so only those that could be are asked about
        let mut small = desc;
        small.Alignment = KINDS_PLACED[TINY_TEXTURES].slot;
        let could = small_tiles(&desc) <= 16;
        let info = if could { this.device.GetResourceAllocationInfo(0, &[small]) } else { Default::default() };
        if could && info.Alignment == small.Alignment && info.SizeInBytes <= KINDS_PLACED[TINY_TEXTURES].largest {
            desc = small;
            TINY_TEXTURES
        } else {
            TEXTURES
        }
    };
    let pool = &this.pools[kind];
    let slot = KINDS_PLACED[kind].slot;
    let info = this.device.GetResourceAllocationInfo(0, &[desc]);
    if info.Alignment > slot || info.SizeInBytes > KINDS_PLACED[kind].largest || info.SizeInBytes == 0 {
        return None;
    }
    let count = info.SizeInBytes.div_ceil(slot) as usize;
    let (slab, first, heap) = pool.lock().unwrap().take(&this.device, count)?;
    // Dev tools: what each slot's taken for
    if super::gpu_census::on() {
        let what = format!("{} {}x{}{}", super::gpu_census::current(), desc.Width, desc.Height, if targets { " target" } else { "" });
        let at = &*pool.lock().unwrap() as *const Pool as usize;
        PLACED.lock().unwrap().insert((at, slab, first), (what, count as u64 * slot));
    }
    let mut resource: Option<ID3D12Resource> = None;
    if let Err(error) = this.device.CreatePlacedResource(&heap, first as u64 * slot, &desc, state, clear, &mut resource) {
        log::warn!("native renderer: GPU memory: {error}");
        pool.lock().unwrap().give(slab, first, count);
        return None;
    }
    let Some(resource) = resource else {
        pool.lock().unwrap().give(slab, first, count);
        return None;
    };
    let mut cleared = None;
    if let (true, Some(clears)) = (texture, &this.clears) {
        let depth = desc.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0 != 0;
        let mut locked = clears.lock().unwrap();
        let sent = if targets { locked.clear(&resource, depth, state) } else { locked.zero(&resource, &desc, state) };
        if let Err(error) = sent {
            drop(locked);
            log::warn!("native renderer: clear: {error}");
            drop(resource);
            pool.lock().unwrap().give(slab, first, count);
            return None;
        }
        cleared = Some((locked.sent, resource.clone(), heap, clears.clone()));
    }
    if super::gpu_census::on() {
        let _ = resource.SetName(windows::core::w!("Ligma placed"));
    }
    // Skia hands over an empty holder
    let old = *allocation;
    if !old.is_null() {
        unref(old);
    }
    *allocation = Box::into_raw(Box::new(Alloc { vtable: &ALLOC_VTABLE, refs: AtomicI32::new(1), pool: pool.clone(), slab, first, count, cleared }));
    Some(resource)
}

/// The 4 KiB tiles the top level of texture `desc` takes, which can be 16
/// at most for it to be placed at 4 KiB. Formats not known count as 16
/// bytes a pixel, which is never fewer tiles than they take
fn small_tiles(desc: &D3D12_RESOURCE_DESC) -> u64 {
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8_UNORM};
    // A tile's width and height in pixels, by bytes a pixel
    let (width, height) = match desc.Format {
        DXGI_FORMAT_A8_UNORM | DXGI_FORMAT_R8_UNORM => (64, 64),
        DXGI_FORMAT_R8G8_UNORM => (64, 32),
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM => (32, 32),
        DXGI_FORMAT_R16G16B16A16_FLOAT => (32, 16),
        _ => (16, 16),
    };
    desc.Width.div_ceil(width) * (desc.Height as u64).div_ceil(height)
}

/// SkRefCnt's `unref`
unsafe fn unref(alloc: *mut Alloc) {
    if (*alloc).refs.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) == 1 {
        ((*alloc).vtable.dispose)(alloc);
    }
}

/// `createAliasingResource`, which Skia never calls
unsafe extern "system" fn alias(
    _this: *mut Allocator,
    out: *mut *mut c_void,
    _allocation: *mut c_void,
    _offset: u64,
    _desc: *const D3D12_RESOURCE_DESC,
    _state: D3D12_RESOURCE_STATES,
    _clear: *const D3D12_CLEAR_VALUE,
) -> *mut *mut c_void {
    *out = std::ptr::null_mut();
    out
}
