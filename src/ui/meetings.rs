//! Meetings: record, jot your own notes alongside the live transcript, then
//! read AI notes that blend both, and ask questions about the meeting.

use super::{
    AppState, ChatRow, Ctl, MeetingDetail, MeetingRow, SegmentRow, markdown, model, template_id,
    template_index,
};
use crate::config::Settings;
use crate::engine::Cmd;
use crate::storage::{self, Meeting};
use crate::templates;
use crate::transcribe::Segment;
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;

/// One-click questions for the Ask tab.
pub(super) const QUICK_PROMPTS: &[&str] = &[
    "Draft a follow-up email",
    "What did I commit to?",
    "List every action item with its owner",
    "What were the open questions?",
    "Summarise this in 3 bullets for Slack",
];

fn find(ctl: &Ctl, id: &str) -> Option<Meeting> {
    ctl.engine
        .shared
        .lock()
        .meetings
        .iter()
        .find(|m| m.id == id)
        .cloned()
}

pub(super) fn wire(ctl: &Rc<Ctl>) {
    let state = ctl.app.global::<AppState>();
    {
        let c = ctl.clone();
        state.on_start_meeting(move || {
            let state = c.app.global::<AppState>();
            let title = state.get_meeting_title().to_string();
            state.set_meeting_title(SharedString::new());
            c.send(Cmd::StartMeeting(title));
        });
    }
    {
        let c = ctl.clone();
        state.on_stop_meeting(move || {
            let state = c.app.global::<AppState>();
            let notes = state.get_live_notes().to_string();
            state.set_live_notes(SharedString::new());
            c.send(Cmd::StopMeeting(notes));
        });
    }
    {
        let c = ctl.clone();
        state.on_pause_meeting(move || c.send(Cmd::PauseMeeting));
    }
    {
        let c = ctl.clone();
        state.on_dismiss_call(move || c.send(Cmd::DismissDetectedCall));
    }
    {
        let c = ctl.clone();
        state.on_meeting_search_changed(move || refresh(&c, &c.settings()));
    }
    {
        let c = ctl.clone();
        state.on_select_meeting(move |id| {
            c.app.global::<AppState>().set_selected_meeting(id);
            refresh(&c, &c.settings());
        });
    }
    {
        let c = ctl.clone();
        state.on_rename_meeting(move |id, title| {
            let title = title.trim().to_string();
            if !title.is_empty() {
                c.send(Cmd::RenameMeeting(id.to_string(), title));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_delete_meeting(move |id| c.send(Cmd::DeleteMeeting(id.to_string())));
    }
    {
        let c = ctl.clone();
        state.on_write_notes(move |id| c.send(Cmd::GenerateNotes(id.to_string())));
    }
    {
        let c = ctl.clone();
        state.on_retranscribe(move |id| c.send(Cmd::Retranscribe(id.to_string())));
    }
    {
        let c = ctl.clone();
        state.on_set_template(move |id, index| {
            c.send(Cmd::SetTemplate(id.to_string(), template_id(index)));
        });
    }
    {
        let c = ctl.clone();
        state.on_save_my_notes(move |id, text| {
            c.send(Cmd::SetMyNotes(id.to_string(), text.to_string()));
        });
    }
    {
        let c = ctl.clone();
        state.on_ask(move |id, question| {
            let q = question.trim().to_string();
            if !q.is_empty() {
                c.send(Cmd::AskMeeting(id.to_string(), q));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_clear_chat(move |id| c.send(Cmd::ClearChat(id.to_string())));
    }
    {
        let c = ctl.clone();
        state.on_copy_notes(move |id| {
            if let Some(notes) = find(&c, &id).and_then(|m| m.notes) {
                c.copy(&notes);
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_copy_transcript(move |id, timestamps| {
            if let Some(m) = find(&c, &id) {
                c.copy(&m.transcript(timestamps));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_copy_markdown(move |id| {
            if let Some(m) = find(&c, &id) {
                c.copy(&m.to_markdown());
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_open_meeting_folder(move |id| {
            if let Some(m) = find(&c, &id) {
                let _ = open::that(m.dir());
            }
        });
    }
}

fn segment_row(s: &Segment) -> SegmentRow {
    SegmentRow {
        time: storage::clock(s.start).into(),
        speaker: s.speaker.as_str().into(),
        me: s.speaker == "Me",
        text: s.text.as_str().into(),
    }
}

/// The recording card: clock, level meters, live transcript.
pub(super) fn refresh_live(ctl: &Ctl, settings: &Settings) {
    let state = ctl.app.global::<AppState>();
    // Copy what we need out of the live meeting, then let go of the lock.
    let live = {
        let s = ctl.engine.shared.lock();
        s.live.as_ref().map(|l| {
            (
                l.title.clone(),
                l.recorded_secs,
                l.level.get(),
                l.system_level.as_ref().map(|lv| lv.get()),
                l.system_error.clone(),
                l.segments.iter().map(segment_row).collect::<Vec<_>>(),
                l.paused,
                l.queued,
                l.finishing,
                l.last_error.clone(),
            )
        })
    };
    let Some((
        title,
        secs,
        level,
        system,
        system_error,
        segments,
        paused,
        queued,
        finishing,
        error,
    )) = live
    else {
        return;
    };
    state.set_live_title(title.into());
    state.set_live_clock(storage::clock(secs).into());
    state.set_live_level(level);
    state.set_live_has_system(system.is_some());
    state.set_live_system_level(system.unwrap_or(0.0));
    state.set_live_system_error(system_error.unwrap_or_default().into());
    state.set_live_paused(paused);
    state.set_live_finishing(finishing);
    state.set_live_queued(if queued > 0 {
        format!(
            "Transcribing {} part{}…",
            queued,
            if queued == 1 { "" } else { "s" }
        )
        .into()
    } else {
        SharedString::new()
    });
    state.set_live_error(error.unwrap_or_default().into());
    state.set_live_placeholder(
        format!(
            "The transcript appears here every ~{} seconds as people talk.",
            settings.meeting_chunk_secs
        )
        .into(),
    );
    ctl.st
        .borrow_mut()
        .lists
        .live_segments
        .set(segments, |m| state.set_live_segments(m));
}

pub(super) fn refresh(ctl: &Ctl, settings: &Settings) {
    let state = ctl.app.global::<AppState>();
    state.set_detected_call(
        ctl.engine
            .shared
            .lock()
            .detected_call
            .clone()
            .unwrap_or_default()
            .into(),
    );
    refresh_live(ctl, settings);

    // ---- List ----
    let query = state.get_meeting_search().trim().to_string();
    let (total, rows): (usize, Vec<MeetingRow>) = {
        let s = ctl.engine.shared.lock();
        let rows = s
            .meetings
            .iter()
            .filter(|m| query.is_empty() || m.matches(&query))
            .map(|m| MeetingRow {
                id: m.id.as_str().into(),
                title: m.title.as_str().into(),
                sub: format!(
                    "{} · {}",
                    m.started_at,
                    storage::duration_label(m.duration_secs)
                )
                .into(),
                has_notes: m.notes.is_some(),
            })
            .collect();
        (s.meetings.len(), rows)
    };
    state.set_meeting_total(total as i32);

    // Keep the selection on a meeting that's still in the list.
    let mut selected = state.get_selected_meeting();
    if !rows.iter().any(|r| r.id == selected) {
        selected = rows.first().map(|r| r.id.clone()).unwrap_or_default();
        state.set_selected_meeting(selected.clone());
    }
    ctl.st
        .borrow_mut()
        .lists
        .meetings
        .set(rows, |m| state.set_meetings(m));

    // ---- Detail ----
    let Some(m) = find(ctl, &selected) else {
        state.set_has_detail(false);
        return;
    };
    let (busy, asking) = {
        let s = ctl.engine.shared.lock();
        (s.meeting_jobs.contains(&m.id), s.asking.contains(&m.id))
    };
    let template = if m.template.is_empty() {
        settings.meeting_template.clone()
    } else {
        m.template.clone()
    };
    state.set_detail(MeetingDetail {
        id: m.id.as_str().into(),
        title: m.title.as_str().into(),
        meta: format!(
            "{} · {} · {} words · {}",
            m.started_at,
            storage::duration_label(m.duration_secs),
            m.word_count(),
            m.engine
        )
        .into(),
        has_notes: m.notes.is_some(),
        template_label: templates::name_for(&m.template).into(),
        template_index: template_index(&template),
        has_recording: m.audio_path().is_file() || m.system_audio_path().is_file(),
        retranscribe_hint: format!(
            "Re-transcribe runs the recording through {} again.",
            settings.stt_label()
        )
        .into(),
        busy,
        asking,
        my_notes: m.my_notes.as_str().into(),
        has_chat: !m.chat.is_empty(),
    });
    state.set_detail_template(template_index(&template));
    state.set_has_detail(true);

    let notes = m.notes.as_deref().map(markdown::lines).unwrap_or_default();
    let my_notes = if m.my_notes.trim().is_empty() {
        Vec::new()
    } else {
        markdown::lines(&m.my_notes)
    };
    let transcript: Vec<SegmentRow> = m.segments.iter().map(segment_row).collect();
    let chat: Vec<ChatRow> = m
        .chat
        .iter()
        .map(|msg| {
            let mine = msg.role == "user";
            ChatRow {
                mine,
                text: msg.text.as_str().into(),
                lines: if mine {
                    model(Vec::new())
                } else {
                    model(markdown::lines(&msg.text))
                },
            }
        })
        .collect();

    let mut st = ctl.st.borrow_mut();
    st.lists.notes.set(notes, |v| state.set_notes_lines(v));
    st.lists
        .my_notes
        .set(my_notes, |v| state.set_my_notes_lines(v));
    st.lists
        .transcript
        .set(transcript, |v| state.set_transcript(v));
    // Chat rows hold nested models, which never compare equal, so compare
    // the plain text instead.
    let mut chat_key: Vec<SharedString> = vec![m.id.as_str().into()];
    chat_key.extend(chat.iter().map(|c| c.text.clone()));
    if st.chat_key != chat_key {
        st.chat_key = chat_key;
        state.set_chat(model(chat));
    }
}
