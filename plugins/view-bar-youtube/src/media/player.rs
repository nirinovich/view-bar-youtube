//! Comandos do player (play/pause, anterior, proximo, seek, estado) pela arvore de
//! acessibilidade do navegador (UIA). Volta o estado ANTES do clique quando da para saber.
//!
//! Os nomes dos botoes dependem do idioma do navegador (nesta maquina e frances),
//! entao o casamento de nomes vive em funcoes puras aqui em cima, testaveis sem Windows.
use std::{sync::mpsc::channel, time::Duration};
use windows::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
};
use windows::core::{BOOL, Error, PWSTR, Result};

/// Botao de play/pause no qualquer idioma que apareca nos navegadores suportados.
pub(super) fn is_toggle(s: &str) -> bool {
    s.contains("paus") // "Pause" (en), "Mettre en pause" (fr), "Pausar" (es/pt), "Pausieren" (de)
        || s == "play" || s == "lire" // en / fr: o botao diz o que VAI fazer
        || s.starts_with("reproduc") || s.starts_with("reproduz") || s.starts_with("wiederge") || s.starts_with("abspiel")
}
/// Botao de proximo video: "Next", "Vidéo suivante", "Suivant", "Próximo", "Siguiente", "Nächste".
pub(super) fn is_next(s: &str) -> bool {
    s.starts_with("next") || s.starts_with("próximo") || s.starts_with("proxim") || s.starts_with("seguint")
        || s.contains("suivant") || s.starts_with("siguiente") || s.starts_with("nächste") || s.starts_with("nachste")
}
/// Botao de video anterior: "Previous", "Précédent", "Anterior", "Vídeo anterior".
pub(super) fn is_prev(s: &str) -> bool {
    s == "previous" || s == "prev" || s.starts_with("anterior") || s.starts_with("précédent")
        || s.starts_with("precedent") || s.starts_with("précedent") || s.starts_with("vídeo anterior")
        || s.starts_with("video anterior") || s.starts_with("video precedente")
}
/// O botao oferece "Pause": entao o video esta tocando AGORA.
pub(super) fn shows_pause(s: &str) -> bool { s.contains("paus") }

/// Escolhe a barra de tempo entre os sliders da pagina: descarta o volume e sliders sem
/// alcance (0..1, decorativos). Volta (parte 0..1, duracao em segundos) do slider do video.
pub(super) fn pick_slider(name: &str, value: f64, lo: f64, hi: f64) -> Option<(f64, f64)> {
    let low = name.to_lowercase();
    if low.contains("volume") || low.contains("volum") || low.contains("lautstärke") || low.contains("lautstarke") { return None }
    if !(hi > lo) || hi <= 5.0 { return None } // volume 0..1 e afins ficam fora
    Some((((value - lo) / (hi - lo)).clamp(0.0, 1.0), hi))
}

pub(super) const CMD_TOGGLE: u8 = 0; pub(super) const CMD_NEXT: u8 = 1; pub(super) const CMD_PREV: u8 = 2;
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
                let hit = match f.cmd { CMD_TOGGLE => is_toggle(&s), CMD_NEXT => is_next(&s), _ => is_prev(&s) };
                if !hit { continue }
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) { let _ = p.Invoke(); }
                // o botao diz o que vai fazer: se oferece "Pause", o video esta tocando agora
                f.state = Some(shows_pause(&s));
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

/// O que a pagina do video diz agora: tocando, posicao e duracao em segundos (via slider
/// RangeValue do proprio video) e quais botoes existem de fato na pagina.
pub(super) struct Live { pub playing: Option<bool>, pub pos: Option<f64>, pub dur: Option<f64>, pub has_next: bool, pub has_prev: bool }

/// Le em uma so varredura: o nome do botao play/pause (tocando?), o valor do slider de
/// tempo (posicao e duracao reais, sincronizado com o video) e a existencia de anterior/proximo.
pub(super) fn player_state(browsers: &[String]) -> Option<Live> {
    use windows::Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, COINIT_APARTMENTTHREADED},
            Threading::{OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::Accessibility::*,
    };
    use windows::Win32::System::Variant::VARIANT;
    struct Look { a: IUIAutomation, cond_btn: IUIAutomationCondition, cond_sld: IUIAutomationCondition, browsers: Vec<String>, live: Live, seen: bool }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let f = &mut *(l.0 as *mut Look);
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
            f.seen = true;
            // botoes: play/pause, anterior, proximo
            if let Ok(cache) = f.a.CreateCacheRequest() {
                let _ = cache.AddProperty(UIA_NamePropertyId);
                if let Ok(all) = root.FindAllBuildCache(TreeScope_Descendants, &f.cond_btn, &cache) {
                    let n = all.Length().unwrap_or(0);
                    for i in 0..n.min(500) {
                        let Ok(el) = all.GetElement(i) else { continue };
                        let Ok(v) = el.CachedName() else { continue };
                        let s = String::from_utf16_lossy(&v).to_lowercase();
                        if f.live.playing.is_none() && is_toggle(&s) { f.live.playing = Some(shows_pause(&s)); }
                        if is_next(&s) { f.live.has_next = true; }
                        if is_prev(&s) { f.live.has_prev = true; }
                    }
                }
            }
            // sliders: o primeiro slider de alcance (nao volume) e a barra de tempo do video
            if let Ok(all) = root.FindAll(TreeScope_Descendants, &f.cond_sld) {
                let n = all.Length().unwrap_or(0);
                for i in 0..n.min(20) {
                    let Ok(el) = all.GetElement(i) else { continue };
                    let Ok(rv) = el.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) else { continue };
                    let (Ok(val), Ok(lo), Ok(hi)) = (rv.CurrentValue(), rv.CurrentMinimum(), rv.CurrentMaximum()) else { continue };
                    let name = el.CurrentName().map(|v| String::from_utf16_lossy(&v)).unwrap_or_default();
                    if let Some((part, dur)) = pick_slider(&name, val, lo, hi) { f.live.pos = Some(part); f.live.dur = Some(dur); break }
                }
            }
            if f.live.playing.is_some() && f.live.pos.is_some() { BOOL(0) } else { BOOL(1) }
        }
    }
    let (tx, rx) = channel();
    let browsers = browsers.to_vec();
    let _ = std::thread::Builder::new().stack_size(2 << 20).spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let out = (|| -> Result<Live> {
            let a: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let cond_btn = a.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ButtonControlTypeId.0))?;
            let cond_sld = a.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_SliderControlTypeId.0))?;
            let mut f = Look { a, cond_btn, cond_sld, browsers, live: Live { playing: None, pos: None, dur: None, has_next: false, has_prev: false }, seen: false };
            let _ = EnumWindows(Some(each), LPARAM((&mut f as *mut Look) as *mut _ as isize));
            if f.seen { Ok(f.live) } else { Err(Error::empty()) }
        })();
        let _ = tx.send(out.ok());
    });
    rx.recv_timeout(Duration::from_secs(8)).ok().flatten()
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toggle_names() {
        for s in ["play", "pause", "mettre en pause", "lire", "reproducir", "reproduzir", "wiedergabe pausieren"] {
            assert!(is_toggle(&s.to_lowercase()), "deveria ser toggle: {s}");
        }
        for s in ["volume", "précédent", "suivant", "next video", "close", "like this video"] {
            assert!(!is_toggle(&s.to_lowercase()), "nao deveria ser toggle: {s}");
        }
    }
    #[test]
    fn next_names() {
        for s in ["next", "next video", "vidéo suivante", "suivant", "próximo", "siguiente", "nächste"] {
            assert!(is_next(&s.to_lowercase()), "deveria ser next: {s}");
        }
        for s in ["précédent", "previous", "previous video"] {
            assert!(!is_next(&s.to_lowercase()), "nao deveria ser next: {s}");
        }
    }
    #[test]
    fn prev_names() {
        for s in ["previous", "prev", "précédent", "anterior", "vídeo anterior", "video anterior"] {
            assert!(is_prev(&s.to_lowercase()), "deveria ser prev: {s}");
        }
        for s in ["suivant", "next", "próximo"] {
            assert!(!is_prev(&s.to_lowercase()), "nao deveria ser prev: {s}");
        }
    }
    #[test]
    fn pause_word() {
        for s in ["pause", "mettre en pause", "pausar", "pausieren"] { assert!(shows_pause(&s.to_lowercase()), "deveria tocar: {s}"); }
        for s in ["play", "lire", "reproducir"] { assert!(!shows_pause(&s.to_lowercase()), "deveria estar pausado: {s}"); }
    }
    #[test]
    fn slider_choice() {
        // volume fica fora; o slider do video entrega a posicao 0..1 e a duracao
        assert_eq!(pick_slider("Volume", 50.0, 0.0, 100.0), None);
        assert_eq!(pick_slider("Volume d'audio", 50.0, 0.0, 1.0), None);
        let (part, dur) = pick_slider("Utilisez les fleches pour rechercher", 30.0, 0.0, 120.0).unwrap();
        assert!((part - 0.25).abs() < 1e-9 && (dur - 120.0).abs() < 1e-9);
        // slider sem alcance ou decorativo (0..1) fica fora
        assert_eq!(pick_slider("", 0.5, 0.0, 1.0), None);
        assert_eq!(pick_slider("", 0.0, 3.0, 3.0), None);
        // valor fora da faixa e aparado
        let (part, _) = pick_slider("", 500.0, 0.0, 100.0).unwrap();
        assert_eq!(part, 1.0);
    }
}