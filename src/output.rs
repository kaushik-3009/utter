//! Getting text into whatever app you were using, plus little sound cues.

use crate::config::OutputMode;
use enigo::{Direction, Enigo, Key, Keyboard, Settings as EnigoSettings};
use std::time::Duration;

pub fn deliver(text: &str, mode: OutputMode, restore_clipboard: bool) -> Result<(), String> {
    if text.trim().is_empty() {
        return Ok(());
    }
    match mode {
        OutputMode::CopyOnly => set_clipboard(text),
        OutputMode::Type => {
            let mut enigo = new_enigo()?;
            enigo
                .text(text)
                .map_err(|e| format!("Couldn't type the text: {e}"))
        }
        OutputMode::Paste => paste(text, restore_clipboard),
    }
}

pub fn set_clipboard(text: &str) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("Clipboard unavailable: {e}"))?;
    cb.set_text(text.to_string())
        .map_err(|e| format!("Couldn't copy: {e}"))
}

fn paste(text: &str, restore_clipboard: bool) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("Clipboard unavailable: {e}"))?;
    let previous = if restore_clipboard {
        cb.get_text().ok()
    } else {
        None
    };
    cb.set_text(text.to_string())
        .map_err(|e| format!("Couldn't copy: {e}"))?;
    // Give the OS a moment to publish the new clipboard contents.
    std::thread::sleep(Duration::from_millis(60));

    let mut enigo = new_enigo()?;
    release_modifiers(&mut enigo);
    let modifier = if cfg!(target_os = "macos") {
        Key::Meta
    } else {
        Key::Control
    };
    let result = (|| {
        enigo.key(modifier, Direction::Press)?;
        enigo.key(Key::Unicode('v'), Direction::Click)?;
        enigo.key(modifier, Direction::Release)
    })();
    if let Err(e) = result {
        let _ = enigo.key(modifier, Direction::Release);
        return Err(format!(
            "Couldn't paste ({e}). The text is on your clipboard. {}",
            permission_hint()
        ));
    }

    if let Some(prev) = previous {
        // Wait until the target app has read the clipboard before putting the old content back.
        std::thread::sleep(Duration::from_millis(400));
        let _ = cb.set_text(prev);
    }
    Ok(())
}

/// Releases Shift / Alt / the Windows or Command key in case they're still held
/// from the shortcut, so our Ctrl+V or Ctrl+C isn't read as a different combo.
fn release_modifiers(enigo: &mut Enigo) {
    for key in [Key::Shift, Key::Alt, Key::Meta, Key::Control] {
        let _ = enigo.key(key, Direction::Release);
    }
}

fn new_enigo() -> Result<Enigo, String> {
    Enigo::new(&EnigoSettings::default())
        .map_err(|e| format!("Keyboard control unavailable ({e}). {}", permission_hint()))
}

fn permission_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "On macOS, allow Utter (or your terminal, while developing) in System Settings → Privacy & Security → Accessibility."
    } else {
        ""
    }
}

// ---------------------------------------------------------------------------
// Sounds
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub enum Cue {
    Start,
    Stop,
    Error,
}

/// Plays a short system sound without blocking. (macOS only for now.)
pub fn play(cue: Cue) {
    #[cfg(target_os = "macos")]
    {
        let file = match cue {
            Cue::Start => "/System/Library/Sounds/Tink.aiff",
            Cue::Stop => "/System/Library/Sounds/Pop.aiff",
            Cue::Error => "/System/Library/Sounds/Basso.aiff",
        };
        let _ = std::process::Command::new("afplay")
            .args(["-v", "0.4", file])
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cue;
    }
}

// ---------------------------------------------------------------------------
// Selected text (for voice commands)
// ---------------------------------------------------------------------------

/// Copies whatever is selected in the frontmost app and returns it, leaving
/// the clipboard as it was. `None` if nothing is selected.
pub fn grab_selection() -> Option<String> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let previous = cb.get_text().ok();
    // A marker tells us whether the copy actually produced anything.
    let marker = format!("utter-marker-{}", std::process::id());
    cb.set_text(marker.clone()).ok()?;
    std::thread::sleep(Duration::from_millis(40));

    let mut enigo = new_enigo().ok()?;
    release_modifiers(&mut enigo);
    let modifier = if cfg!(target_os = "macos") {
        Key::Meta
    } else {
        Key::Control
    };
    let _ = enigo.key(modifier, Direction::Press);
    let _ = enigo.key(Key::Unicode('c'), Direction::Click);
    let _ = enigo.key(modifier, Direction::Release);
    std::thread::sleep(Duration::from_millis(180));

    let copied = cb.get_text().ok();
    match previous {
        Some(p) => {
            let _ = cb.set_text(p);
        }
        None => {
            let _ = cb.clear();
        }
    }
    copied.filter(|c| *c != marker && !c.trim().is_empty())
}

// ---------------------------------------------------------------------------
// System notifications + error log
// ---------------------------------------------------------------------------

/// A native notification (macOS). Elsewhere the in-app toast is enough.
pub fn notify(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            esc(body),
            esc(title)
        );
        let _ = std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (title, body);
    }
}

/// Appends a line to `utter.log` in the data folder: handy when reporting bugs.
pub fn log_error(msg: &str) {
    use std::io::Write as _;
    let path = crate::config::data_dir().join("utter.log");
    // Keep the log small.
    if std::fs::metadata(&path)
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(
            f,
            "{} {msg}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        );
    }
}

/// Prints a warning and keeps it in `utter.log`, since release builds on
/// Windows have no console to print to.
pub fn warn(msg: String) {
    eprintln!("{msg}");
    log_error(&msg);
}
