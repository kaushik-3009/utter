//! Notices when a call starts so Utter can offer to take notes.
//!
//! Zoom runs a helper process called `CptHost` only while you're in a meeting,
//! which makes it a reliable, permission-free signal. (Calendar integration
//! would cover Meet/Teams too: see the README's ideas list.)

use std::process::Command;

/// The name of the call app if a call seems to be in progress.
pub fn active_call() -> Option<&'static str> {
    if zoom_in_meeting() {
        return Some("Zoom");
    }
    None
}

#[cfg(target_os = "macos")]
fn zoom_in_meeting() -> bool {
    Command::new("pgrep")
        .args(["-x", "CptHost"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn zoom_in_meeting() -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq CptHost.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .to_lowercase()
                .contains("cpthost.exe")
        })
        .unwrap_or(false)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn zoom_in_meeting() -> bool {
    let _ = Command::new("true");
    false
}
