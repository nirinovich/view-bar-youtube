//! O que esta tocando, lido uma vez so para todas as barras, em uma tarefa separada.
//! O Windows avisa quando algo muda; sem aviso, nada roda.
use crate::{cover, settings, theme::Rgb};
use std::{sync::{Arc, Mutex, OnceLock, mpsc::*}, time::{Duration, Instant}};
use windows::Win32::{Foundation::{HWND, LPARAM}, UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible}};
use regex_lite::Regex;
use windows::{
    Foundation::{TypedEventHandler, Uri}, Media::{Control::*, MediaPlaybackAutoRepeatMode as Repeating},
    Storage::Streams::DataReader, Win32::System::{Com::*, SystemInformation::GetSystemTimeAsFileTime}, core::*,
};
use GlobalSystemMediaTransportControlsSession as Session;
use GlobalSystemMediaTransportControlsSessionManager as Manager;
use GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Repeat { #[default] Off, All, One }

/// Retrato do momento, trocado inteiro a cada mudanca.
#[derive(Clone, Default)]
pub struct Snap {
    pub id: Option<String>,
    pub playing: bool,
    pub last_play: Option<Instant>,
    pub title: String, pub artist: String, pub album: String,
    pub cover: Option<Arc<cover::Pic>>,
    pub color: Option<Rgb>,
    pub track: u32, // muda com a musica ou a capa
    position: i64, pub end: i64, at: i64, rate: f64,
    pub shuffle: bool, pub repeat: Repeat,
    pub can_shuffle: bool, pub can_repeat: bool, pub can_prev: bool, pub can_next: bool, can_seek: bool,
}

impl Snap {
    pub fn source(&self) -> bool { self.id.as_deref().is_none_or(is_browser) }

    /// 0 a 1: quanto da musica ja tocou agora; 0 quando nao ha duracao (ao vivo).
    pub fn part(&self) -> f64 {
        if self.end <= 0 { return 0.0 }
        let run = if self.playing { (now() - self.at) as f64 * self.rate } else { 0.0 };
        ((self.position as f64 + run) / self.end as f64).clamp(0.0, 1.0)
    }

    /// Nome do processo do player atual, para o volume e para trazer a janela; None se nao der para saber.
    pub fn process(&self) -> Option<String> {
        let id = self.id.as_deref()?;
        let low = id.to_lowercase();
        for (key, name) in [("opera", "opera"), ("chrome", "chrome"), ("edge", "msedge"), ("brave", "brave"), ("firefox", "firefox"), ("308046b0af4a39cb", "firefox"), ("vivaldi", "vivaldi"), ("zunemusic", "Microsoft.Media.Player")] {
            if low.contains(key) { return Some(name.into()) }
        }
        low.ends_with(".exe").then(|| id[..id.len() - 4].rsplit(['\\', '/']).next().unwrap().to_string())
    }
}

pub enum Do { Toggle, Prev, Next, Shuffle, Repeat, Seek(f64), Again }
enum Msg { State, Track, List, Do(Do) }

static NOW: Mutex<Option<Arc<Snap>>> = Mutex::new(None);
static SEND: OnceLock<Sender<Msg>> = OnceLock::new();

pub fn snap() -> Arc<Snap> { NOW.lock().unwrap().clone().unwrap_or_default() }
pub fn send(d: Do) { if let Some(s) = SEND.get() { let _ = s.send(Msg::Do(d)); } }

/// Os testes nunca mexem nos players de verdade.
pub fn testing() -> bool { std::env::var_os("VIEWBAR_TESTE").is_some() }
/// Chaves do id da sessao de cada navegador; a lista pode ser trocada em settings.ini (chave "navegadores", separada por virgula).
const BROWSERS: &[&str] = &["chrome", "msedge", "edge", "brave", "opera", "firefox", "308046b0af4a39cb", "vivaldi"];
fn is_browser(id: &str) -> bool { let low = id.to_lowercase(); settings::browsers().unwrap_or_else(|| BROWSERS.iter().map(|s| s.to_string()).collect()).iter().any(|b| low.contains(b)) }
fn ours(id: &str) -> bool { if testing() { id == "SourceTest.exe" || id == "OtherTest.exe" } else { settings::others() && is_browser(id) } }

fn now() -> i64 { let f = unsafe { GetSystemTimeAsFileTime() }; ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64 }

/// O pid de um processo pelo nome, quando ja esta rodando.
/// Comandos do player do YouTube pela árvore de acessibilidade do Chrome (CMD abaixo).
/// Volta o estado ANTES do clique: true = tocando.
const CMD_TOGGLE: u8 = 0; const CMD_NEXT: u8 = 1; const CMD_PREV: u8 = 2; const CMD_READ: u8 = 3;
fn player_control(cmd: u8, browsers: &[String]) -> Option<bool> {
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

/// Espera a resposta por ate 3 s: um player que fechou pode nunca responder.
macro_rules! wait {
    ($op:expr) => {{
        let op = $op?;
        let from = Instant::now();
        while op.Status()? == windows::Foundation::AsyncStatus::Started {
            if from.elapsed() > Duration::from_secs(3) { let _ = op.Cancel(); return Err(Error::empty()) }
            std::thread::sleep(Duration::from_millis(3));
        }
        op.GetResults()
    }};
}

struct Reader { manager: Manager, all: Vec<(Session, String, [i64; 3])>, id: Option<String>, owner: Option<String>, name: String, read: bool, list: bool, seek: i64, again: Option<Instant>, snap: Snap, size: u32 }

/// changed(true) quando a musica ou a capa mudou.
pub fn start(cover_size: u32, changed: impl Fn(bool) + Send + Sync + 'static) {
    let (tx, rx) = channel();
    let _ = SEND.set(tx.clone());
    std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let manager = {
            let from = Instant::now();
            loop {
                match request() {
                    Ok(m) => break Some(m),
                    // Windows sem media control (LTSC sem a classe SMTC): tenta por 10 s e desiste
                    Err(_) if from.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_secs(3)),
                    Err(e) => { crate::log(&format!("smtc: {:?}", e.code())); break None }
                }
            }
        };
        let Some(manager) = manager else { fallback(rx, cover_size, changed); return };
        let t = tx.clone();
        let _ = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Msg::List); Ok(()) }));
        let mut r = Reader { manager, all: vec![], id: None, owner: None, name: String::new(), read: true, list: true, seek: 0, again: None, snap: Snap::default(), size: cover_size };
        loop {
            let track = r.refresh(&tx);
            *NOW.lock().unwrap() = Some(Arc::new(r.snap.clone()));
            changed(track);
            // sem aviso, confere a cada 5 s, caso um aviso se perca; a capa chega depois do titulo
            let wait = r.again.map_or(Duration::from_secs(5), |a| a.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(wait) {
                Ok(m) => {
                    r.take(m);
                    let until = Instant::now() + Duration::from_millis(60); // junta avisos seguidos
                    while let Ok(m) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) { r.take(m) }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
            if r.again.is_some_and(|a| a <= Instant::now()) { r.again = None; r.read = true }
        }
    }).expect("media");
}

fn request() -> Result<Manager> { wait!(Manager::RequestAsync()) }

/// Sem SMTC o Windows nao avisa nada: le o titulo da aba do YouTube na janela do navegador,
/// a duracao sai da pagina do proprio video (durationSeconds) e o play/pause, do botao
/// da acessibilidade do Chrome. Trocar de aba sem trocar de video nao limpa a barra.
fn fallback(rx: Receiver<Msg>, size: u32, changed: impl Fn(bool) + Send + Sync + 'static) {
    let changed = Arc::new(changed);
    let browsers = settings::browsers().unwrap_or_else(|| BROWSERS.iter().map(|s| s.to_string()).collect());
    let mut shown: Option<String> = None;
    let mut miss = 0u32;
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
                },
                Msg::Do(Do::Next) if shown.is_some() => { let _ = player_control(CMD_NEXT, &browsers); },
                Msg::Do(Do::Prev) if shown.is_some() => { let _ = player_control(CMD_PREV, &browsers); },
                _ => {}
            }
            due = false;
        }
        if due {
            let found = unsafe { window_youtube() };
            match found {
                Some(_) => miss = 0,
                // trocar de aba muda o titulo da janela por um instante: o ultimo conhecido vale por ~3 s, para a barra nao piscar
                None if miss < 6 => miss += 1,
                None => {
                    miss = 0;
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
        // tocando ou em pausa: o botao do Chrome responde, a cada 2 s; o relogio anda entre as polls
        if shown.is_some() && poll.elapsed() > Duration::from_secs(2) {
            poll = Instant::now();
            if let Some(live) = player_control(CMD_READ, &browsers) {
                if live != playing {
                    if playing { pos += (now() - at).max(0); }
                    playing = live;
                    at = now();
                }
                let mut n: Snap = (*snap()).clone();
                n.playing = playing;
                if end > 0 {
                    n.end = end;
                    n.position = pos.min(end);
                    n.at = now();
                }
                *NOW.lock().unwrap() = Some(Arc::new(n));
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Tira "(29)" ou "3+" do comeco do titulo: e o aviso de notificacoes do YouTube, nao faz parte do nome.
fn clean(raw: &str) -> String {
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

impl Reader {
    fn take(&mut self, m: Msg) {
        match m {
            Msg::State => {}
            Msg::Track => self.read = true,
            Msg::List => { self.read = true; self.list = true }
            Msg::Do(d) => { let _ = self.act(d); }
        }
    }

    fn session(&self) -> Option<Session> { let id = self.id.as_ref()?; self.all.iter().find(|s| &s.1 == id).map(|s| s.0.clone()) }

    fn act(&mut self, d: Do) -> Result<()> {
        let Some(s) = self.session() else { return Ok(()) };
        match d {
            Do::Again => return Ok(()),
            Do::Toggle => wait!(s.TryTogglePlayPauseAsync()),
            Do::Prev => wait!(s.TrySkipPreviousAsync()),
            Do::Next => wait!(s.TrySkipNextAsync()),
            Do::Shuffle => wait!(s.TryChangeShuffleActiveAsync(!self.snap.shuffle)),
            Do::Repeat => wait!(s.TryChangeAutoRepeatModeAsync(match self.snap.repeat { Repeat::Off => Repeating::List, Repeat::All => Repeating::Track, Repeat::One => Repeating::None })),
            Do::Seek(part) => {
                if self.snap.end <= 0 || !self.snap.can_seek { return Ok(()) }
                let to = (self.snap.end as f64 * part.clamp(0.0, 1.0)) as i64;
                let ok = wait!(s.TryChangePlaybackPositionAsync(to));
                if ok == Ok(true) { (self.snap.position, self.snap.at, self.seek) = (to, now(), now()) }
                ok
            }
        }.map(|_| ())
    }

    fn watch(&mut self, tx: &Sender<Msg>) -> Result<()> {
        for (s, _, t) in self.all.drain(..) {
            let _ = s.RemovePlaybackInfoChanged(t[0]);
            let _ = s.RemoveTimelinePropertiesChanged(t[1]);
            let _ = s.RemoveMediaPropertiesChanged(t[2]);
        }
        for s in self.manager.GetSessions()? {
            let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
            let Ok(id) = s.SourceAppUserModelId() else { continue };
            let t = [
                s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| { let _ = a.send(Msg::State); Ok(()) })).unwrap_or_default(),
                s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = b.send(Msg::State); Ok(()) })).unwrap_or_default(),
                s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = c.send(Msg::Track); Ok(()) })).unwrap_or_default(),
            ];
            self.all.push((s, id.to_string_lossy(), t));
        }
        Ok(())
    }

    fn refresh(&mut self, tx: &Sender<Msg>) -> bool {
        self.read_state(tx).unwrap_or_else(|_| {
            // o player fechou no meio da leitura
            self.id = None;
            self.list = true;
            (self.snap.id, self.snap.playing) = (None, false);
            false
        })
    }

    fn read_state(&mut self, tx: &Sender<Msg>) -> Result<bool> {
        let ids: Vec<String> = self.manager.GetSessions()?.into_iter().filter_map(|s| s.SourceAppUserModelId().ok()).map(|s| s.to_string_lossy()).collect();
        if self.list || !ids.iter().eq(self.all.iter().map(|s| &s.1)) { self.watch(tx)?; self.list = false }

        // Navegador tocando; o que tocou por ultimo
        let live = |s: &Session| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == Status::Playing);
        let mine: Vec<_> = self.all.iter().filter(|s| ours(&s.1)).map(|s| (s.0.clone(), s.1.clone(), live(&s.0))).collect();
        let last = |s: &&(Session, String, bool)| Some(&s.1) == self.id.as_ref();
        let on = || mine.iter().filter(|s| s.2);
        let next = on().find(last).or(on().next()).or(mine.iter().find(last)).cloned();
        let id = next.as_ref().map(|s| s.1.clone());
        if id != self.id { (self.read, self.seek) = (true, 0) }
        let n = &mut self.snap;
        let mut track = false;
        // o titulo e a capa de um player nunca ficam no lugar dos de outro
        if id.is_some() && id != self.owner {
            self.owner = id.clone();
            self.name.clear();
            (n.title, n.artist, n.album, n.cover, n.color) = Default::default();
            track = true;
        }
        (self.id, n.id) = (id.clone(), id);
        let Some((s, _, _)) = next else { n.playing = false; return Ok(false) };
        let i = s.GetPlaybackInfo()?;
        n.playing = i.PlaybackStatus()? == Status::Playing;
        n.rate = i.PlaybackRate().and_then(|r| r.Value()).ok().filter(|r| *r > 0.0).unwrap_or(1.0);
        n.shuffle = i.IsShuffleActive().and_then(|r| r.Value()).unwrap_or(false);
        n.repeat = match i.AutoRepeatMode().and_then(|r| r.Value()) { Ok(Repeating::List) => Repeat::All, Ok(Repeating::Track) => Repeat::One, _ => Repeat::Off };
        let c = i.Controls()?;
        (n.can_shuffle, n.can_repeat, n.can_prev, n.can_next, n.can_seek) = (c.IsShuffleEnabled()?, c.IsRepeatEnabled()?, c.IsPreviousEnabled()?, c.IsNextEnabled()?, c.IsPlaybackPositionEnabled()?);
        if n.playing { n.last_play = Some(Instant::now()) }
        let t = s.GetTimelineProperties()?;
        let at = t.LastUpdatedTime()?.universal_time;
        // logo depois de avancar, a posicao antiga ainda pode chegar: ignora
        if at >= self.seek || now() - self.seek > 30_000_000 { (n.position, n.end, n.at) = (t.Position()?.duration, t.EndTime()?.duration, at) }
        if self.read {
            self.read = false;
            match self.read_track(&s) { Ok(t) => track |= t, Err(_) => self.read = true } // sem titulo agora: tenta de novo no proximo aviso
        }
        if track { self.snap.track += 1 }
        Ok(track)
    }

    fn read_track(&mut self, s: &Session) -> Result<bool> {
        let p = wait!(s.TryGetMediaPropertiesAsync())?;
        let raw = p.Title()?.to_string_lossy();
        // O navegador por no titulo o nome da aba: "Nome - YouTube"
        let title: String = [" - YouTube", " | YouTube", " - YouTube Music"]
            .iter().filter_map(|s| raw.strip_suffix(s))
            .next().map_or_else(|| raw.clone(), str::to_string);
        let title = clean(&title);
        let (title, artist) = (title, p.Artist()?.to_string_lossy());
        if title.is_empty() { return Ok(false) }
        let name = format!("{title}\n{artist}");
        if name != self.name { self.again = Some(Instant::now() + Duration::from_millis(1500)) }
        self.name = name;
        let pic = read_cover(&p, self.size).ok().map(Arc::new);
        let n = &mut self.snap;
        (n.title, n.artist, n.album) = (title, artist, p.AlbumTitle()?.to_string_lossy());
        n.color = pic.as_ref().and_then(|p| p.vivid());
        n.cover = pic;
        Ok(true)
    }
}

fn read_cover(p: &GlobalSystemMediaTransportControlsSessionMediaProperties, size: u32) -> Result<cover::Pic> {
    let s = wait!(p.Thumbnail()?.OpenReadAsync())?;
    let n = s.Size()?.min(32 << 20) as u32;
    let r = DataReader::CreateDataReader(&s)?;
    wait!(r.LoadAsync(n))?;
    let mut bytes = vec![0; r.UnconsumedBufferLength()? as usize];
    r.ReadBytes(&mut bytes)?;
    let _ = r.Close();
    let _ = s.Close();
    cover::Pic::decode(&bytes, size)
}

pub fn clock(t: i64) -> String {
    let s = t / 10_000_000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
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
