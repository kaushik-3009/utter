//! Shortcut, microphone, output, vocabulary, API keys, meetings.

use super::{AppState, Ctl, RuleRow, ShortcutRow, SnippetRow};
use crate::config::{self, AppRule, Settings, Snippet, WritingStyle};
use crate::hotkey::{self, Action};
use slint::ComponentHandle;
use std::rc::Rc;

pub(super) const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Detect automatically"),
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("nl", "Dutch"),
    ("hi", "Hindi"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("zh", "Chinese"),
    ("ru", "Russian"),
    ("ar", "Arabic"),
];

pub(super) fn language_name(code: &str) -> String {
    LANGUAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| name.to_string())
        .unwrap_or_else(|| code.to_string())
}

fn style_at(i: i32) -> WritingStyle {
    usize::try_from(i)
        .ok()
        .and_then(|i| WritingStyle::ALL.get(i).copied())
        .unwrap_or(WritingStyle::Clean)
}

pub(super) fn wire(ctl: &Rc<Ctl>) {
    let state = ctl.app.global::<AppState>();
    {
        let c = ctl.clone();
        state.on_apply_shortcut(move |i, text| {
            let Some(&action) = usize::try_from(i).ok().and_then(|i| Action::ALL.get(i)) else {
                return;
            };
            let text = text.trim().to_string();
            let result = c.hotkeys.borrow_mut().apply(action, &text);
            let feedback = match result {
                Ok(()) => {
                    c.update_settings(|s| match action {
                        Action::Dictate => s.hotkey = text.clone(),
                        Action::Command => s.command_hotkey = text.clone(),
                        Action::PasteLast => s.paste_last_hotkey = text.clone(),
                    });
                    let msg = if text.is_empty() {
                        "Turned off.".to_string()
                    } else {
                        format!("Saved. Press {} anywhere.", hotkey::pretty(&text))
                    };
                    (true, msg)
                }
                Err(e) => (false, e),
            };
            c.st.borrow_mut().hotkey_feedback.insert(action, feedback);
            c.mark_dirty();
        });
    }
    {
        let c = ctl.clone();
        state.on_refresh_mics(move || {
            c.st.borrow_mut().devices = crate::audio::input_device_names();
            c.push_prefs(&c.settings());
        });
    }

    // ---- App rules ----
    {
        let c = ctl.clone();
        state.on_rule_edited(move |i, app, style| {
            let Ok(i) = usize::try_from(i) else { return };
            let style = style_at(style);
            // The row already shows the edit; don't rebuild it under the cursor.
            c.st.borrow_mut().lists.rules.patch(|rows| {
                if let Some(r) = rows.get_mut(i) {
                    r.app = app.clone();
                    r.style = super::index_of(&WritingStyle::ALL, &style);
                }
            });
            c.update_settings(|s| {
                if let Some(rule) = s.app_rules.get_mut(i) {
                    rule.app = app.to_string();
                    rule.style = style;
                }
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_remove_rule(move |i| {
            let Ok(i) = usize::try_from(i) else { return };
            c.update_settings(|s| {
                if i < s.app_rules.len() {
                    s.app_rules.remove(i);
                }
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_add_rule(move |app| {
            let app = app.trim().to_lowercase();
            if app.is_empty() {
                return;
            }
            c.update_settings(|s| {
                s.app_rules.push(AppRule {
                    app,
                    style: WritingStyle::Clean,
                });
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_show_all_rules(move || {
            let s = c.settings();
            refresh(&c, &s);
        });
    }
    {
        let c = ctl.clone();
        state.on_reset_rules(move || {
            c.update_settings(|s| s.app_rules = config::default_app_rules())
        });
    }

    // ---- Snippets ----
    {
        let c = ctl.clone();
        state.on_snippet_edited(move |i, trigger, text| {
            let Ok(i) = usize::try_from(i) else { return };
            c.st.borrow_mut().lists.snippets.patch(|rows| {
                if let Some(r) = rows.get_mut(i) {
                    r.trigger = trigger.clone();
                    r.text = text.clone();
                }
            });
            c.update_settings(|s| {
                if let Some(sn) = s.snippets.get_mut(i) {
                    sn.trigger = trigger.to_string();
                    sn.text = text.to_string();
                }
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_remove_snippet(move |i| {
            let Ok(i) = usize::try_from(i) else { return };
            c.update_settings(|s| {
                if i < s.snippets.len() {
                    s.snippets.remove(i);
                }
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_add_snippet(move |trigger, text| {
            let trigger = trigger.trim().to_string();
            if trigger.is_empty() || text.trim().is_empty() {
                return;
            }
            c.update_settings(|s| {
                s.snippets.push(Snippet {
                    trigger,
                    text: text.to_string(),
                });
            });
        });
    }

    state.on_open_data_folder(|| {
        let _ = open::that(config::data_dir());
    });
}

pub(super) fn refresh(ctl: &Ctl, settings: &Settings) {
    let state = ctl.app.global::<AppState>();

    let shortcuts: Vec<ShortcutRow> = {
        let st = ctl.st.borrow();
        let hotkeys = ctl.hotkeys.borrow();
        Action::ALL
            .iter()
            .map(|&action| {
                let (current, default, what) = match action {
                    Action::Dictate => (
                        &settings.hotkey,
                        config::default_hotkey(),
                        "Talk, and the text appears where you're typing.",
                    ),
                    Action::Command => (
                        &settings.command_hotkey,
                        config::default_command_hotkey(),
                        "Edit selected text, or ask AI to write something, by voice.",
                    ),
                    Action::PasteLast => (
                        &settings.paste_last_hotkey,
                        config::default_paste_last_hotkey(),
                        "Paste your last dictation again.",
                    ),
                };
                let (kind, message) = match st.hotkey_feedback.get(&action) {
                    Some((ok, msg)) => (if *ok { 1 } else { 2 }, msg.clone()),
                    None => match hotkeys.errors.get(&action) {
                        Some(e) => (2, e.clone()),
                        None => (0, what.to_string()),
                    },
                };
                let suggest = if kind == 2 {
                    hotkeys
                        .suggestions
                        .get(&action)
                        .cloned()
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                ShortcutRow {
                    suggest_pretty: hotkey::pretty(&suggest).into(),
                    suggest: suggest.into(),
                    label: action.label().into(),
                    text: current.as_str().into(),
                    hint: default.into(),
                    pretty: hotkey::pretty(current).into(),
                    message: message.into(),
                    message_kind: kind,
                }
            })
            .collect()
    };

    let shown = if state.get_all_rules() { usize::MAX } else { 5 };
    state.set_rules_total(settings.app_rules.len() as i32);
    let rules: Vec<RuleRow> = settings
        .app_rules
        .iter()
        .take(shown)
        .map(|r| RuleRow {
            app: r.app.as_str().into(),
            label: super::dictate::title_case(&r.app).into(),
            style: super::index_of(&WritingStyle::ALL, &r.style),
        })
        .collect();
    let snippets: Vec<SnippetRow> = settings
        .snippets
        .iter()
        .map(|s| SnippetRow {
            trigger: s.trigger.as_str().into(),
            text: s.text.as_str().into(),
        })
        .collect();

    let mut st = ctl.st.borrow_mut();
    st.lists
        .shortcuts
        .set(shortcuts, |m| state.set_shortcuts(m));
    st.lists.rules.set(rules, |m| state.set_rules(m));
    st.lists.snippets.set(snippets, |m| state.set_snippets(m));
}
