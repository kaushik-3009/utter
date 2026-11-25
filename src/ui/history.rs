//! Everything you've dictated, searchable, one click to copy again.

use super::{AppState, Ctl, DictationRow, strings};
use crate::engine::Cmd;
use slint::{ComponentHandle, Model};
use std::rc::Rc;

pub(super) fn wire(ctl: &Rc<Ctl>) {
    let state = ctl.app.global::<AppState>();
    {
        let c = ctl.clone();
        state.on_history_search_changed(move || refresh(&c));
    }
    {
        let c = ctl.clone();
        state.on_delete_dictation(move |id| {
            if let Ok(id) = id.parse::<i64>() {
                c.st.borrow_mut().history_selected.remove(&id);
                c.send(Cmd::DeleteDictations(vec![id]));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_tick_dictation(move |id| {
            if let Ok(id) = id.parse::<i64>() {
                let mut st = c.st.borrow_mut();
                if !st.history_selected.remove(&id) {
                    st.history_selected.insert(id);
                }
            }
            refresh(&c);
        });
    }
    {
        let c = ctl.clone();
        state.on_select_dictations(move |all| {
            let state = c.app.global::<AppState>();
            let shown: Vec<i64> = state
                .get_history()
                .iter()
                .filter_map(|d| d.id.parse().ok())
                .collect();
            {
                let mut st = c.st.borrow_mut();
                st.history_selected.clear();
                if all {
                    st.history_selected.extend(shown);
                }
            }
            refresh(&c);
        });
    }
    {
        let c = ctl.clone();
        state.on_copy_selected_dictations(move || {
            let chosen = c.st.borrow().history_selected.clone();
            // Oldest first, as you said them, one per paragraph.
            let mut picked: Vec<_> = c
                .engine
                .shared
                .lock()
                .history
                .iter()
                .filter(|d| chosen.contains(&d.id))
                .map(|d| (d.at.clone(), d.text.clone()))
                .collect();
            picked.sort();
            let text: Vec<String> = picked.into_iter().map(|(_, t)| t).collect();
            if !text.is_empty() {
                c.copy(&text.join("\n\n"));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_delete_selected_dictations(move || {
            let ids: Vec<i64> = c.st.borrow_mut().history_selected.drain().collect();
            if !ids.is_empty() {
                c.send(Cmd::DeleteDictations(ids));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_clear_history(move || c.send(Cmd::ClearHistory));
    }
}

/// "312 dictations, 41,880 words and about 9 hours of typing saved."
fn summary(count: usize, words: usize, secs: f32) -> String {
    use super::dictate::thousands;
    if count == 0 {
        return "Everything you dictate, kept on this computer only.".into();
    }
    let saved = (words as f32 / 40.0 - secs / 60.0).max(0.0);
    let plural = if count == 1 {
        "dictation"
    } else {
        "dictations"
    };
    let saved = match crate::storage::time_saved(saved) {
        Some(t) => format!(" and {t} of typing saved"),
        None => String::new(),
    };
    format!(
        "{} {plural}, {} words{saved}. Kept on this computer only.",
        thousands(count),
        thousands(words)
    )
}

/// "slack" → "Slack", "visual studio code" → "Visual Studio Code". Names
/// that already have capitals (macOS: "TextEdit", "iTerm2") stay as they are.
fn app_name(app: &str) -> String {
    if app.chars().any(char::is_uppercase) {
        app.to_string()
    } else {
        super::dictate::title_case(app)
    }
}

/// "2026-11-17 09:42" → ("Today", "9:42"); older days get "Friday" or
/// "Monday, 3 November".
fn day_and_time(at: &str) -> (String, String) {
    let Ok(t) = chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M") else {
        return (String::new(), at.to_string());
    };
    let today = chrono::Local::now().date_naive();
    let day = match (today - t.date()).num_days() {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        2..=6 => t.format("%A").to_string(),
        _ => t.format("%A, %-d %B").to_string(),
    };
    (day, t.format("%H:%M").to_string())
}

pub(super) fn refresh(ctl: &Ctl) {
    let state = ctl.app.global::<AppState>();
    let items = ctl.engine.shared.lock().history.clone();
    // Forget selections of dictations that are gone.
    let selected = {
        let mut st = ctl.st.borrow_mut();
        st.history_selected
            .retain(|id| items.iter().any(|d| d.id == *id));
        st.history_selected.clone()
    };
    state.set_history_selected_count(selected.len() as i32);

    let total_words: usize = items
        .iter()
        .filter(|d| d.command.is_none())
        .map(|d| d.text.split_whitespace().count())
        .sum();
    let total_secs: f32 = items.iter().map(|d| d.secs).sum();
    let mut chips = Vec::new();
    if !items.is_empty() {
        chips.push(format!("{} dictations", items.len()));
        chips.push(format!("{total_words} words"));
        // Typing averages ~40 wpm; speaking is ~3x faster.
        let saved_min = (total_words as f32 / 40.0 - total_secs / 60.0).max(0.0);
        if saved_min >= 1.0 {
            chips.push(format!("~{saved_min:.0} min saved vs typing"));
        }
    }
    state.set_history_total(items.len() as i32);
    state.set_history_summary(summary(items.len(), total_words, total_secs).into());

    let q = state.get_history_search().trim().to_lowercase();
    let rows: Vec<DictationRow> = items
        .iter()
        .filter(|d| {
            q.is_empty()
                || d.text.to_lowercase().contains(&q)
                || d.raw.to_lowercase().contains(&q)
                || d.command
                    .as_deref()
                    .is_some_and(|c| c.to_lowercase().contains(&q))
                || d.app
                    .as_deref()
                    .is_some_and(|a| a.to_lowercase().contains(&q))
                || d.style.label().to_lowercase() == q
        })
        .map(|d| {
            let mut meta = d.app.as_deref().map(app_name).unwrap_or_default();
            if !meta.is_empty() {
                meta.push_str(" · ");
            }
            meta.push_str(if d.command.is_some() {
                "Edited by voice"
            } else {
                d.style.label()
            });
            let (day, time) = day_and_time(&d.at);
            DictationRow {
                day: day.into(),
                time: time.into(),
                id: d.id.to_string().into(),
                at: d.at.as_str().into(),
                text: d.text.as_str().into(),
                raw: d.raw.as_str().into(),
                command: d.command.clone().unwrap_or_default().into(),
                has_raw: !d.raw.is_empty() && d.raw != d.text,
                style: d.style.label().into(),
                meta: meta.into(),
                selected: selected.contains(&d.id),
            }
        })
        .collect();

    let mut st = ctl.st.borrow_mut();
    st.lists
        .history_chips
        .set(strings(chips), |m| state.set_history_chips(m));
    st.lists.history.set(rows, |m| state.set_history(m));
}
