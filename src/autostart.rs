//! "Launch at login".
//!
//! macOS: a LaunchAgent plist in ~/Library/LaunchAgents.
//! Windows: a value under HKCU\Software\Microsoft\Windows\CurrentVersion\Run.
//! Both are per-user and need no admin rights.

/// Turns launch-at-login on or off for the currently running executable.
pub fn set(enabled: bool) -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("Couldn't find Utter's own path: {e}"))?;
    platform::set(enabled, &exe)
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::Path;

    const LABEL: &str = "app.utter";

    fn plist_path() -> Result<std::path::PathBuf, String> {
        let home = dirs::home_dir().ok_or("Couldn't find your home folder.")?;
        Ok(home
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist")))
    }

    fn escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    pub fn set(enabled: bool, exe: &Path) -> Result<(), String> {
        let path = plist_path()?;
        if !enabled {
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        // Inside Utter.app, launch the bundle (so macOS permissions apply to the app).
        let exe_str = exe.to_string_lossy().to_string();
        let args = match exe_str.find(".app/Contents/MacOS/") {
            Some(i) => format!(
                "<string>/usr/bin/open</string>\n        <string>-a</string>\n        <string>{}</string>\n        <string>--args</string>",
                escape(&exe_str[..i + 4])
            ),
            None => format!("<string>{}</string>", escape(&exe_str)),
        };
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        {args}
        <string>--background</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
        );
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, plist).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;

    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub fn set(enabled: bool, exe: &Path) -> Result<(), String> {
        let mut cmd = Command::new("reg");
        if enabled {
            let value = format!("\"{}\" --background", exe.display());
            cmd.args([
                "add", KEY, "/v", "Utter", "/t", "REG_SZ", "/d", &value, "/f",
            ]);
        } else {
            cmd.args(["delete", KEY, "/v", "Utter", "/f"]);
        }
        let out = cmd
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        // Deleting a value that isn't there "fails"; that's fine.
        if out.status.success() || !enabled {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub fn set(_: bool, _: &std::path::Path) -> Result<(), String> {
        Err("Launch at login isn't supported on this system yet.".into())
    }
}
