//! What Skia draws with on a GPU that's removed or reset while it draws. It
//! uses the command lists, fences and descriptor heaps it makes without asking
//! whether they were made, and crashes where they weren't, which is each time
//! once the GPU's gone. So there's one of each from before Skia starts, which
//! it gets then. Nor can what it writes to be mapped by then, which it doesn't
//! ask of where it writes shaders' constants, so it gets other memory to write
//! to. Nothing it draws is by then

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::{Interface, IUnknown, GUID, HRESULT};
use windows::Win32::Foundation::{E_FAIL, S_OK};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// The heaps Skia makes: what it draws with in the first two, of up to 2048,
/// and what it has made views of in the others, each twice as big as the one
/// before. None is of more than these, and wgpu, which asks whether its were
/// made, has ones of a million
const HEAPS: [(D3D12_DESCRIPTOR_HEAP_TYPE, D3D12_DESCRIPTOR_HEAP_FLAGS, u32); 6] = [
    (D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, 2048),
    (D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, 2048),
    (D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_FLAG_NONE, 4096),
    (D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, D3D12_DESCRIPTOR_HEAP_FLAG_NONE, 2048),
    (D3D12_DESCRIPTOR_HEAP_TYPE_RTV, D3D12_DESCRIPTOR_HEAP_FLAG_NONE, 4096),
    (D3D12_DESCRIPTOR_HEAP_TYPE_DSV, D3D12_DESCRIPTOR_HEAP_FLAG_NONE, 4096),
];

/// Bytes of the spare buffer, few as it's never written to itself, and as no
/// other's of, for what D3D12's checks say of it to be told apart
pub const BUFFER: u64 = 1012;

struct Spares {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    heaps: Vec<(D3D12_DESCRIPTOR_HEAP_DESC, ID3D12DescriptorHeap)>,
    buffer: ID3D12Resource,
    /// The most it was given for
    asked: Cell<u64>,
    /// What's written to in place of buffers. Kept, as Skia keeps on
    /// writing to where it began to
    written: RefCell<Vec<Box<[u8]>>>,
    /// What's written to elsewhere but the spare, by its address, once for each
    /// time it was to be mapped, as D3D12 never mapped it
    unmapped: RefCell<Vec<*mut c_void>>,
}

thread_local! {
    /// The thread's, while it keeps any
    static SPARES: RefCell<Option<Spares>> = const { RefCell::new(None) };
}

/// Has the thread keep spares till it's dropped there, once all that's drawn
/// with is, as a GPU that's removed is there till all have let go of it
pub struct Kept(std::marker::PhantomData<*const ()>);

pub fn keep(device: &ID3D12Device) -> Result<Kept, String> {
    let made = || -> windows::core::Result<Spares> { unsafe {
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
        let list = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
        let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        let heaps = HEAPS.map(|(kind, flags, most)| {
            let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: most, Flags: flags, NodeMask: 0 };
            device.CreateDescriptorHeap(&desc).map(|heap| (desc, heap))
        });
        let upload = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: BUFFER,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        device.CreateCommittedResource(&upload, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut buffer)?;
        let buffer = buffer.ok_or(E_FAIL)?;
        let _ = buffer.SetName(windows::core::w!("Ligma spare buffer"));
        MAPPED_BY.get_or_init(|| {
            let table = buffer.vtable();
            let replace = |slot: *const c_void, with| super::shader_cache::replace(slot as *mut *const c_void, with);
            let unmap = replace(std::ptr::addr_of!(table.Unmap).cast(), unmap as *const c_void)?;
            let map = replace(std::ptr::addr_of!(table.Map).cast(), map as *const c_void)?;
            Some((std::mem::transmute::<*const c_void, Map>(map), std::mem::transmute::<*const c_void, Unmap>(unmap)))
        });
        Ok(Spares { allocator, list, fence, buffer, asked: Cell::new(0), written: Default::default(), unmapped: Default::default(), heaps: heaps.into_iter().collect::<windows::core::Result<_>>()? })
    } };
    let spares = made().map_err(|error| format!("spares: {error}"))?;
    SPARES.set(Some(spares));
    Ok(Kept(std::marker::PhantomData))
}

impl Drop for Kept {
    fn drop(&mut self) {
        drop(SPARES.take());
    }
}

/// A buffer in place of one of `size` that couldn't be made as the GPU's gone
pub fn buffer(device: &ID3D12Device, size: u64) -> Option<ID3D12Resource> {
    unsafe { device.GetDeviceRemovedReason() }.err()?;
    SPARES.with_borrow(|spares| {
        let spares = spares.as_ref()?;
        spares.asked.set(spares.asked.get().max(size));
        Some(spares.buffer.clone())
    })
}

/// Whether it's the thread's spare buffer. D3D12's never asked to map that, as
/// it may still do so just as the GPU goes, and then what's written goes past
/// its end
fn is_spare(resource: *mut c_void) -> bool {
    SPARES.try_with(|spares| spares.borrow().as_ref().is_some_and(|spares| spares.buffer.as_raw() == resource)).unwrap_or(false)
}

/// The thread's spare buffer, while the GPU's still there too
#[cfg(test)]
pub fn spare() -> Option<ID3D12Resource> {
    SPARES.with_borrow(|spares| Some(spares.as_ref()?.buffer.clone()))
}

/// Whether `at` is where the thread last wrote in place of a buffer
#[cfg(test)]
pub fn is_elsewhere(at: *const c_void) -> bool {
    SPARES.with_borrow(|spares| spares.as_ref().is_some_and(|spares| spares.written.borrow().last().is_some_and(|last| last.as_ptr().cast() == at)))
}

type Map = unsafe extern "system" fn(*mut c_void, u32, *const D3D12_RANGE, *mut *mut c_void) -> HRESULT;
type Unmap = unsafe extern "system" fn(*mut c_void, u32, *const D3D12_RANGE);

/// Of all resources
static MAPPED_BY: OnceLock<Option<(Map, Unmap)>> = OnceLock::new();

unsafe extern "system" fn map(this: *mut c_void, part: u32, range: *const D3D12_RANGE, out: *mut *mut c_void) -> HRESULT {
    let Some((real, _)) = MAPPED_BY.wait() else { return E_FAIL };
    let spare = is_spare(this);
    let result = if spare { S_OK } else { real(this, part, range, out) };
    if out.is_null() || !spare && result.is_ok() {
        return result;
    }
    let written = || {
        let resource = ID3D12Resource::from_raw_borrowed(&this)?;
        let desc = resource.GetDesc();
        if !spare {
            let (mut device, mut heap) = (None::<ID3D12Device>, D3D12_HEAP_PROPERTIES::default());
            resource.GetDevice(&mut device).ok()?;
            device?.GetDeviceRemovedReason().err()?;
            resource.GetHeapProperties(Some(&mut heap), None).ok()?;
            if heap.Type != D3D12_HEAP_TYPE_UPLOAD || desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER {
                return None;
            }
        }
        SPARES.try_with(|spares| {
            let spares = spares.borrow();
            let spares = spares.as_ref()?;
            let size = desc.Width.max(spares.asked.get()) as usize;
            let mut written = spares.written.borrow_mut();
            if written.last().is_none_or(|last| last.len() < size) {
                written.push(vec![0; size].into_boxed_slice());
            }
            if !spare {
                spares.unmapped.borrow_mut().push(this);
            }
            written.last_mut().map(|last| last.as_mut_ptr())
        }).ok()?
    };
    let Some(at) = written() else { return if spare { E_FAIL } else { result } };
    *out = at.cast();
    S_OK
}

unsafe extern "system" fn unmap(this: *mut c_void, part: u32, range: *const D3D12_RANGE) {
    if is_spare(this) {
        return;
    }
    let elsewhere = SPARES.try_with(|spares| {
        let spares = spares.borrow();
        let mut unmapped = spares.as_ref()?.unmapped.borrow_mut();
        let at = unmapped.iter().position(|&resource| resource == this)?;
        Some(unmapped.swap_remove(at))
    });
    if elsewhere.ok().flatten().is_some() {
        return;
    }
    if let Some((_, real)) = MAPPED_BY.wait() {
        real(this, part, range);
    }
}

type Allocator = unsafe extern "system" fn(*mut c_void, D3D12_COMMAND_LIST_TYPE, *const GUID, *mut *mut c_void) -> HRESULT;
type List = unsafe extern "system" fn(*mut c_void, u32, D3D12_COMMAND_LIST_TYPE, *mut c_void, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type Fence = unsafe extern "system" fn(*mut c_void, u64, D3D12_FENCE_FLAGS, *const GUID, *mut *mut c_void) -> HRESULT;
type Heap = unsafe extern "system" fn(*mut c_void, *const D3D12_DESCRIPTOR_HEAP_DESC, *const GUID, *mut *mut c_void) -> HRESULT;

static MADE_BY: OnceLock<Option<(Allocator, List, Fence, Heap)>> = OnceLock::new();

/// Puts what's here in the table of functions all devices have, once
pub fn install(device: &ID3D12Device) {
    MADE_BY.get_or_init(|| unsafe {
        let table = device.vtable();
        let replace = |slot: *const c_void, with| super::shader_cache::replace(slot as *mut *const c_void, with);
        let allocator = replace(std::ptr::addr_of!(table.CreateCommandAllocator).cast(), allocator as *const c_void)?;
        let list = replace(std::ptr::addr_of!(table.CreateCommandList).cast(), list as *const c_void)?;
        let fence = replace(std::ptr::addr_of!(table.CreateFence).cast(), fence as *const c_void)?;
        let heap = replace(std::ptr::addr_of!(table.CreateDescriptorHeap).cast(), heap as *const c_void)?;
        Some((
            std::mem::transmute::<*const c_void, Allocator>(allocator),
            std::mem::transmute::<*const c_void, List>(list),
            std::mem::transmute::<*const c_void, Fence>(fence),
            std::mem::transmute::<*const c_void, Heap>(heap),
        ))
    });
}

/// `result`, or where nothing was made as the GPU's gone, the spare `find`
/// finds
unsafe fn or_spare(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void, result: HRESULT, find: impl Fn(&Spares) -> Option<IUnknown>) -> HRESULT {
    if result.is_ok() || out.is_null() || !ID3D12Device::from_raw_borrowed(&this).is_some_and(|device| device.GetDeviceRemovedReason().is_err()) {
        return result;
    }
    // Also asked as the thread ends, when there are none anymore
    let spare = SPARES.try_with(|spares| spares.borrow().as_ref().and_then(&find));
    spare.ok().flatten().map_or(result, |spare| spare.query(iid, out))
}

unsafe extern "system" fn allocator(this: *mut c_void, kind: D3D12_COMMAND_LIST_TYPE, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let Some((real, ..)) = MADE_BY.wait() else { return E_FAIL };
    or_spare(this, iid, out, real(this, kind, iid, out), |spares| (kind == D3D12_COMMAND_LIST_TYPE_DIRECT).then(|| spares.allocator.cast().ok()).flatten())
}

unsafe extern "system" fn list(this: *mut c_void, node: u32, kind: D3D12_COMMAND_LIST_TYPE, with: *mut c_void, pipeline: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let Some((_, real, ..)) = MADE_BY.wait() else { return E_FAIL };
    or_spare(this, iid, out, real(this, node, kind, with, pipeline, iid, out), |spares| (kind == D3D12_COMMAND_LIST_TYPE_DIRECT).then(|| spares.list.cast().ok()).flatten())
}

unsafe extern "system" fn fence(this: *mut c_void, first: u64, flags: D3D12_FENCE_FLAGS, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let Some((_, _, real, _)) = MADE_BY.wait() else { return E_FAIL };
    or_spare(this, iid, out, real(this, first, flags, iid, out), |spares| spares.fence.cast().ok())
}

unsafe extern "system" fn heap(this: *mut c_void, desc: *const D3D12_DESCRIPTOR_HEAP_DESC, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let Some((.., real)) = MADE_BY.wait() else { return E_FAIL };
    or_spare(this, iid, out, real(this, desc, iid, out), |spares| {
        let asked = desc.as_ref()?;
        let (_, spare) = spares.heaps.iter().find(|(spare, _)| (spare.Type, spare.Flags) == (asked.Type, asked.Flags) && spare.NumDescriptors >= asked.NumDescriptors)?;
        spare.cast().ok()
    })
}
