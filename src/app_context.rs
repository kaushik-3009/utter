//! Which app is in front? Used to pick a writing style per app
//! (Slack → casual, Mail → email, Terminal → verbatim, ...).
//!
//! Uses tools that ship with the OS, so there are no extra dependencies and no
//! extra permissions. It runs on a background thread while you're already
//! talking, so the ~50–300 ms it takes is never noticed.

use std::process::Command;

/// Name of the frontmost app, e.g. "Slack", "Mail", "Code". `None` if unknown
/// or if it's Utter itself (when you click the in-app button).
pub fn frontmost_app() -> Option<String> {
    let name = platform::frontmost()?;
    let name = name.trim().to_string();
    if name.is_empty() || name.eq_ignore_ascii_case("utter") {
        None
    } else {
        Some(name)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Command;

    pub fn frontmost() -> Option<String> {
        // `lsappinfo front` → "ASN:0x0-0x1d01d:"
        let asn = Command::new("lsappinfo").arg("front").output().ok()?;
        let asn = String::from_utf8_lossy(&asn.stdout).trim().to_string();
        if asn.is_empty() {
            return None;
        }
        // `lsappinfo info -only name ASN:…` → "LSDisplayName"="Slack"
        let info = Command::new("lsappinfo")
            .args(["info", "-only", "name", &asn])
            .output()
            .ok()?;
        parse_lsappinfo(&String::from_utf8_lossy(&info.stdout))
    }

    /// Older macOS prints `"LSDisplayName"="Slack"`; newer prints
    /// `"Slack" ASN:0x0-0x1d01d: (in front)` followed by details.
    pub fn parse_lsappinfo(out: &str) -> Option<String> {
        let start = match out.find("=\"") {
            Some(i) => i + 2,
            None => out.find('"')? + 1,
        };
        let end = out[start..].find('"')? + start;
        Some(out[start..end].to_string())
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::Command;
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub fn frontmost() -> Option<String> {
        let script = r#"
Add-Type @"
using System; using System.Runtime.InteropServices;
public class UtterFg {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(IntPtr h, out int p);
}
"@
$p = 0
[void][UtterFg]::GetWindowThreadProcessId([UtterFg]::GetForegroundWindow(), [ref]$p)
(Get-Process -Id $p).ProcessName
"#;
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub fn frontmost() -> Option<String> {
        None
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn parses_lsappinfo_output() {
        assert_eq!(
            super::platform::parse_lsappinfo("\"LSDisplayName\"=\"Slack\"\n"),
            Some("Slack".to_string())
        );
        assert_eq!(
            super::platform::parse_lsappinfo(
                "\"TextEdit\" ASN:0x0-0x9e09e0: (in front) \n    bundleID=[ NULL ] \n"
            ),
            Some("TextEdit".to_string())
        );
    }
}
