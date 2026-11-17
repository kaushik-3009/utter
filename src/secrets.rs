//! API keys in the operating system's password store: Windows Credential
//! Manager or the macOS Keychain, instead of plain text in settings.json.
//!
//! Keys already in settings.json are moved over on the next start. If the
//! store can't be used (or on other systems), keys stay in settings.json
//! exactly as before, so nothing is ever lost.

use crate::config::ApiKeys;

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod store {
    use std::sync::Mutex;

    const SERVICE: &str = "Utter";

    /// What we last wrote, so saving settings doesn't rewrite every key each time.
    static LAST: Mutex<Option<[String; 5]>> = Mutex::new(None);

    pub fn get(name: &str) -> Option<String> {
        let entry = keyring::Entry::new(SERVICE, name).ok()?;
        entry.get_password().ok().filter(|k| !k.is_empty())
    }

    /// Writes all keys (an empty key removes its entry). True if every write worked.
    pub fn put_all(names: &[&str; 5], values: [String; 5]) -> bool {
        if LAST.lock().ok().and_then(|l| l.clone()).as_ref() == Some(&values) {
            return true;
        }
        let mut ok = true;
        for (name, value) in names.iter().zip(values.iter()) {
            let Ok(entry) = keyring::Entry::new(SERVICE, name) else {
                ok = false;
                continue;
            };
            let result = if value.is_empty() {
                match entry.delete_credential() {
                    Err(keyring::Error::NoEntry) => Ok(()),
                    other => other,
                }
            } else {
                entry.set_password(value)
            };
            if let Err(e) = result {
                crate::output::warn(format!("Couldn't save the {name} key securely: {e}"));
                ok = false;
            }
        }
        if ok && let Ok(mut last) = LAST.lock() {
            *last = Some(values);
        }
        ok
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod store {
    pub fn get(_name: &str) -> Option<String> {
        None
    }

    pub fn put_all(_names: &[&str; 5], _values: [String; 5]) -> bool {
        false
    }
}

const NAMES: [&str; 5] = ["openai", "groq", "openrouter", "huggingface", "custom"];

fn values(keys: &ApiKeys) -> [String; 5] {
    [
        keys.openai.clone(),
        keys.groq.clone(),
        keys.openrouter.clone(),
        keys.huggingface.clone(),
        keys.custom.clone(),
    ]
}

fn slots(keys: &mut ApiKeys) -> [&mut String; 5] {
    [
        &mut keys.openai,
        &mut keys.groq,
        &mut keys.openrouter,
        &mut keys.huggingface,
        &mut keys.custom,
    ]
}

/// Fills in any key that settings.json doesn't have from the password store.
pub fn fill_from_store(keys: &mut ApiKeys) {
    for (name, slot) in NAMES.iter().zip(slots(keys)) {
        if slot.is_empty()
            && let Some(key) = store::get(name)
        {
            *slot = key;
        }
    }
}

/// Saves the keys to the password store. True means they're safely stored
/// there and can be left out of settings.json.
pub fn save_to_store(keys: &ApiKeys) -> bool {
    store::put_all(&NAMES, values(keys))
}
