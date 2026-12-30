//! Probe (dev only): does the UIA tree of a running Chrome expose the YouTube player
//! controls (buttons, RangeValue timeline)? Run with Chrome open on youtube.com:
//! cargo run --release -p view-bar-youtube --example uiprobe
use windows::{
    core::*,
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, COINIT_APARTMENTTHREADED},
            Threading::{OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::{
            Accessibility::{
                CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, IUIAutomationRangeValuePattern, TreeScope_Children, UIA_ButtonControlTypeId, UIA_InvokePatternId, UIA_RangeValuePatternId, UIA_SliderControlTypeId,
            },
            WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
        },
    },
};

fn is_chrome(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return false };
    let mut name = [0u16; 260];
    let mut len = name.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_FORMAT(0), PWSTR(name.as_mut_ptr()), &mut len) }.is_ok();
    let _ = unsafe { CloseHandle(h) };
    ok && String::from_utf16_lossy(&name[..len as usize]).to_lowercase().ends_with("chrome.exe")
}

/// Counts buttons/sliders in the tree and how many support Invoke / RangeValue.
fn walk(a: &IUIAutomation, e: &IUIAutomationElement, depth: usize, out: &mut Vec<(usize, i32, bool, bool)>) {
    let Ok(ct) = (unsafe { e.CurrentControlType() }) else { return };
    let kind = if ct == UIA_ButtonControlTypeId {
        0
    } else if ct == UIA_SliderControlTypeId {
        1
    } else {
        -1
    };
    let (mut inv, mut rng) = (false, false);
    if kind >= 0 {
        inv = unsafe { e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }.is_ok();
        rng = unsafe { e.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) }.is_ok();
        out.push((depth, kind, inv, rng));
    }
    if depth >= 26 || out.len() > 4000 {
        return;
    }
    let Ok(cond) = (unsafe { a.CreateTrueCondition() }) else { return };
    if let Ok(children) = unsafe { e.FindAll(TreeScope_Children, &cond) } {
        let n = unsafe { children.Length() }.unwrap_or(0);
        for i in 0..n.min(300) {
            if let Ok(child) = unsafe { children.GetElement(i) } {
                walk(a, &child, depth + 1, out);
            }
        }
    }
}

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let a: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }?;
    let mut store: Vec<HWND> = Vec::new();
    let store_ptr: *mut Vec<HWND> = &mut store;
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = unsafe { &mut *(l.0 as *mut Vec<HWND>) };
        if unsafe { IsWindowVisible(h) }.as_bool() && is_chrome(h) { v.push(h); }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(store_ptr as *mut _ as isize));
    }
    let hwnds = store;
    println!("chrome windows: {}", hwnds.len());
    let Some(&hwnd) = hwnds.first() else { return Ok(()) };

    let root = unsafe { a.ElementFromHandle(hwnd)? };
    let mut out = Vec::new();
    walk(&a, &root, 0, &mut out);
    let (btns, sliders): (Vec<&_>, Vec<&_>) = out.iter().partition(|x| x.1 == 0);
    let inv_n = btns.iter().filter(|x| x.2).count();
    let rng_n = sliders.iter().filter(|x| x.3).count();
    println!("buttons: {} (invoke: {}), sliders: {} (range: {})", btns.len(), inv_n, sliders.len(), rng_n);
    for d in out.iter().take(30) {
        println!("depth {} kind {} invoke {} range {}", d.0, d.1, d.2, d.3);
    }
    if let Some(x) = out.iter().find(|x| x.3) {
        // read the value of the first range element found
        println!("first range element at depth {}", x.0);
    }
    Ok(())
}
