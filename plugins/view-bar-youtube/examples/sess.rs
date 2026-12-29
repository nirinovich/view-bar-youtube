//! Diagnostic: list SMTC sessions with playback status. Not shipped; local debugging only.
use windows::{
    Media::Control::*,
    Win32::System::Com::*,
    core::*,
};

fn main() {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        println!("CoInitializeEx hr={:?}", hr);
        let mgr = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
            Ok(op) => {
                let mut mgr = None;
                for _ in 0..100 {
                    match op.Status() {
                        Ok(windows::Foundation::AsyncStatus::Completed) => { mgr = op.GetResults().ok(); break }
                        Ok(windows::Foundation::AsyncStatus::Error) => { println!("RequestAsync error: {:?}", op.GetResults().err().map(|e| format!("{} hr={:#X}", e, e.code().0 as u32))); break }
                        Ok(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
                        Err(e) => { println!("RequestAsync status failed: {e:?}"); break }
                    }
                }
                mgr
            }
            Err(e) => { println!("RequestAsync create failed: {e:?}"); None }
        };
        let Some(mgr) = mgr else { return };
        for s in mgr.GetSessions().unwrap() {
            let id = s.SourceAppUserModelId().unwrap();
            let info = s.GetPlaybackInfo().ok();
            let status = info.as_ref().and_then(|i| i.PlaybackStatus().ok());
            let mut title = None;
            if let Ok(op) = s.TryGetMediaPropertiesAsync() {
                for _ in 0..100 {
                    match op.Status() {
                        Ok(windows::Foundation::AsyncStatus::Completed) => { title = op.GetResults().ok().map(|p| p.Title().unwrap().to_string_lossy().to_string()); break }
                        Ok(windows::Foundation::AsyncStatus::Error) => break,
                        Ok(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
                        Err(_) => break,
                    }
                }
            }
            println!("{} | status={status:?} | title={title:?}", id.to_string_lossy());
        }
    }
}