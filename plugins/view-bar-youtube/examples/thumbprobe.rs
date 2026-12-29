//! Diagnostic: download a YouTube thumbnail via raw WinINet FFI (same code as media.rs::download).
//! Not shipped; local debugging only.
use windows::core::*;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36";

type HNet = *mut core::ffi::c_void;
#[link(name = "wininet")]
unsafe extern "system" {
    fn InternetOpenW(agent: *const u16, kind: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> HNet;
    fn InternetOpenUrlW(session: HNet, url: *const u16, headers: *const u16, hlen: u32, flags: u32, ctx: usize) -> HNet;
    fn InternetReadFile(file: HNet, buf: *mut u8, len: u32, got: *mut u32) -> i32;
    fn InternetCloseHandle(h: HNet) -> i32;
}

fn download(url: &str) -> Result<Vec<u8>> {
    const RELOAD: u32 = 0x8000_0000; // INTERNET_FLAG_RELOAD
    const NOCACHE: u32 = 0x0100_0000; // INTERNET_FLAG_NO_CACHE_WRITE
    unsafe {
        let session = InternetOpenW(HSTRING::from(UA).as_ptr(), 0, core::ptr::null(), core::ptr::null(), 0);
        if session.is_null() { return Err(windows::Win32::Foundation::GetLastError().into()) }
        let headers = HSTRING::from(format!("User-Agent: {UA}\r\n"));
        let file = InternetOpenUrlW(session, HSTRING::from(url).as_ptr(), headers.as_ptr(), 0, RELOAD | NOCACHE, 0);
        if file.is_null() { let _ = InternetCloseHandle(session); return Err(windows::Win32::Foundation::GetLastError().into()) }
        let mut out = Vec::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let mut got = 0u32;
            let ok = InternetReadFile(file, buf.as_mut_ptr(), buf.len() as u32, &mut got) != 0;
            out.extend_from_slice(&buf[..got as usize]);
            if !ok || got == 0 { break }
        }
        let _ = InternetCloseHandle(file);
        let _ = InternetCloseHandle(session);
        Ok(out)
    }
}

fn main() {
    let url = std::env::args().nth(1).unwrap_or("https://i.ytimg.com/vi/jNQXAC9IVRw/mqdefault.jpg".into());
    match download(&url) {
        Ok(bytes) => {
            let jpg = bytes.len() > 3 && bytes[0] == 0xFF && bytes[1] == 0xD8;
            println!("OK downloaded {} bytes, jpeg={jpg}", bytes.len());
        }
        Err(e) => println!("FAIL {e:?}"),
    }
}