//! Notices when a call starts so Utter can offer to take notes.
//!
//! Two permission-free signals:
//! - Zoom runs a helper process called `CptHost` only while you're in a meeting.
//! - On Windows, the privacy settings record which apps are using the
//!   microphone right now. If Teams, Slack, Discord, Webex or a web browser
//!   (Google Meet and friends) holds the mic, a call is very likely going on.

use std::process::Command;

/// A short name for the call app if a call seems to be in progress, used as
/// "You're on a {name} call": "Zoom", "Teams", "browser", …
pub fn active_call() -> Option<&'static str> {
    if zoom_in_meeting() {
        return Some("Zoom");
    }
    mic_in_use_by_call_app()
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
    hidden("tasklist", &["/FI", "IMAGENAME eq CptHost.exe", "/NH"])
        .map(|out| out.to_lowercase().contains("cpthost.exe"))
        .unwrap_or(false)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn zoom_in_meeting() -> bool {
    let _ = Command::new("true");
    false
}

/// Runs a console tool without flashing a window and returns its stdout.
#[cfg(target_os = "windows")]
fn hidden(program: &str, args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(target_os = "windows")]
fn mic_in_use_by_call_app() -> Option<&'static str> {
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let out = hidden("reg", &["query", KEY, "/s", "/v", "LastUsedTimeStop"])?;
    apps_using_mic(&out).into_iter().find_map(call_app)
}

#[cfg(not(target_os = "windows"))]
fn mic_in_use_by_call_app() -> Option<&'static str> {
    None
}

/// Parses `reg query … /s /v LastUsedTimeStop` output and returns the keys
/// (one per app) whose stop time is 0, i.e. apps using the mic right now.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn apps_using_mic(reg_output: &str) -> Vec<String> {
    let mut current = "";
    let mut in_use = Vec::new();
    for line in reg_output.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("HKEY_") {
            current = trimmed;
        } else if trimmed.starts_with("LastUsedTimeStop") {
            let value = trimmed.split_whitespace().last().unwrap_or("");
            if (value == "0x0" || value == "0") && !current.is_empty() {
                in_use.push(current.to_lowercase());
            }
        }
    }
    in_use
}

/// Maps a registry key (an app path with `#` for `\`, or a Store package
/// name) to a call app, ignoring Utter itself and apps that aren't for calls.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn call_app(key: String) -> Option<&'static str> {
    let app = key.rsplit(['\\', '#']).next().unwrap_or(&key);
    if app.contains("utter") {
        return None;
    }
    const APPS: &[(&str, &str)] = &[
        ("msteams", "Teams"),
        ("teams.exe", "Teams"),
        ("zoom", "Zoom"),
        ("slack", "Slack"),
        ("discord", "Discord"),
        ("webex", "Webex"),
        ("chrome.exe", "browser"),
        ("msedge.exe", "browser"),
        ("firefox.exe", "browser"),
        ("brave.exe", "browser"),
        ("opera.exe", "browser"),
        ("arc.exe", "browser"),
        ("vivaldi.exe", "browser"),
    ];
    APPS.iter()
        .find(|(needle, _)| app.contains(*needle))
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\MSTeams_8wekyb3d8bbwe
    LastUsedTimeStop    REG_QWORD    0x1db3c2a8f0e4c10

HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged\C:#Program Files#Google#Chrome#Application#chrome.exe
    LastUsedTimeStop    REG_QWORD    0x0

HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged\D:#Apps#Utter#Utter.exe
    LastUsedTimeStop    REG_QWORD    0x0

End of search: 3 match(es) found.
";

    #[test]
    fn finds_apps_using_the_mic() {
        let using = apps_using_mic(SAMPLE);
        assert_eq!(using.len(), 2);
        assert!(using[0].ends_with("chrome.exe"));
    }

    #[test]
    fn maps_to_call_apps_and_skips_utter() {
        let found: Vec<_> = apps_using_mic(SAMPLE)
            .into_iter()
            .filter_map(call_app)
            .collect();
        assert_eq!(found, vec!["browser"]);
        assert_eq!(
            call_app("…\\microphone\\msteams_8wekyb3d8bbwe".into()),
            Some("Teams")
        );
        assert_eq!(call_app("c:#apps#notepad.exe".into()), None);
    }
}
