//! Everything you've dictated, searchable, one click to copy again.

use super::{AppState, Ctl, DictationRow, strings};
use crate::engine::Cmd;
use slint::ComponentHandle;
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
                c.send(Cmd::DeleteDictation(id));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_clear_history(move || c.send(Cmd::ClearHistory));
    }
}

pub(super) fn refresh(ctl: &Ctl) {
    let state = ctl.app.global::<AppState>();
    let items = ctl.engine.shared.lock().history.clone();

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
        })
        .map(|d| {
            let place = d
                .app
                .as_deref()
                .map(|a| format!(" · {a}"))
                .unwrap_or_default();
            DictationRow {
                id: d.id.to_string().into(),
                at: d.at.as_str().into(),
                text: d.text.as_str().into(),
                raw: d.raw.as_str().into(),
                command: d.command.clone().unwrap_or_default().into(),
                has_raw: !d.raw.is_empty() && d.raw != d.text,
                style: d.style.label().into(),
                meta: format!("{:.1}s · {}{place}", d.secs, d.engine).into(),
            }
        })
        .collect();

    let mut st = ctl.st.borrow_mut();
    st.lists
        .history_chips
        .set(strings(chips), |m| state.set_history_chips(m));
    st.lists.history.set(rows, |m| state.set_history(m));
}
