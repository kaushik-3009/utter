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
        enigo.key(letter_key('v'), Direction::Click)?;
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

/// Puts one phrase of a live dictation at the cursor: pasted (the reliable
/// way, which some apps such as Windows 11 Notepad need) or typed. `held` are
/// the shortcut's modifier keys, which you may still be holding: they're let
/// go first so the text isn't read as shortcuts, then pressed again if
/// `still_held` says the shortcut is still down. Returns whether they were.
/// The clipboard is left holding the phrase; see `clipboard_text`.
pub fn deliver_live(
    text: &str,
    paste: bool,
    held: &[Key],
    still_held: impl Fn() -> bool,
) -> Result<bool, String> {
    // Some apps (Windows 11 Notepad) read the clipboard a moment after
    // Ctrl+V: the next piece mustn't replace it before then. Waiting here,
    // only when pieces come close together, keeps it off the typing path.
    static LAST_PASTE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if paste {
        let last = LAST_PASTE.lock().ok().and_then(|l| *l);
        if let Some(wait) = last.and_then(|t| Duration::from_millis(250).checked_sub(t.elapsed())) {
            std::thread::sleep(wait);
        }
        set_clipboard(text)?;
        // Give the OS a moment to publish the new clipboard contents.
        std::thread::sleep(Duration::from_millis(30));
    }
    let mut enigo = Enigo::new(&enigo_settings(false))
        .map_err(|e| format!("Keyboard control unavailable ({e}). {}", permission_hint()))?;
    let was_down = release_modifiers(&mut enigo);
    let result = if paste {
        let modifier = if cfg!(target_os = "macos") {
            Key::Meta
        } else {
            Key::Control
        };
        let r = (|| {
            enigo.key(modifier, Direction::Press)?;
            enigo.key(letter_key('v'), Direction::Click)?;
            enigo.key(modifier, Direction::Release)
        })();
        if r.is_err() {
            let _ = enigo.key(modifier, Direction::Release);
        }
        r
    } else {
        let mut r = Ok(());
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 && r.is_ok() {
                r = enigo.key(Key::Return, Direction::Click);
            }
            let line = line.replace('\r', "");
            if !line.is_empty() && r.is_ok() {
                r = enigo.text(&line);
            }
        }
        r
    };
    // Press again only the shortcut keys you were really holding.
    let again: Vec<Key> = held
        .iter()
        .copied()
        .filter(|k| was_down.contains(k))
        .collect();
    let again = !again.is_empty() && still_held() && {
        for key in &again {
            let _ = enigo.key(*key, Direction::Press);
        }
        true
    };
    if paste && let Ok(mut last) = LAST_PASTE.lock() {
        *last = Some(std::time::Instant::now());
    }
    result.map_err(|e| format!("Couldn't put the text in ({e}). {}", permission_hint()))?;
    Ok(again)
}

/// Deletes the last `chars` characters before the cursor (Backspace), to
/// replace words typed early that turned out wrong. Like `deliver_live`, the
/// shortcut's modifiers are let go first and pressed again if still held, so
/// Backspace isn't read as ⌘⌫ (delete line).
pub fn erase_live(
    chars: usize,
    held: &[Key],
    still_held: impl Fn() -> bool,
) -> Result<bool, String> {
    if chars == 0 {
        return Ok(false);
    }
    let mut enigo = Enigo::new(&enigo_settings(false))
        .map_err(|e| format!("Keyboard control unavailable ({e}). {}", permission_hint()))?;
    let was_down = release_modifiers(&mut enigo);
    let mut result = Ok(());
    for _ in 0..chars {
        result = enigo.key(Key::Backspace, Direction::Click);
        if result.is_err() {
            break;
        }
    }
    let again: Vec<Key> = held
        .iter()
        .copied()
        .filter(|k| was_down.contains(k))
        .collect();
    let again = !again.is_empty() && still_held() && {
        for key in &again {
            let _ = enigo.key(*key, Direction::Press);
        }
        true
    };
    result.map_err(|e| format!("Couldn't correct the text ({e}). {}", permission_hint()))?;
    Ok(again)
}

/// What's on the clipboard now (to put back after a live dictation).
pub fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// Lets go of keys `deliver_live` pressed again, once the shortcut is up.
pub fn release_keys(keys: &[Key]) {
    if let Ok(mut enigo) = new_enigo() {
        for key in keys.iter().filter(|k| is_down(**k)) {
            let _ = enigo.key(*key, Direction::Release);
        }
    }
}

/// The modifier keys in a shortcut like "Ctrl+Shift+Space".
pub fn hotkey_modifiers(hotkey: &str) -> Vec<Key> {
    let mut keys = Vec::new();
    for part in hotkey.split('+') {
        let key = match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Key::Control,
            "shift" => Key::Shift,
            "alt" | "option" | "opt" => Key::Alt,
            "super" | "win" | "meta" | "cmd" | "command" => Key::Meta,
            "cmdorctrl" | "commandorcontrol" => {
                if cfg!(target_os = "macos") {
                    Key::Meta
                } else {
                    Key::Control
                }
            }
            _ => continue,
        };
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// Releases Shift / Alt / the Windows or Command key in case they're still held
/// from the shortcut, so our Ctrl+V or Ctrl+C isn't read as a different combo.
///
/// Only keys that are actually down are let go: a stray Alt release counts as
/// tapping Alt, which turns on the menu keys in many Windows apps (Notepad's
/// "View" menu then eats the V of Ctrl+V). Returns the keys it let go.
fn release_modifiers(enigo: &mut Enigo) -> Vec<Key> {
    let down: Vec<Key> = [Key::Shift, Key::Alt, Key::Meta, Key::Control]
        .into_iter()
        .filter(|k| is_down(*k))
        .collect();
    if down.iter().any(|k| matches!(k, Key::Alt | Key::Meta)) {
        // A key in between stops Alt / Windows from opening a menu.
        #[cfg(target_os = "windows")]
        let _ = enigo.key(Key::Other(0xE8), Direction::Click);
    }
    for key in &down {
        let _ = enigo.key(*key, Direction::Release);
    }
    down
}

/// Whether a modifier key is held right now.
#[cfg(target_os = "windows")]
fn is_down(key: Key) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(vk: i32) -> i16;
    }
    let vks: &[i32] = match key {
        Key::Shift => &[0x10],
        Key::Control => &[0x11],
        Key::Alt => &[0x12],
        Key::Meta => &[0x5B, 0x5C],
        _ => return false,
    };
    vks.iter()
        .any(|vk| unsafe { GetAsyncKeyState(*vk) } as u16 & 0x8000 != 0)
}

/// Elsewhere we can't ask cheaply, so assume every modifier may be down.
#[cfg(not(target_os = "windows"))]
fn is_down(_: Key) -> bool {
    true
}

/// Marks our key presses so key remappers leave them alone. PowerToys
/// Keyboard Manager skips events whose extra info has the lowest bit set;
/// without it, a Ctrl→Alt swap turns our Ctrl+V into Alt+V (a menu key).
pub(crate) const EVENT_MARK: usize = 0x7574_7401;

/// The key for a letter in a shortcut like Ctrl+V. On macOS it's sent as the
/// fixed key code: looking a letter up by name asks the keyboard layout, which
/// macOS only allows from the main thread (it aborts the app otherwise), and
/// typing happens on a background thread.
fn letter_key(c: char) -> Key {
    #[cfg(target_os = "macos")]
    match c {
        'v' => return Key::Other(9), // kVK_ANSI_V
        'c' => return Key::Other(8), // kVK_ANSI_C
        _ => {}
    }
    Key::Unicode(c)
}

fn enigo_settings(release_keys_when_dropped: bool) -> EnigoSettings {
    EnigoSettings {
        windows_dw_extra_info: Some(EVENT_MARK),
        release_keys_when_dropped,
        ..EnigoSettings::default()
    }
}

fn new_enigo() -> Result<Enigo, String> {
    Enigo::new(&enigo_settings(true))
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

/// Plays a short sound without blocking (macOS system sounds, Windows chimes).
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
    #[cfg(target_os = "windows")]
    windows_sound::play(cue);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = cue;
    }
}

/// Soft two-note chimes, made once and played with the built-in `PlaySound`.
#[cfg(target_os = "windows")]
mod windows_sound {
    use super::Cue;
    use std::sync::OnceLock;

    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut core::ffi::c_void, flags: u32) -> i32;
    }

    pub fn play(cue: Cue) {
        static START: OnceLock<Vec<u8>> = OnceLock::new();
        static STOP: OnceLock<Vec<u8>> = OnceLock::new();
        static ERROR: OnceLock<Vec<u8>> = OnceLock::new();
        let wav = match cue {
            Cue::Start => START.get_or_init(|| chime(&[660.0, 880.0], 0.07)),
            Cue::Stop => STOP.get_or_init(|| chime(&[880.0, 660.0], 0.07)),
            Cue::Error => ERROR.get_or_init(|| chime(&[311.0, 233.0], 0.11)),
        };
        if wav.is_empty() {
            return;
        }
        // The buffers live for the whole run, so playing them asynchronously is safe.
        unsafe {
            PlaySoundW(
                wav.as_ptr().cast(),
                std::ptr::null_mut(),
                SND_ASYNC | SND_MEMORY | SND_NODEFAULT,
            );
        }
    }

    /// A few short, quiet sine notes with a gentle fade in and out.
    fn chime(notes: &[f32], secs_each: f32) -> Vec<u8> {
        let rate = crate::audio::TARGET_RATE as f32;
        let per_note = (rate * secs_each) as usize;
        let mut samples = Vec::with_capacity(per_note * notes.len());
        for &freq in notes {
            for i in 0..per_note {
                let t = i as f32 / rate;
                let pos = i as f32 / per_note as f32;
                let envelope = (pos * 12.0).min(1.0) * (1.0 - pos).powf(1.5);
                samples.push((t * freq * std::f32::consts::TAU).sin() * 0.18 * envelope);
            }
        }
        crate::audio::to_wav_bytes(&samples).unwrap_or_default()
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
    let _ = enigo.key(letter_key('c'), Direction::Click);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_modifiers() {
        assert_eq!(
            hotkey_modifiers("Ctrl+Shift+Space"),
            vec![Key::Control, Key::Shift]
        );
        assert_eq!(hotkey_modifiers("Alt+Space"), vec![Key::Alt]);
    }

    /// Types into whatever window is in front after 2.5 s, with Ctrl+Shift
    /// held the way hold-to-talk leaves them. Run with UTTER_TYPE_PROBE=1
    ///   cargo test --no-default-features type_live_probe -- --ignored
    #[test]
    #[ignore]
    fn type_live_probe() {
        if std::env::var("UTTER_TYPE_PROBE").is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2500));
        let held = [Key::Control, Key::Shift];
        let mut enigo = Enigo::new(&enigo_settings(false)).unwrap();
        for k in held {
            enigo.key(k, Direction::Press).unwrap();
        }
        let paste = std::env::var("UTTER_TYPE_PROBE").as_deref() == Ok("paste");
        let again = deliver_live("Hello, world.", paste, &held, || true).unwrap();
        assert!(again);
        let again = deliver_live(" Second phrase\nnew line", paste, &held, || false).unwrap();
        assert!(!again);
        release_keys(&held);
    }
}
