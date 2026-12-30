//! Probe (dev only): dump button names and slider RangeValue values from browser windows.
//! Run with a browser open on a playing YouTube video:
//! cargo run --release -p view-bar-youtube --example uidump
use windows::{
    core::*,
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, COINIT_APARTMENTTHREADED},
            Threading::{OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible},
        },
    },
};

fn browser_exe(hwnd: HWND) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return String::new() };
    let mut name = [0u16; 260];
    let mut len = name.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_FORMAT(0), PWSTR(name.as_mut_ptr()), &mut len) }.is_ok();
    let _ = unsafe { CloseHandle(h) };
    if ok { String::from_utf16_lossy(&name[..len as usize]).to_lowercase() } else { String::new() }
}

fn dump(a: &IUIAutomation, e: &IUIAutomationElement, depth: usize) {
    if depth > 30 { return; }
    unsafe {
        let ct = e.CurrentControlType().unwrap_or_default();
        if ct == UIA_ButtonControlTypeId || ct == UIA_SliderControlTypeId {
            let name = e.CurrentName().map(|v| String::from_utf16_lossy(&v)).unwrap_or_default();
            let mut info = format!("{} kind={} name={:?} ", depth, if ct == UIA_ButtonControlTypeId { "btn" } else { "slider" }, name);
            if let Ok(rv) = e.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) {
                info += &format!("range={:?} min={:?} max={:?}", rv.CurrentValue(), rv.CurrentMinimum(), rv.CurrentMaximum());
            }
            if e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok() { info += " invoke"; }
            println!("{info}");
        }
        let Ok(cond) = a.CreateTrueCondition() else { return };
        if let Ok(children) = e.FindAll(TreeScope_Children, &cond) {
            let n = children.Length().unwrap_or(0);
            for i in 0..n.min(300) {
                if let Ok(child) = children.GetElement(i) { dump(a, &child, depth + 1); }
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
        let exe = browser_exe(h);
        if unsafe { IsWindowVisible(h) }.as_bool() && (exe.contains("chrome") || exe.contains("msedge")) {
            let mut buf = [0u16; 512];
            let n = unsafe { GetWindowTextW(h, &mut buf) }.max(0) as usize;
            println!("WINDOW {} title={:?}", exe.rsplit(['\\', '/']).next().unwrap_or("?"), String::from_utf16_lossy(&buf[..n]));
            v.push(h);
        }
        BOOL(1)
    }
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(store_ptr as *mut _ as isize)); };
    for hwnd in store.iter().take(2) {
        let root = unsafe { a.ElementFromHandle(*hwnd)? };
        println!("=== tree of {} ===", hwnd.0 as isize);
        dump(&a, &root, 0);
    }
    Ok(())
}