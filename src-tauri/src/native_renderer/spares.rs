//! What Skia draws with on a GPU that's removed or reset while it draws. It
//! uses the command lists and descriptor heaps it makes each time it sends
//! work off without asking whether they were made, and crashes where they
//! weren't, which is each time once the GPU's gone. So the first of each it
//! makes there's another of, which it gets then. Nothing it draws is by then

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::{Interface, IUnknown, GUID, HRESULT};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D12::*;

/// Descriptors in the biggest heap there's another of. Skia's are of 2048 at
/// most, and wgpu, which asks whether its were made, has ones of a million
const DESCRIPTORS: u32 = 4096;

#[derive(Default)]
struct Spares {
    allocator: Option<ID3D12CommandAllocator>,
    list: Option<IUnknown>,
    heaps: Vec<(D3D12_DESCRIPTOR_HEAP_DESC, IUnknown)>,
}

thread_local! {
    /// Those of what a thread made, while it keeps any
    static SPARES: RefCell<Option<Spares>> = const { RefCell::new(None) };
}

/// Has the thread keep spares till it's dropped there, once all that's drawn
/// with is, as a GPU that's removed is there till all have let go of it
pub struct Kept(std::marker::PhantomData<*const ()>);

pub fn keep() -> Kept {
    SPARES.set(Some(Spares::default()));
    Kept(std::marker::PhantomData)
}

impl Drop for Kept {
    fn drop(&mut self) {
        drop(SPARES.take());
    }
}

type Allocator = unsafe extern "system" fn(*mut c_void, D3D12_COMMAND_LIST_TYPE, *const GUID, *mut *mut c_void) -> HRESULT;
type List = unsafe extern "system" fn(*mut c_void, u32, D3D12_COMMAND_LIST_TYPE, *mut c_void, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type Heap = unsafe extern "system" fn(*mut c_void, *const D3D12_DESCRIPTOR_HEAP_DESC, *const GUID, *mut *mut c_void) -> HRESULT;

static MADE_BY: OnceLock<Option<(Allocator, List, Heap)>> = OnceLock::new();

/// Puts what's here in the table of functions all devices have, once
pub fn install(device: &ID3D12Device) {
    MADE_BY.get_or_init(|| unsafe {
        let table = device.vtable();
        let replace = |slot: *const c_void, with| super::shader_cache::replace(slot as *mut *const c_void, with);
        let allocator = replace(std::ptr::addr_of!(table.CreateCommandAllocator).cast(), allocator as *const c_void)?;
        let list = replace(std::ptr::addr_of!(table.CreateCommandList).cast(), list as *const c_void)?;
        let heap = replace(std::ptr::addr_of!(table.CreateDescriptorHeap).cast(), heap as *const c_void)?;
        Some((std::mem::transmute::<*const c_void, Allocator>(allocator), std::mem::transmute::<*const c_void, List>(list), std::mem::transmute::<*const c_void, Heap>(heap)))
    });
}

/// What `make` makes, or where the GPU's gone the spare `find` finds. Where
/// it was made and there's none like it yet, `more` makes one
unsafe fn made(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void, make: impl Fn(*mut *mut c_void) -> HRESULT, find: impl Fn(&Spares) -> Option<IUnknown>, more: impl FnOnce(&mut Spares)) -> HRESULT {
    let result = make(out);
    // Also asked as the thread ends, when there are none anymore
    let spared = SPARES.try_with(|spares| {
        let mut spares = spares.borrow_mut();
        let Some(spares) = spares.as_mut().filter(|_| !out.is_null()) else { return result };
        match find(spares) {
            None if result.is_ok() => more(spares),
            Some(spare) if result.is_err() && ID3D12Device::from_raw_borrowed(&this).is_some_and(|device| device.GetDeviceRemovedReason().is_err()) => return spare.query(iid, out),
            _ => {}
        }
        result
    });
    spared.unwrap_or(result)
}

unsafe extern "system" fn allocator(this: *mut c_void, kind: D3D12_COMMAND_LIST_TYPE, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let Some((real, ..)) = MADE_BY.wait() else { return E_FAIL };
    if kind != D3D12_COMMAND_LIST_TYPE_DIRECT {
        return real(this, kind, iid, out);
    }
    let make = |out: *mut *mut c_void| real(this, kind, iid, out);
    made(this, iid, out, make, |spares| spares.allocator.as_ref().and_then(|allocator| allocator.cast().ok()), |spares| {
        let mut spare = std::ptr::null_mut();
        if real(this, kind, &ID3D12CommandAllocator::IID, &mut spare).is_ok() {
            spares.allocator = Some(ID3D12CommandAllocator::from_raw(spare));
        }
    })
}

unsafe extern "system" fn list(this: *mut c_void, node: u32, kind: D3D12_COMMAND_LIST_TYPE, with: *mut c_void, pipeline: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let Some((_, real, _)) = MADE_BY.wait() else { return E_FAIL };
    if kind != D3D12_COMMAND_LIST_TYPE_DIRECT {
        return real(this, node, kind, with, pipeline, iid, out);
    }
    let make = |out: *mut *mut c_void| real(this, node, kind, with, pipeline, iid, out);
    made(this, iid, out, make, |spares| spares.list.clone(), |spares| {
        let mut spare = std::ptr::null_mut();
        let Some(allocator) = &spares.allocator else { return };
        if real(this, node, kind, allocator.as_raw(), std::ptr::null_mut(), &ID3D12GraphicsCommandList::IID, &mut spare).is_ok() {
            spares.list = Some(IUnknown::from_raw(spare));
        }
    })
}

unsafe extern "system" fn heap(this: *mut c_void, desc: *const D3D12_DESCRIPTOR_HEAP_DESC, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let Some((.., real)) = MADE_BY.wait() else { return E_FAIL };
    let make = |out: *mut *mut c_void| real(this, desc, iid, out);
    let Some(asked) = desc.as_ref().filter(|desc| desc.NumDescriptors <= DESCRIPTORS) else { return make(out) };
    let like = |spare: &D3D12_DESCRIPTOR_HEAP_DESC| (spare.Type, spare.Flags) == (asked.Type, asked.Flags);
    // One as big, as it's written to all the same
    let find = |spares: &Spares| spares.heaps.iter().find(|(spare, _)| like(spare) && spare.NumDescriptors >= asked.NumDescriptors).map(|(_, heap)| heap.clone());
    made(this, iid, out, make, find, |spares| {
        let mut spare = std::ptr::null_mut();
        if real(this, desc, &ID3D12DescriptorHeap::IID, &mut spare).is_ok() {
            spares.heaps.retain(|(had, _)| !like(had));
            spares.heaps.push((*asked, IUnknown::from_raw(spare)));
        }
    })
}
