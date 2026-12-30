//! O caminho sem SMTC: o titulo da aba do navegador alimenta a pilula, a duracao e a capa
//! saem de uma busca no proprio YouTube; os comandos do player vao pelo Chrome (media::player).
use super::{player::{player_control, player_seek, player_state, CMD_NEXT, CMD_PREV, CMD_TOGGLE}, Do, Msg, NOW, Snap, snap, BROWSERS, now};
use crate::{cover, settings};
use regex_lite::Regex;
use std::{sync::{Arc, mpsc::Receiver}, time::{Duration, Instant}};
use windows::{core::{HSTRING, Result}, Foundation::Uri};
/// Sem SMTC o Windows nao avisa nada: le o titulo da aba do YouTube na janela do navegador,
/// a duracao sai da pagina do proprio video (durationSeconds) e o play/pause, do botao
/// da acessibilidade do Chrome. Trocar de aba sem trocar de video nao limpa a barra.
pub(super) fn fallback(rx: Receiver<Msg>, size: u32, changed: impl Fn(bool) + Send + Sync + 'static) {
    let changed = Arc::new(changed);
    let browsers = settings::browsers().unwrap_or_else(|| BROWSERS.iter().map(|s| s.to_string()).collect());
    let mut shown: Option<String> = None;
    let mut end = 0i64; // duracao em 100 ns
    let mut pos = 0i64; // posicao em 100 ns
    let mut at = now();
    let mut playing = true;
    let mut poll = Instant::now();
    loop {
        // comandos da pilula: play/pause, anterior e proximo pelo botao do Chrome
        let mut due = true;
        while let Ok(m) = rx.recv_timeout(Duration::from_millis(500)) {
            match m {
                Msg::Do(Do::Toggle) if shown.is_some() => if let Some(was) = player_control(CMD_TOGGLE, &browsers) {
                    if playing { pos += (now() - at).max(0); }
                    playing = !was;
                    at = now();
                    changed(true); // a pilula troca o icone play/pause na hora do clique
                },
                // trocar de video zera o relogio: a duracao nova chega na busca/slider
                Msg::Do(Do::Next) if shown.is_some() => { let _ = player_control(CMD_NEXT, &browsers); (end, pos) = (0, 0); },
                Msg::Do(Do::Prev) if shown.is_some() => { let _ = player_control(CMD_PREV, &browsers); (end, pos) = (0, 0); },
                Msg::Do(Do::Seek(part)) if shown.is_some() => {
                    if player_seek(part, &browsers) && end > 0 {
                        let mut n: Snap = (*snap()).clone();
                        n.position = (end as f64 * part.clamp(0.0, 1.0)) as i64;
                        n.at = now();
                        pos = n.position;
                        *NOW.lock().unwrap() = Some(Arc::new(n));
                        changed(true); // a barra de tempo salta junto com o seek
                    }
                },
                _ => {}
            }
            due = false;
        }
        if due {
            let found = unsafe { window_youtube() };
            match found {
                Some(_) => {}
                // A escolha do dono: a pilula nao some enquanto houver navegador aberto; trocar de aba
                // (ou ate fechar o YouTube) deixa o ultimo video ai. So fecha quando o navegador fecha.
                None if unsafe { browser_open(&browsers) } => {}
                None => {
                    if shown.take().is_some() {
                        let mut n: Snap = (*snap()).clone();
                        (n.id, n.title, n.artist, n.cover, n.color, n.playing, n.end, n.position) = (None, Default::default(), Default::default(), None, None, false, 0, 0);
                        n.track += 1;
                        *NOW.lock().unwrap() = Some(Arc::new(n));
                        changed(true);
                    }
                }
            }
            if let Some((raw, key)) = found {
                let title = clean(&raw);
                if !title.is_empty() && Some(title.clone()) != shown {
                    shown = Some(title.clone());
                    (end, pos, at, playing) = (0, 0, now(), true);
                    let mut n: Snap = (*snap()).clone();
                    n.id = Some(format!("{key}.window"));
                    (n.title, n.artist, n.playing, n.position, n.at, n.end) = (title.clone(), String::new(), true, 0, now(), 0);
                    n.last_play = Some(Instant::now()); // a pilula fica enquanto o navegador vive
                    n.track += 1;
                    *NOW.lock().unwrap() = Some(Arc::new(n));
                    changed(true);
                    // a capa e a duracao chegam depois da busca; se o titulo mudou no meio, nem vale baixar
                    let t = title.clone();
                    let changed2 = changed.clone();
                    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
                        let Some(id) = search_id(&t) else { return };
                        match page_detail(&id, &t, size) {
                            Ok((pic, dur)) => {
                                let mut n: Snap = (*snap()).clone();
                                if n.title == t {
                                    n.cover = Some(Arc::new(pic));
                                    n.color = n.cover.as_ref().and_then(|c| c.vivid());
                                    if let Some(d) = dur { n.end = d as i64 * 10_000_000; }
                                    n.track += 1;
                                    *NOW.lock().unwrap() = Some(Arc::new(n));
                                    changed2(true);
                                }
                            }
                            Err(e) => crate::log(&format!("thumb: {:?}", e.code())),
                        }
                    });
                }
            }
        }
        // a cada 2 s a pagina do video responde: tocando, e a posicao/duracao REAIS do slider
        // de tempo do proprio player (sincronizado com o video, nao e relogioestimado)
        if shown.is_some() && poll.elapsed() > Duration::from_secs(2) {
            poll = Instant::now();
            if let Some(l) = player_state(&browsers) {
                if let Some(p) = l.playing {
                    if p != playing {
                        if playing { pos += (now() - at).max(0); }
                        playing = p;
                        at = now();
                        changed(true); // pause fora da pilula (teclado, clique na pagina) tambem troca o icone
                    }
                }
                // o slider manda quando existe: posicao e duracao vem dele, em segundos
                if let (Some(part), Some(dur)) = (l.pos, l.dur) {
                    if dur > 1.0 {
                        end = (dur * 1e7) as i64;
                        pos = (part * dur * 1e7) as i64;
                        at = now();
                    }
                }
                let mut n: Snap = (*snap()).clone();
                n.playing = playing;
                n.can_prev = l.has_prev;
                n.can_next = l.has_next;
                if end > 0 {
                    n.can_seek = true;
                    n.end = end;
                    n.position = pos.min(end);
                    n.at = now();
                }
                if playing { n.last_play = Some(Instant::now()) }
                *NOW.lock().unwrap() = Some(Arc::new(n));
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Tira "(29)" ou "3+" do comeco do titulo: e o aviso de notificacoes do YouTube, nao faz parte do nome.
pub(super) fn clean(raw: &str) -> String {
    Regex::new(r"^(?:\(\d{1,6}\)|\d{1,6}\+)(?:\s+|$)").map_or_else(|_| raw.to_string(), |re| re.replace(raw.trim_start(), "").trim().to_string())
}

/// Baixa os bytes de uma URL. NESTA maquina os stacks Win32 falham para o YouTube:
/// WinRT (IBuffer->IStream = E_NOINTERFACE), WinINet (ERROR_SEEK_NOT_SET em youtube.com)
/// e WinHTTP (404 do edge do Google para qualquer host). ureq (rustls + webpki-roots,
/// TLS puro em Rust) e o unico caminho verificado que funciona aqui, igual ao curl.
fn download(url: &str) -> Result<Vec<u8>> {
    const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36";
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(30)).build();
    let resp = agent.get(url)
        .set("User-Agent", UA)
        .set("Accept", "*/*")
        .set("Accept-Language", "en-US,en;q=0.9")
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(|e| windows::core::Error::new(windows::core::HRESULT(0x80070057u32.cast_signed()), e.to_string()))?;
    let mut out = Vec::new();
    let mut reader: Box<dyn std::io::Read> = resp.into_reader();
    let mut buf = [0u8; 64 * 1024];
    while out.len() < 8 << 20 {
        match std::io::Read::read(&mut reader, &mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) => return Err(windows::core::Error::new(windows::core::HRESULT(0x80070057u32.cast_signed()), e.to_string())),
        }
    }
    if out.is_empty() { return Err(windows::core::Error::new(windows::core::HRESULT(0x80070057u32.cast_signed()), "empty body")) }
    Ok(out)
}

/// O primeiro resultado cujo titulo bate com o nosso (sem caixa nem espacos); sem bater nenhuma, o primeiro da busca.
/// Volta (videoId, duracao em segundos quando encontrada perto do id).
fn video_info(html: &str, title: &str) -> Option<(String, Option<u64>)> {
    let re = Regex::new(r#""videoId":"([A-Za-z0-9_-]{11})""#).ok()?;
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let want = plain(title);
    let mut first = None;
    for c in re.captures_iter(html) {
        let m = c.get(1)?;
        let tail = &html[m.end()..html[m.end()..].char_indices().nth(9_000).map_or(html.len(), |(i, _)| m.end() + i)];
        let dur = length_secs(tail);
        if first.is_none() { first = Some((m.as_str().to_string(), dur)) }
        if want.len() > 3 && plain(tail).contains(&want) { return Some((m.as_str().to_string(), dur)) }
    }
    first
}

/// O videoId do proprio video pelo titulo, via busca do YouTube.
fn search_id(title: &str) -> Option<String> {
    let q = Uri::EscapeComponent(&HSTRING::from(title)).ok()?.to_string_lossy();
    let html = download(&format!("https://www.youtube.com/results?search_query={q}")).ok()?;
    let html = String::from_utf8_lossy(&html);
    let (id, _) = video_info(&html, title)?;
    Some(id)
}

/// Pagina do proprio video: "durationSeconds" da a duracao exata; a miniatura do video.
fn page_detail(id: &str, title: &str, size: u32) -> Result<(cover::Pic, Option<u64>)> {
    let html = download(&format!("https://www.youtube.com/watch?v={id}"))?;
    let html = String::from_utf8_lossy(&html).to_string();
    let dur = seconds_attr(&html).or_else(|| video_info(&html, title).and_then(|x| x.1));
    let img = download(&format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))?;
    Ok((cover::Pic::decode(&img, size)?, dur))
}

/// "durationSeconds":123 da pagina do video.
fn seconds_attr(html: &str) -> Option<u64> {
    let re = Regex::new(r#""durationSeconds":(\d{1,6})"#).ok()?;
    let n: u64 = re.captures(html)?.get(1)?.as_str().parse().ok()?;
    (n > 0).then_some(n)
}

/// "3:24" ou "1:02:03" dentro do lengthText de um resultado; null quando nao aparece (ao vivo etc.).
fn length_secs(tail: &str) -> Option<u64> {
    let re = Regex::new(r#""lengthText":\{.{0,400}?"simpleText":"(\d{1,2}:\d{2}(?::\d{2})?)""#).ok()?;
    let text = re.captures(tail)?.get(1)?.as_str();
    let p: Vec<u64> = text.split(':').filter_map(|p| p.parse().ok()).collect();
    if p.len() < 2 || p.len() > 3 { return None }
    let secs = if p.len() == 3 { p[0] * 3600 + p[1] * 60 + p[2] } else { p[0] * 60 + p[1] };
    (secs > 0).then_some(secs)
}

/// Titulo da aba do YouTube numa janela visivel de navegador: (titulo, processo). Null se nao achar.
unsafe fn window_youtube() -> Option<(String, String)> {
    use windows::Win32::{
        Foundation::LPARAM,
        System::Threading::{OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, GetWindowTextW, IsWindowVisible},
    };
    use windows::core::{BOOL, PWSTR};
    struct Look { key: Vec<String>, best: Option<(String, String)> }
    unsafe extern "system" fn each(h: windows::Win32::Foundation::HWND, l: LPARAM) -> BOOL {
        unsafe {
            let look = &mut *(l.0 as *mut Look);
            if !IsWindowVisible(h).as_bool() { return true.into() }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true.into() };
            let mut name = [0u16; 260];
            let mut len = name.len() as u32;
            let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), PWSTR(name.as_mut_ptr()), &mut len).is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(proc);
            if !ok { return true.into() }
            let proc = String::from_utf16_lossy(&name[..len as usize]).rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase();
            if !look.key.iter().any(|b| proc.contains(b)) { return true.into() }
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(h, &mut buf).max(0) as usize;
            let title = String::from_utf16_lossy(&buf[..n]);
            if let Some(raw) = [" - YouTube - Google Chrome", " - YouTube - Mozilla Firefox", " - YouTube"]
                .iter().filter_map(|s| title.strip_suffix(*s)).next()
                && !raw.trim().is_empty() {
                look.best = Some((raw.to_string(), proc.trim_end_matches(".exe").to_string()));
                return false.into(); // para na primeira aba do YouTube
            }
            true.into()
        }
    }
    let mut look = Look { key: settings::browsers().unwrap_or_else(|| BROWSERS.iter().map(|s| s.to_string()).collect()), best: None };
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut look as *mut _ as isize)) };
    look.best
}

/// Alguma janela visivel de algum navegador aberto? Enquanto houver, a pilula nao some.
unsafe fn browser_open(browsers: &[String]) -> bool {
    use windows::Win32::{
        Foundation::LPARAM,
        System::Threading::{OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };
    use windows::core::{BOOL, PWSTR};
    struct Look { key: Vec<String>, found: bool }
    unsafe extern "system" fn each(h: windows::Win32::Foundation::HWND, l: LPARAM) -> BOOL {
        unsafe {
            let look = &mut *(l.0 as *mut Look);
            if !IsWindowVisible(h).as_bool() { return true.into() }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true.into() };
            let mut name = [0u16; 260];
            let mut len = name.len() as u32;
            let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), PWSTR(name.as_mut_ptr()), &mut len).is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(proc);
            if !ok { return true.into() }
            let exe = String::from_utf16_lossy(&name[..len as usize]).to_lowercase();
            if look.key.iter().any(|b| exe.contains(&b.to_lowercase())) { look.found = true; return false.into() }
            true.into()
        }
    }
    let mut look = Look { key: browsers.to_vec(), found: false };
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut look as *mut _ as isize)) };
    look.found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "rede: precisa de internet; roda com -- --ignored"]
    fn download_search_page() {
        let b = download("https://www.youtube.com/results?search_query=Me+at+the+zoo").expect("search page");
        assert!(b.len() > 50_000, "so {} bytes", b.len());
        assert!(String::from_utf8_lossy(&b).contains("videoId"));
    }
    #[test]
    #[ignore = "rede: precisa de internet; roda com -- --ignored"]
    fn download_thumb_jpeg() {
        let b = download("https://i.ytimg.com/vi/jNQXAC9IVRw/mqdefault.jpg").expect("thumb");
        assert!(b.len() > 3_000, "so {} bytes", b.len());
        assert_eq!(&b[..2], &[0xFF, 0xD8]);
    }
    #[test]
    fn title_clean() {
        assert_eq!(clean("(29) rivoices - soulless (Slowed) | angelcore edit"), "rivoices - soulless (Slowed) | angelcore edit");
        assert_eq!(clean("9+ Foo"), "Foo");
        assert_eq!(clean("Normal Title"), "Normal Title");
        assert_eq!(clean("(29)"), "");
    }
    #[test]
    fn picks_video() {
        let hit = r#"{"k":"videoId":"dQw4w9WgXcQ","j":"\"title\":{\"runs\":[{\"text\":\"Navjaxx - She Heals Everything\"}"#;
        assert_eq!(video_info(hit, "Navjaxx - She Heals Everything").map(|x| x.0).as_deref(), Some("dQw4w9WgXcQ"));
        let miss = r#"{"k":"videoId":"aaaaaaaaaaa","j":"outra coisa"}"#;
        assert_eq!(video_info(miss, "Navjaxx - She Heals Everything").map(|x| x.0).as_deref(), Some("aaaaaaaaaaa"));
        assert_eq!(video_info("sem nada", "x").map(|x| x.0), None::<String>);
    }
    #[test]
    fn length() {
        assert_eq!(length_secs(r#""lengthText":{"accessibility":{"x":1},"simpleText":"3:24"}"#), Some(204));
        assert_eq!(length_secs(r#""lengthText":{"accessibility":{"x":1},"simpleText":"1:02:03"}"#), Some(3723));
        assert_eq!(length_secs(r#""viewCountText":{"simpleText":"12,345 views"}"#), None);
        assert_eq!(length_secs("nada"), None);
    }
    #[test]
    fn watch_seconds() {
        assert_eq!(seconds_attr(r#""videoDetails":{"videoId":"x"},"durationSeconds":212,"x":1"#), Some(212));
        assert_eq!(seconds_attr("nada"), None);
    }
}
