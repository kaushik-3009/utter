//! Global shortcuts (they work whichever app is focused).
//!
//! The manager must be created on the main thread (macOS requirement), so the
//! UI owns it. A small background thread forwards key presses to the engine.

use crate::engine::Cmd;
use crossbeam_channel::Sender;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    /// Talk → text at your cursor.
    Dictate,
    /// Talk → edit the selected text (or ask AI) and paste the result.
    Command,
    /// Paste the last dictation again.
    PasteLast,
}

impl Action {
    pub const ALL: [Action; 3] = [Action::Dictate, Action::Command, Action::PasteLast];

    pub fn label(self) -> &'static str {
        match self {
            Action::Dictate => "Dictate",
            Action::Command => "Voice command",
            Action::PasteLast => "Paste last",
        }
    }
}

pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    current: HashMap<Action, HotKey>,
    /// HotKey id → action, shared with the listener thread.
    ids: Arc<Mutex<HashMap<u32, Action>>>,
    pub errors: HashMap<Action, String>,
    /// A free shortcut to offer when the chosen one is taken by another app.
    pub suggestions: HashMap<Action, String>,
    /// For one-key shortcuts, which send their presses from a keyboard hook.
    tx: Sender<Cmd>,
}

impl Hotkeys {
    /// Call on the main thread.
    pub fn new(engine_tx: Sender<Cmd>) -> Self {
        let ids: Arc<Mutex<HashMap<u32, Action>>> = Arc::default();
        let manager = match GlobalHotKeyManager::new() {
            Ok(m) => Some(m),
            Err(e) => {
                crate::output::warn(format!("Global shortcuts unavailable: {e}"));
                None
            }
        };

        let thread_ids = ids.clone();
        let tx = engine_tx.clone();
        std::thread::Builder::new()
            .name("utter-hotkey".into())
            .spawn(move || {
                let rx = GlobalHotKeyEvent::receiver();
                while let Ok(event) = rx.recv() {
                    let Some(action) = thread_ids.lock().get(&event.id).copied() else {
                        continue;
                    };
                    let cmd = match event.state {
                        HotKeyState::Pressed => Cmd::HotkeyDown(action),
                        HotKeyState::Released => Cmd::HotkeyUp(action),
                    };
                    if engine_tx.send(cmd).is_err() {
                        break;
                    }
                }
            })
            .expect("couldn't start the shortcut thread");

        let mut errors = HashMap::new();
        if manager.is_none() {
            errors.insert(
                Action::Dictate,
                "Global shortcuts aren't available on this system.".to_string(),
            );
        }
        Self {
            manager,
            current: HashMap::new(),
            ids,
            errors,
            suggestions: HashMap::new(),
            tx,
        }
    }

    /// Registers `text` (e.g. "Alt+Space") for `action`, replacing its previous
    /// shortcut. An empty `text` turns the shortcut off.
    pub fn apply(&mut self, action: Action, text: &str) -> Result<(), String> {
        let text = text.trim();
        if let Some(code) = crate::keyhook::key_code(text) {
            // One key held on its own: the keyboard hook handles it.
            if let Some(old) = self.current.remove(&action) {
                if let Some(manager) = &self.manager {
                    let _ = manager.unregister(old);
                }
                self.ids.lock().remove(&old.id());
            }
            return match crate::keyhook::set(action, Some(code), &self.tx) {
                Ok(()) => {
                    self.errors.remove(&action);
                    Ok(())
                }
                Err(e) => {
                    self.errors.insert(action, e.clone());
                    Err(e)
                }
            };
        }
        let _ = crate::keyhook::set(action, None, &self.tx);
        let Some(manager) = &self.manager else {
            return Err("Global shortcuts aren't available on this system.".into());
        };
        if text.is_empty() {
            if let Some(old) = self.current.remove(&action) {
                let _ = manager.unregister(old);
                self.ids.lock().remove(&old.id());
            }
            self.errors.remove(&action);
            return Ok(());
        }
        let hotkey: HotKey = text.parse().map_err(|e: global_hotkey::hotkey::HotKeyParseError| {
            format!("“{text}” isn't a valid shortcut ({e}). Try something like Alt+Space, Ctrl+Shift+D, or one key to hold such as RightAlt.")
        })?;
        if self.current.get(&action) == Some(&hotkey) {
            return Ok(());
        }
        if let Some((other, _)) = self
            .current
            .iter()
            .find(|(a, h)| **a != action && **h == hotkey)
        {
            return Err(format!(
                "That shortcut is already used for “{}”.",
                other.label()
            ));
        }
        let old = self.current.remove(&action);
        if let Some(old) = old {
            let _ = manager.unregister(old);
            self.ids.lock().remove(&old.id());
        }
        match manager.register(hotkey) {
            Ok(()) => {
                self.ids.lock().insert(hotkey.id(), action);
                self.current.insert(action, hotkey);
                self.errors.remove(&action);
                self.suggestions.remove(&action);
                Ok(())
            }
            Err(e) => {
                // Put the previous shortcut back so the action keeps working.
                let kept = old.filter(|old| manager.register(*old).is_ok());
                if let Some(old) = kept {
                    self.ids.lock().insert(old.id(), action);
                    self.current.insert(action, old);
                }
                let note = if kept.is_some() {
                    " Your previous shortcut still works."
                } else {
                    ""
                };
                let shown = pretty(text);
                let taken = matches!(e, global_hotkey::Error::AlreadyRegistered(_));
                match self.free_alternative(action).filter(|_| taken) {
                    Some(free) => self.suggestions.insert(action, free),
                    None => self.suggestions.remove(&action),
                };
                let msg = match e {
                    global_hotkey::Error::AlreadyRegistered(_) => format!(
                        "{shown} is already used by another app, so Utter can't use it. Pick a different one.{note}"
                    ),
                    e => format!("Couldn't use {shown}: {e}. Pick a different one.{note}"),
                };
                self.errors.insert(action, msg.clone());
                Err(msg)
            }
        }
    }
}

impl Hotkeys {
    /// A shortcut no other app (and no other Utter action) holds right now,
    /// found by briefly registering each candidate.
    fn free_alternative(&self, action: Action) -> Option<String> {
        let manager = self.manager.as_ref()?;
        let candidates: &[&str] = match action {
            Action::Dictate => &[
                "Ctrl+Shift+Space",
                "Alt+Shift+Space",
                "Ctrl+Alt+D",
                "Ctrl+Shift+D",
            ],
            Action::Command => &[
                "Ctrl+Shift+Space",
                "Alt+Shift+Space",
                "Ctrl+Alt+E",
                "Ctrl+Shift+E",
                "Ctrl+Alt+K",
            ],
            Action::PasteLast => &[
                "Ctrl+Alt+V",
                "Ctrl+Shift+Alt+V",
                "Ctrl+Alt+L",
                "Ctrl+Shift+L",
            ],
        };
        candidates.iter().find_map(|text| {
            let hotkey: HotKey = text.parse().ok()?;
            if self.current.values().any(|h| *h == hotkey) {
                return None;
            }
            manager.register(hotkey).ok()?;
            let _ = manager.unregister(hotkey);
            Some(text.to_string())
        })
    }
}

/// "Alt+Space" → "⌥ Space" on macOS, "Alt + Space" elsewhere. For display only.
pub fn pretty(text: &str) -> String {
    if text.trim().is_empty() {
        return "Off".into();
    }
    if let Some(label) = crate::keyhook::label(text) {
        return label;
    }
    if !cfg!(target_os = "macos") {
        return text.replace('+', " + ");
    }
    text.split('+')
        .map(|part| match part.trim().to_ascii_lowercase().as_str() {
            "alt" | "option" => "⌥".to_string(),
            "ctrl" | "control" => "⌃".to_string(),
            "shift" => "⇧".to_string(),
            "cmd" | "command" | "super" | "meta" | "cmdorctrl" => "⌘".to_string(),
            other => {
                let k = other.trim_start_matches("key").trim_start_matches("digit");
                let mut c = k.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The keys of a shortcut one by one, for drawing as key caps:
/// "Ctrl+Shift+Space" → ["Ctrl", "Shift", "Space"]. Empty when it's off.
pub fn caps(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    if let Some(label) = crate::keyhook::label(text) {
        return vec![label];
    }
    let sep = if cfg!(target_os = "macos") {
        " "
    } else {
        " + "
    };
    pretty(text).split(sep).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_shortcuts_parse() {
        for s in [
            "Alt+Space",
            "Ctrl+Shift+Space",
            "Alt+Shift+Space",
            "Ctrl+Alt+Space",
            "Alt+Shift+V",
            "Ctrl+Alt+V",
            "Cmd+Shift+D",
        ] {
            assert!(s.parse::<global_hotkey::hotkey::HotKey>().is_ok(), "{s}");
        }
    }

    #[test]
    fn pretty_off() {
        assert_eq!(super::pretty(""), "Off");
    }
}
