//! What Skia draws with on a GPU that's removed or reset while it draws. It
//! uses the command lists, fences and descriptor heaps it makes without asking
//! whether they were made, and crashes where they weren't, which is each time
//! once the GPU's gone. So there's one of each from before Skia starts, which
//! it gets then. Nothing it draws is by then

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::{Interface, IUnknown, GUID, HRESULT};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D12::*;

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

struct Spares {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    heaps: Vec<(D3D12_DESCRIPTOR_HEAP_DESC, ID3D12DescriptorHeap)>,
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
        Ok(Spares { allocator, list, fence, heaps: heaps.into_iter().collect::<windows::core::Result<_>>()? })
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
