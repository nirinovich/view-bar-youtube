//! Comandos do player (play/pause, anterior, proximo, seek, estado) pela arvore de
//! acessibilidade do Chrome (UIA). Volta o estado ANTES do clique quando da para saber.
use std::{sync::mpsc::channel, time::Duration};
use windows::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
};
use windows::core::{BOOL, Error, PWSTR, Result};

pub(super) const CMD_TOGGLE: u8 = 0; pub(super) const CMD_NEXT: u8 = 1; pub(super) const CMD_PREV: u8 = 2; pub(super) const CMD_READ: u8 = 3;
pub(super) fn player_control(cmd: u8, browsers: &[String]) -> Option<bool> {
    use windows::Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, COINIT_APARTMENTTHREADED},
            Threading::{OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::Accessibility::*,
    };
    use windows::Win32::System::Variant::VARIANT;
    struct Find { a: IUIAutomation, cond: IUIAutomationCondition, cmd: u8, browsers: Vec<String>, state: Option<bool> }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let f = &mut *(l.0 as *mut Find);
            if !IsWindowVisible(h).as_bool() { return BOOL(1) }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return BOOL(1) };
            let mut name = [0u16; 260];
            let mut len = name.len() as u32;
            let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), PWSTR(name.as_mut_ptr()), &mut len).is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(proc);
            if !ok { return BOOL(1) }
            let exe = String::from_utf16_lossy(&name[..len as usize]).to_lowercase();
            if !f.browsers.iter().any(|b| exe.contains(&b.to_lowercase())) { return BOOL(1) }
            let Ok(root) = f.a.ElementFromHandle(h) else { return BOOL(1) };
            let Ok(cache) = f.a.CreateCacheRequest() else { return BOOL(1) };
            let _ = cache.AddProperty(UIA_NamePropertyId);
            let Ok(all) = root.FindAllBuildCache(TreeScope_Descendants, &f.cond, &cache) else { return BOOL(1) };
            let n = all.Length().unwrap_or(0);
            for i in 0..n.min(500) {
                let Ok(el) = all.GetElement(i) else { continue };
                let Ok(v) = el.CachedName() else { continue };
                let s = String::from_utf16_lossy(&v).to_lowercase();
                let hit = match f.cmd {
                    // o botão diz o que vai fazer: "Pause" aparece quando esta tocando
                    CMD_TOGGLE => s == "play" || s == "pause" || s.starts_with("paus") || s.starts_with("reproduzir") || s.starts_with("reproducir") || s.starts_with("wiederge"),
                    CMD_NEXT => s == "next" || s.starts_with("next video") || s.starts_with("próximo") || s.starts_with("proxim") || s.starts_with("seguint"),
                    _ => s == "previous" || s == "prev" || s.starts_with("anterior") || s.starts_with("vÍD") || s.starts_with("vídeo anterior") || s.starts_with("video anterior"),
                };
                if !hit { continue }
                if f.cmd != CMD_READ && let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) { let _ = p.Invoke(); }
                f.state = Some(s.starts_with("paus"));
                return BOOL(0);
            }
            BOOL(1)
        }
    }
    // a varredura UIA pode travar: roda em thread propria com pilha grande
    let (tx, rx) = channel();
    let browsers = browsers.to_vec();
    let t = std::thread::Builder::new().stack_size(2 << 20).spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let out = (|| -> Result<bool> {
            let a: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let cond = a.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ButtonControlTypeId.0))?;
            let mut f = Find { a, cond, cmd, browsers, state: None };
            let _ = EnumWindows(Some(each), LPARAM((&mut f as *mut Find) as *mut _ as isize));
            f.state.ok_or_else(Error::empty)
        })();
        let _ = tx.send(out.ok());
    });
    if t.is_err() { return None }
    rx.recv_timeout(Duration::from_secs(6)).ok().flatten()
}

/// Arrasta a barra de progresso do YouTube: o slider de acessibilidade aceita o padrão
/// RangeValue, com valor em 0..100 como no aria do proprio video. Volta true se moveu.
pub(super) fn player_seek(part: f64, browsers: &[String]) -> bool {
    use windows::Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, COINIT_APARTMENTTHREADED},
            Threading::{OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::Accessibility::*,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{BOOL, PWSTR};
    struct Find { a: IUIAutomation, part: f64, browsers: Vec<String>, done: bool }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let f = &mut *(l.0 as *mut Find);
            let stop = (|| -> Result<bool> {
                if !IsWindowVisible(h).as_bool() { return Ok(false) }
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return Ok(false) };
                let mut name = [0u16; 260];
                let mut len = name.len() as u32;
                let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), PWSTR(name.as_mut_ptr()), &mut len).is_ok();
                let _ = windows::Win32::Foundation::CloseHandle(proc);
                if !ok { return Ok(false) }
                let exe = String::from_utf16_lossy(&name[..len as usize]).to_lowercase();
                if !f.browsers.iter().any(|b| exe.contains(&b.to_lowercase())) { return Ok(false) }
                let Ok(root) = f.a.ElementFromHandle(h) else { return Ok(false) };
                // o slider do video: o primeiro slider da pagina que aceita RangeValue
                let cond = f.a.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_SliderControlTypeId.0))?;
                let Ok(all) = root.FindAll(TreeScope_Descendants, &cond) else { return Ok(false) };
                let n = all.Length().unwrap_or(0);
                for i in 0..n.min(20) {
                    let Ok(el) = all.GetElement(i) else { continue };
                    let Ok(rv) = el.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) else { continue };
                    let (lo, hi) = (rv.CurrentMinimum()?, rv.CurrentMaximum()?);
                    if !(hi > lo) { continue }
                    let to = lo + (hi - lo) * f.part.clamp(0.0, 1.0);
                    if rv.SetValue(to).is_ok() { f.done = true; return Ok(true) }
                }
                Ok(false)
            })();
            BOOL(stop.map_or(1, |s| if s { 0 } else { 1 }))
        }
    }
    let (tx, rx) = channel();
    let browsers = browsers.to_vec();
    let _ = std::thread::Builder::new().stack_size(2 << 20).spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let out = (|| -> Result<bool> {
            let a: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let mut f = Find { a, part, browsers, done: false };
            let _ = EnumWindows(Some(each), LPARAM((&mut f as *mut Find) as *mut _ as isize));
            Ok(f.done)
        })();
        let _ = tx.send(out.unwrap_or(false));
    });
    rx.recv_timeout(Duration::from_secs(8)).unwrap_or(false)
}
