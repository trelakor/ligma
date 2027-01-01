//! What the GPU was at when it was removed, for finding what kept it so long
//! that Windows stopped it. D3D12 keeps a record of each list of commands
//! and how far the GPU got with it, which costs a little on each, so only in
//! tests and with dev tools

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::*;

/// Whether it was in this process, which a test may not notice, as all is
/// started over
#[cfg(test)]
pub static HUNG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Has D3D12 keep the record for devices made from now on
pub fn record() {
    if !cfg!(test) && !super::dev() {
        return;
    }
    let mut settings: Option<ID3D12DeviceRemovedExtendedDataSettings1> = None;
    if let Some(settings) = unsafe { D3D12GetDebugInterface(&mut settings) }.ok().and(settings) {
        unsafe {
            settings.SetAutoBreadcrumbsEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
            settings.SetBreadcrumbContextEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
        }
    }
}

/// Why the GPU `device` is of was removed, and what it was at where that's
/// recorded
pub fn why(device: &ID3D12Device) -> String {
    let Err(error) = (unsafe { device.GetDeviceRemovedReason() }) else {
        return "it's still there".into();
    };
    let at = device.cast::<ID3D12DeviceRemovedExtendedData1>().map(|data| unfinished(&data)).unwrap_or_default();
    let why = format!("{:#x}{at}", error.code().0);
    // Removed is what tests ask for themselves
    #[cfg(test)]
    if error.code() != windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED {
        super::validation::tell("HUNG", 0, &format!("Windows stopped the GPU: {why}"), "");
        HUNG.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    why
}

/// Each list the GPU started and didn't finish: the last it did of it, and
/// the names of what's around
fn unfinished(data: &ID3D12DeviceRemovedExtendedData1) -> String {
    let output = match unsafe { data.GetAutoBreadcrumbsOutput1() } {
        Ok(output) => output,
        Err(error) => return format!(", what it was at isn't recorded: {:#x}", error.code().0),
    };
    let (mut said, mut lists, mut waiting) = (String::new(), 0, 0);
    let mut next = output.pHeadAutoBreadcrumbNode;
    while let Some(node) = unsafe { next.as_ref() } {
        next = node.pNext;
        let done = unsafe { node.pLastBreadcrumbValue.as_ref() }.map_or(0, |done| *done);
        lists += 1;
        waiting += (done == 0) as usize;
        if done == 0 || done >= node.BreadcrumbCount || node.pCommandHistory.is_null() {
            continue;
        }
        let kinds = unsafe { std::slice::from_raw_parts(node.pCommandHistory, node.BreadcrumbCount as usize) };
        let names = match node.pBreadcrumbContexts.is_null() {
            true => &[][..],
            false => unsafe { std::slice::from_raw_parts(node.pBreadcrumbContexts, node.BreadcrumbContextsCount as usize) },
        };
        said += &format!("\n  did {done} of {}, then:", node.BreadcrumbCount);
        // From the last with a name, which it's likely in
        let from = names.iter().map(|name| name.BreadcrumbIndex).filter(|at| *at <= done).max().unwrap_or(done);
        for index in from..(done + 6).min(node.BreadcrumbCount) {
            let name = names.iter().find(|name| name.BreadcrumbIndex == index && !name.pContextString.is_null());
            let name = name.map(|name| unsafe { name.pContextString.display() }.to_string()).unwrap_or_default();
            let kind = match kinds[index as usize] {
                D3D12_AUTO_BREADCRUMB_OP_BEGINEVENT | D3D12_AUTO_BREADCRUMB_OP_SETMARKER => "",
                D3D12_AUTO_BREADCRUMB_OP_ENDEVENT => "end",
                D3D12_AUTO_BREADCRUMB_OP_DISPATCH => "dispatch",
                D3D12_AUTO_BREADCRUMB_OP_EXECUTEINDIRECT => "indirect",
                D3D12_AUTO_BREADCRUMB_OP_DRAWINSTANCED | D3D12_AUTO_BREADCRUMB_OP_DRAWINDEXEDINSTANCED => "draw",
                D3D12_AUTO_BREADCRUMB_OP_RESOURCEBARRIER => "barrier",
                other => &format!("#{}", other.0),
            };
            said += &format!(" {}{kind}{name}{}", if index == done { "[" } else { "" }, if index == done { "]" } else { "" });
        }
    }
    format!(", {lists} lists recorded, {waiting} not started{said}")
}
