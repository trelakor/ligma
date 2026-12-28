//! Vello's shaders are compiled with DXC, linked into Ligma, which took 3 s of
//! many threads each time it started, up to 15 s on a busy machine, with
//! nothing drawn meanwhile. wgpu has no way to keep what comes out, so DXC's own
//! table of functions is pointed here, which keeps it on disk as
//! `shader_cache` does what D3DCompile makes, and reads those the app has
//! compiled already

use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::core::{Interface, OutRef, Result, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::Win32::Graphics::Direct3D::Dxc::{
    CLSID_DxcCompiler, CLSID_DxcUtils, DxcBuffer, IDxcBlob, IDxcBlobEncoding, IDxcBlobUtf16, IDxcCompiler3, IDxcOperationResult_Impl, IDxcResult, IDxcResult_Impl, IDxcUtils,
    DXC_CP_ACP, DXC_CP_UTF8, DXC_OUT_ERRORS, DXC_OUT_KIND, DXC_OUT_OBJECT,
};

type Compile = unsafe extern "system" fn(*mut c_void, *const DxcBuffer, *const PCWSTR, u32, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;

struct Cache {
    original: Compile,
    dir: PathBuf,
}

static CACHE: OnceLock<Option<Cache>> = OnceLock::new();

/// Points DXC's compiler at the cache, once
pub fn install() {
    CACHE.get_or_init(|| {
        let made = unsafe { cache() };
        if let Err(error) = &made {
            log::warn!("native renderer: Vello's shaders aren't kept: {error}");
        }
        made.ok()
    });
}

unsafe fn create<T: Interface>(class: &GUID) -> Result<T> {
    let mut made = std::ptr::null_mut();
    HRESULT(mach_dxcompiler_rs::DxcCreateInstance((class as *const GUID).cast(), (&T::IID as *const GUID).cast(), &mut made)).ok()?;
    if made.is_null() {
        return Err(E_FAIL.into());
    }
    Ok(T::from_raw(made))
}

unsafe fn cache() -> Result<Cache> {
    let dir = super::shader_cache::dir().ok_or(E_FAIL)?;
    let compiler: IDxcCompiler3 = create(&CLSID_DxcCompiler)?;
    // Every compiler DXC makes has the same table
    let slot = std::ptr::addr_of!(Interface::vtable(&compiler).Compile) as *mut *const c_void;
    let original = super::shader_cache::replace(slot, cached as *const c_void).ok_or(E_FAIL)?;
    Ok(Cache { original: std::mem::transmute::<*const c_void, Compile>(original), dir })
}

/// A 128 bit key for what's compiled, how and with which DXC, as another's
/// programs aren't the same
fn key(source: &[u8], args: &[&[u16]]) -> u128 {
    let half = |seed: u64| {
        let mut hasher = std::hash::DefaultHasher::new();
        (seed, source, args, env!("LIGMA_DXC")).hash(&mut hasher);
        hasher.finish()
    };
    ((half(0x9e37_79b9_7f4a_7c15) as u128) << 64) | half(0x2545_f491_4f6c_dd1d) as u128
}

unsafe extern "system" fn cached(this: *mut c_void, source: *const DxcBuffer, args: *const PCWSTR, count: u32, include: *mut c_void, iid: *const GUID, result: *mut *mut c_void) -> HRESULT {
    // Reached once the table's patched, maybe a moment before the cache is
    // set, which it's then waited on for
    let Some(cache) = CACHE.wait() else { return E_FAIL };
    let compile = || (cache.original)(this, source, args, count, include, iid, result);
    // What an include handler adds isn't known, so it's compiled each time
    if source.is_null() || (*source).Ptr.is_null() || (args.is_null() && count > 0) || !include.is_null() || iid.is_null() || *iid != IDxcResult::IID || result.is_null() {
        return compile();
    }
    let text = std::slice::from_raw_parts((*source).Ptr as *const u8, (*source).Size);
    let args: Vec<&[u16]> = (0..count as usize).map(|index| (*args.add(index)).as_wide()).collect();
    let key = key(text, &args);
    let file = cache.dir.join(format!("{key:032x}.dxil"));
    #[cfg(test)]
    let watched = super::shader_cache::MADE.lock().unwrap().is_some();
    #[cfg(not(test))]
    let watched = false;
    #[cfg(test)]
    if let Some(kept) = super::shader_cache::made_before(key).and_then(|bytes| Kept::new(&bytes).ok()) {
        *result = IDxcResult::from(kept).into_raw();
        return HRESULT(0);
    }
    let from = [|key, _: &std::path::Path| super::packed::vello(key), |_, file: &std::path::Path| super::shader_cache::kept(file)];
    for (from, count) in from.iter().zip(&super::packed::FROM).filter(|_| !watched) {
        if let Some(kept) = from(key, &file).and_then(|bytes| Kept::new(&bytes).ok()) {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *result = IDxcResult::from(kept).into_raw();
            return HRESULT(0);
        }
    }
    super::packed::FROM[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let start = std::time::Instant::now();
    #[cfg(test)]
    let had = super::shader_cache::thread_time();
    let status = compile();
    #[cfg(test)]
    let keeps = {
        let entry = args.iter().position(|arg| String::from_utf16_lossy(arg) == "-E").and_then(|at| args.get(at + 1)).map(|entry| String::from_utf16_lossy(entry)).unwrap_or_default();
        let program = IDxcResult::from_raw_borrowed(&*result).filter(|_| status.is_ok()).and_then(|result| program(result));
        let program = program.map_or(Vec::new(), |program| std::slice::from_raw_parts(program.GetBufferPointer() as *const u8, program.GetBufferSize()).to_vec());
        super::shader_cache::made(&format!("Vello's {entry}"), (key, program), text.len(), had, super::shader_cache::BEFOREHAND) && !watched
    };
    #[cfg(not(test))]
    let keeps = true;
    if status.is_ok() && keeps {
        if let Some(program) = IDxcResult::from_raw_borrowed(&*result).and_then(|result| program(result)) {
            super::shader_cache::keep(&file, std::slice::from_raw_parts(program.GetBufferPointer() as *const u8, program.GetBufferSize()));
        }
    }
    super::render::trace(|| format!("compiled one of Vello's programs {:.1}ms", start.elapsed().as_secs_f64() * 1000.0));
    status
}

/// What came out of a compile, where nothing was said against it
unsafe fn program(result: &IDxcResult) -> Option<IDxcBlob> {
    result.GetStatus().ok()?.ok().ok()?;
    let mut said: Option<IDxcBlob> = None;
    let _ = result.GetOutput(DXC_OUT_ERRORS, &mut None, &mut said);
    // Text ends with a zero
    if said.is_some_and(|said| said.GetBufferSize() > 1) {
        return None;
    }
    let mut program: Option<IDxcBlob> = None;
    result.GetOutput(DXC_OUT_OBJECT, &mut None, &mut program).ok()?;
    program
}

/// A program read back, as DXC hands over one it's compiled
#[windows::core::implement(IDxcResult)]
struct Kept {
    program: IDxcBlobEncoding,
    errors: IDxcBlobEncoding,
}

impl Kept {
    unsafe fn new(bytes: &[u8]) -> Result<Self> {
        let utils: IDxcUtils = create(&CLSID_DxcUtils)?;
        Ok(Self { program: utils.CreateBlob(bytes.as_ptr().cast(), bytes.len() as u32, DXC_CP_ACP)?, errors: utils.CreateBlob(c"".as_ptr().cast(), 1, DXC_CP_UTF8)? })
    }
}

impl IDxcOperationResult_Impl for Kept_Impl {
    fn GetStatus(&self) -> Result<HRESULT> {
        Ok(HRESULT(0))
    }

    fn GetResult(&self) -> Result<IDxcBlob> {
        self.program.cast()
    }

    fn GetErrorBuffer(&self) -> Result<IDxcBlobEncoding> {
        Ok(self.errors.clone())
    }
}

impl IDxcResult_Impl for Kept_Impl {
    fn HasOutput(&self, kind: DXC_OUT_KIND) -> BOOL {
        (kind == DXC_OUT_OBJECT || kind == DXC_OUT_ERRORS).into()
    }

    fn GetOutput(&self, kind: DXC_OUT_KIND, iid: *const GUID, out: *mut *mut c_void, name: OutRef<IDxcBlobUtf16>) -> Result<()> {
        let blob = match kind {
            DXC_OUT_OBJECT => &self.program,
            DXC_OUT_ERRORS => &self.errors,
            _ => return Err(E_INVALIDARG.into()),
        };
        if !name.is_null() {
            name.write(None)?;
        }
        unsafe { blob.query(iid, out) }.ok()
    }

    fn GetNumOutputs(&self) -> u32 {
        2
    }

    fn GetOutputByIndex(&self, index: u32) -> DXC_OUT_KIND {
        if index == 0 { DXC_OUT_OBJECT } else { DXC_OUT_ERRORS }
    }

    fn PrimaryOutput(&self) -> DXC_OUT_KIND {
        DXC_OUT_OBJECT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program read back is the one DXC made, and one that doesn't compile
    /// still says why
    #[test]
    fn reads_back_what_was_compiled() {
        install();
        let cache = CACHE.get().unwrap().as_ref().unwrap_or_else(|| panic!("DXC's functions weren't replaced: {:?}", unsafe { cache() }.err()));
        // Not one that's been kept before
        let source = format!("[numthreads(1, 1, 1)] void main() {{}} // {:?}", std::time::SystemTime::now());
        let args = [windows::core::w!("-E"), windows::core::w!("main"), windows::core::w!("-T"), windows::core::w!("cs_6_0")];
        let compile = |source: &str| unsafe {
            let compiler: IDxcCompiler3 = create(&CLSID_DxcCompiler).unwrap();
            let buffer = DxcBuffer { Ptr: source.as_ptr().cast(), Size: source.len(), Encoding: DXC_CP_UTF8.0 };
            compiler.Compile::<_, IDxcResult>(&buffer, Some(&args), None).unwrap()
        };
        let bytes = |result: &IDxcResult| unsafe { program(result) }.map(|blob| unsafe { std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()) }.to_vec());
        let wide: Vec<&[u16]> = args.iter().map(|arg| unsafe { arg.as_wide() }).collect();
        let file = cache.dir.join(format!("{:032x}.dxil", key(source.as_bytes(), &wide)));
        let first = bytes(&compile(&source)).unwrap();
        assert_eq!(std::fs::read(&file).ok().as_ref(), Some(&first), "it wasn't kept");
        let again = compile(&source);
        assert!(super::super::shader_cache::whole(&first));
        assert_eq!(bytes(&again), Some(first.clone()));
        std::fs::write(&file, &first[..first.len() / 2]).unwrap();
        assert_eq!(bytes(&compile(&source)), Some(first), "one cut short was used");
        let _ = std::fs::remove_file(&file);
        let wrong = compile("not a shader");
        assert!(bytes(&wrong).is_none());
        let mut said: Option<IDxcBlob> = None;
        unsafe { wrong.GetOutput(DXC_OUT_ERRORS, &mut None, &mut said) }.unwrap();
        assert!(unsafe { said.unwrap().GetBufferSize() } > 1);
    }
}
