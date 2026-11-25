//! One-key shortcuts you hold down, like Right Alt on its own (Windows) or
//! Right Command (macOS).
//!
//! The usual shortcut API needs a modifier *and* a key, so these use a
//! low-level keyboard hook instead. The key is hidden from other apps while it
//! works as a shortcut, so a lone Alt can't open menus.

use crate::engine::Cmd;
use crate::hotkey::Action;
use crossbeam_channel::Sender;

/// The Windows key code for a one-key shortcut name, like "RightAlt".
pub fn key_code(text: &str) -> Option<u32> {
    let name: String = text
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    Some(match name.as_str() {
        "rightalt" | "ralt" | "altgr" | "rightoption" | "ropt" | "rightopt" => 0xA5,
        "leftalt" | "lalt" => 0xA4,
        "rightctrl" | "rctrl" | "rightcontrol" => 0xA3,
        "leftctrl" | "lctrl" | "leftcontrol" => 0xA2,
        "rightshift" | "rshift" => 0xA1,
        "leftshift" | "lshift" => 0xA0,
        "rightwin" | "rwin" | "rightcmd" | "rcmd" | "rightcommand" | "rightmeta" => 0x5C,
        "capslock" => 0x14,
        "scrolllock" => 0x91,
        "pause" => 0x13,
        "insert" => 0x2D,
        "apps" | "menu" | "contextmenu" => 0x5D,
        _ => {
            // F13–F24: keys some keyboards and macro pads have spare.
            let n: u32 = name.strip_prefix('f')?.parse().ok()?;
            if (13..=24).contains(&n) {
                0x7C + (n - 13)
            } else {
                return None;
            }
        }
    })
}

/// How a one-key shortcut is shown: "RightAlt" → "Right Alt".
pub fn label(text: &str) -> Option<String> {
    let code = key_code(text)?;
    Some(
        match code {
            0xA5 if cfg!(target_os = "macos") => "Right ⌥",
            0xA4 if cfg!(target_os = "macos") => "Left ⌥",
            0xA3 if cfg!(target_os = "macos") => "Right ⌃",
            0xA2 if cfg!(target_os = "macos") => "Left ⌃",
            0xA1 if cfg!(target_os = "macos") => "Right ⇧",
            0xA0 if cfg!(target_os = "macos") => "Left ⇧",
            0x5C if cfg!(target_os = "macos") => "Right ⌘",
            0xA5 => "Right Alt",
            0xA4 => "Left Alt",
            0xA3 => "Right Ctrl",
            0xA2 => "Left Ctrl",
            0xA1 => "Right Shift",
            0xA0 => "Left Shift",
            0x5C => "Right Win",
            0x14 => "Caps Lock",
            0x91 => "Scroll Lock",
            0x13 => "Pause",
            0x2D => "Insert",
            0x5D => "Menu",
            _ => return Some(format!("F{}", code - 0x7C + 13)),
        }
        .to_string(),
    )
}

#[cfg(target_os = "windows")]
pub use imp::set;

#[cfg(target_os = "macos")]
pub use mac::set;

/// Elsewhere, one-key shortcuts aren't available yet.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn set(_: Action, _: Option<u32>, _: &Sender<Cmd>) -> Result<(), String> {
    Err("One-key shortcuts work on Windows only for now. Use a combination like Alt+Space.".into())
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use parking_lot::Mutex;
    use std::collections::{HashMap, HashSet};
    use std::sync::OnceLock;

    struct Hook {
        keys: Mutex<HashMap<u32, Action>>,
        held: Mutex<HashSet<u32>>,
        tx: Sender<Cmd>,
    }

    static HOOK: OnceLock<Hook> = OnceLock::new();

    #[repr(C)]
    struct KbdLlHook {
        vk_code: u32,
        scan_code: u32,
        flags: u32,
        time: u32,
        extra_info: usize,
    }

    #[repr(C)]
    struct Msg {
        hwnd: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
        private: u32,
    }

    const WH_KEYBOARD_LL: i32 = 13;
    const WM_KEYDOWN: usize = 0x100;
    const WM_SYSKEYDOWN: usize = 0x104;
    const WM_KEYUP: usize = 0x101;
    const WM_SYSKEYUP: usize = 0x105;

    type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowsHookExW(id: i32, f: HookProc, module: isize, thread: u32) -> isize;
        fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
        fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
    }

    /// Uses key `code` (None = no one-key shortcut) for `action`.
    pub fn set(action: Action, code: Option<u32>, tx: &Sender<Cmd>) -> Result<(), String> {
        if code.is_none() && HOOK.get().is_none() {
            return Ok(()); // nothing to turn off
        }
        let hook = HOOK.get_or_init(|| {
            start();
            Hook {
                keys: Mutex::new(HashMap::new()),
                held: Mutex::new(HashSet::new()),
                tx: tx.clone(),
            }
        });
        let mut keys = hook.keys.lock();
        if let Some(code) = code
            && let Some(other) = keys.get(&code).filter(|a| **a != action)
        {
            return Err(format!("That key is already used for “{}”.", other.label()));
        }
        keys.retain(|_, a| *a != action);
        if let Some(code) = code {
            keys.insert(code, action);
        }
        Ok(())
    }

    fn start() {
        std::thread::Builder::new()
            .name("utter-keyhook".into())
            .spawn(|| unsafe {
                let hook = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    on_key,
                    GetModuleHandleW(std::ptr::null()),
                    0,
                );
                if hook == 0 {
                    crate::output::warn(
                        "Couldn't watch the keyboard for one-key shortcuts.".into(),
                    );
                    return;
                }
                // The hook runs on this thread, which must keep pumping messages.
                let mut msg: Msg = std::mem::zeroed();
                while GetMessageW(&mut msg, 0, 0, 0) > 0 {}
            })
            .expect("couldn't start the keyboard hook thread");
    }

    unsafe extern "system" fn on_key(code: i32, wparam: usize, lparam: isize) -> isize {
        if code >= 0
            && let Some(hook) = HOOK.get()
        {
            let key = unsafe { &*(lparam as *const KbdLlHook) };
            // On layouts with AltGr (English (India), German…), Right Alt also
            // sends a hidden left Ctrl (scan code 0x21D). Hide that too, or it
            // reaches apps (and key remappers may turn it into Alt).
            if key.vk_code == 0xA2 && key.scan_code == 0x21D && hook.keys.lock().contains_key(&0xA5)
            {
                return 1;
            }
            // Our own key presses (pasting) pass straight through.
            if key.extra_info != crate::output::EVENT_MARK
                && let Some(action) = hook.keys.lock().get(&key.vk_code).copied()
            {
                let mut held = hook.held.lock();
                match wparam {
                    // Key repeat sends more downs: only the first counts.
                    WM_KEYDOWN | WM_SYSKEYDOWN if held.insert(key.vk_code) => {
                        let _ = hook.tx.send(Cmd::HotkeyDown(action));
                    }
                    WM_KEYUP | WM_SYSKEYUP if held.remove(&key.vk_code) => {
                        let _ = hook.tx.send(Cmd::HotkeyUp(action));
                    }
                    _ => {}
                }
                return 1; // keep the key from other apps
            }
        }
        unsafe { CallNextHookEx(0, code, wparam, lparam) }
    }
}

/// macOS: a Quartz event tap watches the modifier keys. Only modifiers held on
/// their own (Right ⌘, Right ⌥, Right ⌃, the Shifts…) are supported. The key
/// still reaches other apps, which is harmless for a modifier on its own.
/// Needs the Accessibility permission, like typing does.
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use parking_lot::Mutex;
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::sync::OnceLock;

    struct Hook {
        /// macOS key code → action.
        keys: Mutex<HashMap<i64, Action>>,
        held: Mutex<HashSet<i64>>,
        tx: Sender<Cmd>,
        tap: Mutex<usize>,
    }

    static HOOK: OnceLock<Hook> = OnceLock::new();

    type Ptr = *mut c_void;
    type TapCallback = extern "C" fn(Ptr, u32, Ptr, Ptr) -> Ptr;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events: u64,
            callback: TapCallback,
            info: Ptr,
        ) -> Ptr;
        fn CGEventTapEnable(tap: Ptr, enable: bool);
        fn CGEventGetIntegerValueField(event: Ptr, field: u32) -> i64;
        fn CGEventGetFlags(event: Ptr) -> u64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopCommonModes: Ptr;
        fn CFMachPortCreateRunLoopSource(alloc: Ptr, port: Ptr, order: isize) -> Ptr;
        fn CFRunLoopGetCurrent() -> Ptr;
        fn CFRunLoopAddSource(rl: Ptr, source: Ptr, mode: Ptr);
        fn CFRunLoopRun();
    }

    const SESSION_TAP: u32 = 1; // kCGSessionEventTap
    const HEAD_INSERT: u32 = 0; // kCGHeadInsertEventTap
    const LISTEN_ONLY: u32 = 1; // kCGEventTapOptionListenOnly
    const FLAGS_CHANGED: u32 = 12; // kCGEventFlagsChanged
    const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const TAP_DISABLED_BY_USER: u32 = 0xFFFF_FFFF;
    const KEYCODE_FIELD: u32 = 9; // kCGKeyboardEventKeycode

    /// The macOS key code and the flag bit that says it's down (the
    /// device-specific bits from IOKit's NX_DEVICE*KEYMASK), for a Windows
    /// key code from `key_code`.
    fn mac_key(vk: u32) -> Option<(i64, u64)> {
        Some(match vk {
            0x5C => (54, 0x10),   // Right Command
            0xA5 => (61, 0x40),   // Right Option
            0xA4 => (58, 0x20),   // Left Option
            0xA3 => (62, 0x2000), // Right Control
            0xA2 => (59, 0x01),   // Left Control
            0xA1 => (60, 0x04),   // Right Shift
            0xA0 => (56, 0x02),   // Left Shift
            _ => return None,
        })
    }

    fn down_mask(code: i64) -> u64 {
        [0x5C, 0xA5, 0xA4, 0xA3, 0xA2, 0xA1, 0xA0]
            .into_iter()
            .filter_map(mac_key)
            .find(|(c, _)| *c == code)
            .map_or(0, |(_, m)| m)
    }

    /// Uses key `code` (None = no one-key shortcut) for `action`.
    pub fn set(action: Action, code: Option<u32>, tx: &Sender<Cmd>) -> Result<(), String> {
        let mac = match code {
            Some(vk) => Some(mac_key(vk).map(|(c, _)| c).ok_or_else(|| {
                "On macOS, a key held on its own must be a modifier: RightCmd, RightOption, RightCtrl, RightShift, LeftOption, LeftCtrl or LeftShift.".to_string()
            })?),
            None => None,
        };
        if mac.is_none() && HOOK.get().is_none() {
            return Ok(()); // nothing to turn off
        }
        let hook = HOOK.get_or_init(|| Hook {
            keys: Mutex::new(HashMap::new()),
            held: Mutex::new(HashSet::new()),
            tx: tx.clone(),
            tap: Mutex::new(0),
        });
        if mac.is_some() && *hook.tap.lock() == 0 {
            start()?;
        }
        let mut keys = hook.keys.lock();
        if let Some(code) = mac
            && let Some(other) = keys.get(&code).filter(|a| **a != action)
        {
            return Err(format!("That key is already used for “{}”.", other.label()));
        }
        keys.retain(|_, a| *a != action);
        if let Some(code) = mac {
            keys.insert(code, action);
        }
        Ok(())
    }

    /// Starts the tap on its own thread and waits to hear whether it worked.
    fn start() -> Result<(), String> {
        let (ok_tx, ok_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("utter-keyhook".into())
            .spawn(move || unsafe {
                let tap = CGEventTapCreate(
                    SESSION_TAP,
                    HEAD_INSERT,
                    LISTEN_ONLY,
                    1 << FLAGS_CHANGED,
                    on_event,
                    std::ptr::null_mut(),
                );
                if tap.is_null() {
                    let _ = ok_tx.send(false);
                    return;
                }
                if let Some(hook) = HOOK.get() {
                    *hook.tap.lock() = tap as usize;
                }
                let source = CFMachPortCreateRunLoopSource(std::ptr::null_mut(), tap, 0);
                CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
                CGEventTapEnable(tap, true);
                let _ = ok_tx.send(true);
                CFRunLoopRun();
            })
            .map_err(|e| format!("Couldn't watch the keyboard: {e}"))?;
        match ok_rx.recv() {
            Ok(true) => Ok(()),
            _ => Err("Can't watch the keyboard for a one-key shortcut. Allow Utter in System Settings → Privacy & Security → Accessibility, then open Utter again.".into()),
        }
    }

    extern "C" fn on_event(_proxy: Ptr, kind: u32, event: Ptr, _info: Ptr) -> Ptr {
        let Some(hook) = HOOK.get() else { return event };
        if kind == TAP_DISABLED_BY_TIMEOUT || kind == TAP_DISABLED_BY_USER {
            let tap = *hook.tap.lock();
            if tap != 0 {
                unsafe { CGEventTapEnable(tap as Ptr, true) };
            }
            return event;
        }
        if kind != FLAGS_CHANGED {
            return event;
        }
        let code = unsafe { CGEventGetIntegerValueField(event, KEYCODE_FIELD) };
        let Some(action) = hook.keys.lock().get(&code).copied() else {
            return event;
        };
        let down = unsafe { CGEventGetFlags(event) } & down_mask(code) != 0;
        let mut held = hook.held.lock();
        if down && held.insert(code) {
            let _ = hook.tx.send(Cmd::HotkeyDown(action));
        } else if !down && held.remove(&code) {
            let _ = hook.tx.send(Cmd::HotkeyUp(action));
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(key_code("RightAlt"), Some(0xA5));
        assert_eq!(key_code("right alt"), Some(0xA5));
        assert_eq!(key_code("Right-Ctrl"), Some(0xA3));
        assert_eq!(key_code("F13"), Some(0x7C));
        assert_eq!(key_code("F5"), None);
        assert_eq!(key_code("Alt+Space"), None);
        let right_alt = if cfg!(target_os = "macos") {
            "Right ⌥"
        } else {
            "Right Alt"
        };
        assert_eq!(label("ralt").as_deref(), Some(right_alt));
        assert_eq!(label("f20").as_deref(), Some("F20"));
        assert_eq!(key_code("RightCmd"), Some(0x5C));
        assert_eq!(key_code("right command"), Some(0x5C));
    }
}
