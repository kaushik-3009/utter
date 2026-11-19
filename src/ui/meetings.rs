//! Meetings: record, jot your own notes alongside the live transcript, then
//! read AI notes that blend both, and ask questions about the meeting.

use super::{
    AppState, ChatRow, Ctl, EventRow, MeetingDetail, MeetingRow, SegmentRow, SourceRow, SpeakerRow,
    TodoRow, markdown, model, template_id, template_index,
};
use crate::config::Settings;
use crate::engine::Cmd;
use crate::storage::{self, Meeting};
use crate::templates;
use crate::transcribe::Segment;
use slint::{ComponentHandle, Model, SharedString};
use std::rc::Rc;

/// One-click questions for the Ask tab.
pub(super) const QUICK_PROMPTS: &[&str] = &[
    "Draft a follow-up email",
    "What did I commit to?",
    "List every action item with its owner",
    "What were the open questions?",
    "Summarise this in 3 bullets for Slack",
];

/// "Priya Shah, Sam and 3 others".
fn people_line(people: &[String]) -> String {
    let names: Vec<&str> = people
        .iter()
        .map(|p| p.split('@').next().unwrap_or(p).trim())
        .filter(|p| !p.is_empty())
        .collect();
    match names.len() {
        0 => String::new(),
        1..=3 => names.join(", "),
        n => format!("{}, {} and {} others", names[0], names[1], n - 2),
    }
}

/// "Priya" alone, or first names for a group ("Priya, Marco and Lee"), so the
/// meeting header stays one line.
fn short_people(people: &[String]) -> String {
    let names: Vec<&str> = people
        .iter()
        .map(|p| p.split('@').next().unwrap_or(p).trim())
        .filter(|p| !p.is_empty())
        .collect();
    let first = |n: &&str| n.split_whitespace().next().unwrap_or(n).to_string();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [a, b] => format!("{} and {}", first(a), first(b)),
        [a, b, c] => format!("{}, {} and {}", first(a), first(b), first(c)),
        [a, b, rest @ ..] => format!("{}, {} and {} others", first(a), first(b), rest.len()),
    }
}

#[cfg(test)]
mod short_people_tests {
    #[test]
    fn first_names_for_groups() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            super::short_people(&p(&["Priya Natarajan"])),
            "Priya Natarajan"
        );
        assert_eq!(
            super::short_people(&p(&["Priya Natarajan", "Marco Ruiz", "Lee Chen"])),
            "Priya, Marco and Lee"
        );
        assert_eq!(
            super::short_people(&p(&["a@x.com", "Bo Li", "Cy", "Di"])),
            "a, Bo and 2 others"
        );
    }
}

/// Chat messages as rows: your questions as text, answers as Markdown.
/// Chat bubbles. With `meetings`, each answer also links the meetings it
/// names (answers across meetings cite them by title).
fn chat_rows(chat: &[crate::llm::ChatMsg], meetings: Option<&[Meeting]>) -> Vec<ChatRow> {
    chat.iter()
        .map(|msg| {
            let mine = msg.role == "user";
            let said = msg.text.to_lowercase();
            let sources: Vec<SourceRow> = match meetings {
                Some(ms) if !mine => ms
                    .iter()
                    .filter(|m| {
                        m.title.chars().count() >= 4 && said.contains(&m.title.to_lowercase())
                    })
                    .take(5)
                    .map(|m| SourceRow {
                        id: m.id.as_str().into(),
                        title: m.title.as_str().into(),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            // Answers about one meeting cite transcript times: "Hear it" chips.
            let moments: Vec<SourceRow> = if mine || meetings.is_some() {
                Vec::new()
            } else {
                storage::cited_times(&msg.text)
                    .into_iter()
                    .take(8)
                    .map(|t| SourceRow {
                        id: t.to_string().into(),
                        title: storage::clock(t).into(),
                    })
                    .collect()
            };
            ChatRow {
                sources: model(sources),
                moments: model(moments),
                mine,
                text: msg.text.as_str().into(),
                lines: if mine {
                    model(Vec::new())
                } else {
                    model(markdown::lines(&msg.text))
                },
            }
        })
        .collect()
}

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
            c.st.borrow_mut().todos_done.clear();
            c.app.global::<AppState>().set_selected_meeting(id);
            refresh(&c, &c.settings());
        });
    }
    {
        let c = ctl.clone();
        state.on_set_folder(move |id, folder| {
            c.send(Cmd::SetFolder(id.to_string(), folder.trim().to_string()));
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
        state.on_save_notes(move |id, text| {
            c.send(Cmd::SetNotes(id.to_string(), text.to_string()));
        });
    }
    {
        let c = ctl.clone();
        let c2 = ctl.clone();
        state.on_tick_todo(move |id, line| {
            c2.st.borrow_mut().todos_done.insert((id.to_string(), line));
            if let Ok(line) = usize::try_from(line) {
                c2.send(Cmd::ToggleTask(id.to_string(), line));
            }
        });
        state.on_toggle_task(move |id, line| {
            if let Ok(line) = usize::try_from(line) {
                c.send(Cmd::ToggleTask(id.to_string(), line));
            }
        });
    }
    for insert in [false, true] {
        let c = ctl.clone();
        let handler = move |id: SharedString, mine: bool, line: i32, text: SharedString| {
            if let Ok(line) = usize::try_from(line) {
                c.send(Cmd::EditNoteLine {
                    id: id.to_string(),
                    mine,
                    line,
                    text: text.to_string(),
                    insert,
                });
            }
        };
        if insert {
            state.on_add_note_line(handler);
        } else {
            state.on_edit_note_line(handler);
        }
    }
    {
        let c = ctl.clone();
        state.on_rename_speaker(move |id, label, name| {
            c.send(Cmd::RenameSpeaker(
                id.to_string(),
                label.to_string(),
                name.to_string(),
            ));
        });
    }
    {
        let c = ctl.clone();
        state.on_play_from(move |id, at| {
            let Some(m) = find(&c, &id) else { return };
            let tracks = vec![m.audio_path(), m.system_audio_path()];
            // Start a moment early, so the first word isn't clipped.
            if let Err(e) = crate::player::play(&m.id, tracks, (at - 0.4).max(0.0)) {
                c.toast(crate::engine::ToastKind::Error, e);
            }
            refresh_playback(&c);
        });
    }
    state.on_stop_playback(crate::player::stop);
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
        state.on_ask_all(move |question| {
            let q = question.trim().to_string();
            if !q.is_empty() {
                let folder = c.state().get_folder_filter().to_string();
                c.send(Cmd::AskAll(q, folder));
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_clear_all_chat(move || c.send(Cmd::ClearAllChat));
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
        state.on_share_meeting(move |id, kind| {
            let Some(m) = find(&c, &id) else { return };
            if kind == "slack" {
                c.copy(&m.to_slack());
                return;
            }
            // A draft in your mail app, to the invited people; nothing is sent.
            let (subject, body) = m.to_email();
            let to = m.attendee_emails().join(",");
            let mut url = format!(
                "mailto:{}?subject={}&body={}",
                to,
                storage::url_encode(&subject),
                storage::url_encode(&body)
            );
            // Windows cuts long mailto links, so long notes go via the clipboard.
            if url.len() > 1800 {
                c.copy(&body);
                url = format!(
                    "mailto:{}?subject={}&body={}",
                    to,
                    storage::url_encode(&subject),
                    storage::url_encode("The notes are on your clipboard: paste them here.")
                );
            }
            if let Err(e) = open::that(&url) {
                c.toast(
                    crate::engine::ToastKind::Error,
                    format!("Couldn't open your mail app: {e}"),
                );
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

fn segment_row(s: &Segment, name: &str) -> SegmentRow {
    SegmentRow {
        time: storage::clock(s.start).into(),
        speaker: name.into(),
        me: s.speaker == "Me",
        text: s.text.as_str().into(),
        start: s.start,
        end: s.end,
    }
}

/// Playback bar: what's playing in the open meeting, and where.
pub(super) fn refresh_playback(ctl: &Ctl) {
    let state = ctl.app.global::<AppState>();
    let open = state.get_selected_meeting();
    match crate::player::status().filter(|(id, _, _)| *id == open.as_str()) {
        Some((_, at, total)) => {
            state.set_playing(true);
            state.set_play_at(at);
            state.set_play_label(
                format!("{} / {}", storage::clock(at), storage::clock(total)).into(),
            );
        }
        None if state.get_playing() => {
            state.set_playing(false);
            state.set_play_at(-1.0);
        }
        None => {}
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
                l.segments
                    .iter()
                    .map(|s| segment_row(s, &s.speaker))
                    .collect::<Vec<_>>(),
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

/// Which heading a meeting goes under in the list ("Today", "Earlier this
/// week", "October 2026") and a short time for its row ("9:00", "Friday").
/// Meeting ids are their start time, e.g. "2026-11-17_090000".
fn day_group(id: &str, started_at: &str) -> (String, String) {
    let Ok(t) =
        chrono::NaiveDateTime::parse_from_str(id.get(..17).unwrap_or(id), "%Y-%m-%d_%H%M%S")
    else {
        return (String::new(), started_at.to_string());
    };
    let today = chrono::Local::now().date_naive();
    let time = t.format("%H:%M").to_string();
    match (today - t.date()).num_days() {
        0 => ("Today".into(), time),
        1 => ("Yesterday".into(), time),
        2..=6 => ("Earlier this week".into(), t.format("%A").to_string()),
        _ => (
            t.format("%B %Y").to_string(),
            t.format("%-d %b").to_string(),
        ),
    }
}

/// "Today", "Yesterday", "Friday" or "3 Nov", for a meeting's to-dos.
fn short_day(id: &str, started_at: &str) -> String {
    let (group, when) = day_group(id, started_at);
    if group == "Today" || group == "Yesterday" {
        group
    } else {
        when
    }
}

pub(super) fn refresh(ctl: &Ctl, settings: &Settings) {
    let state = ctl.app.global::<AppState>();
    {
        let s = ctl.engine.shared.lock();
        let (text, title) = match (&s.starting_event, &s.detected_call) {
            (Some(t), _) => (format!("“{t}” is starting. Take notes?"), t.clone()),
            (None, Some(app)) => (
                format!("Looks like a {app} call. Take notes?"),
                String::new(),
            ),
            (None, None) => (String::new(), String::new()),
        };
        state.set_detected_call(if text.is_empty() { "" } else { "1" }.into());
        state.set_call_text(text.into());
        state.set_call_title(title.into());

        // Coming up: what's on now and the next few, today and tomorrow.
        let now = chrono::Local::now().naive_local();
        let soon = now + chrono::Duration::hours(36);
        let rows: Vec<EventRow> = s
            .calendar
            .iter()
            .filter(|e| e.end > now && e.start < soon)
            .take(5)
            .map(|e| EventRow {
                title: e.title.as_str().into(),
                when: e.when(now).into(),
                people: people_line(&e.attendees).into(),
                now: e.is_current(now),
            })
            .collect();
        state.set_calendar_error(s.calendar_error.clone().unwrap_or_default().into());

        // Your to-dos: every open task in any meeting's notes, newest first.
        let done_here = ctl.st.borrow().todos_done.clone();
        let todos: Vec<TodoRow> = s
            .meetings
            .iter()
            .flat_map(|m| {
                let notes = m.notes.as_deref().unwrap_or("");
                markdown::lines(notes)
                    .into_iter()
                    .enumerate()
                    .filter(|(i, l)| {
                        l.kind == 5
                            || (l.kind == 6 && done_here.contains(&(m.id.clone(), *i as i32)))
                    })
                    .map(|(i, l)| TodoRow {
                        done: l.kind == 6,
                        meeting: m.id.as_str().into(),
                        title: m.title.as_str().into(),
                        when: short_day(&m.id, &m.started_at).into(),
                        line: i as i32,
                        text: l.text,
                    })
                    .collect::<Vec<_>>()
            })
            .take(40)
            .collect();
        let todos_open = todos.iter().filter(|t| !t.done).count() as i32;
        drop(s);
        let mut st = ctl.st.borrow_mut();
        st.lists.events.set(rows, |v| state.set_events(v));
        state.set_todos_open(todos_open);
        st.lists.todos.set(todos, |v| state.set_todos(v));
    }
    refresh_live(ctl, settings);

    // ---- List ----
    let query = state.get_meeting_search().trim().to_string();
    let mut folder = state.get_folder_filter().to_string();
    let (total, rows): (usize, Vec<MeetingRow>) = {
        let s = ctl.engine.shared.lock();
        let mut folders: Vec<String> = s
            .meetings
            .iter()
            .map(|m| m.folder.clone())
            .filter(|f| !f.is_empty())
            .collect();
        folders.sort_by_key(|f| f.to_lowercase());
        folders.dedup();
        if !folder.is_empty() && !folders.contains(&folder) {
            // Its last meeting moved out: show everything again.
            folder.clear();
            state.set_folder_filter(SharedString::new());
        }
        ctl.st
            .borrow_mut()
            .lists
            .folders
            .set(folders.iter().map(SharedString::from).collect(), |v| {
                state.set_folders(v)
            });
        let rows = s
            .meetings
            .iter()
            .filter(|m| folder.is_empty() || m.folder == folder)
            .filter(|m| query.is_empty() || m.matches(&query))
            .map(|m| {
                let (group, when) = day_group(&m.id, &m.started_at);
                MeetingRow {
                    id: m.id.as_str().into(),
                    title: m.title.as_str().into(),
                    sub: if m.folder.is_empty() || !folder.is_empty() {
                        format!("{when} · {}", storage::duration_label(m.duration_secs))
                    } else {
                        format!(
                            "{when} · {} · {}",
                            storage::duration_label(m.duration_secs),
                            m.folder
                        )
                    }
                    .into(),
                    group: group.into(),
                    has_notes: m.notes.is_some(),
                }
            })
            .collect();
        (s.meetings.len(), rows)
    };
    state.set_meeting_total(total as i32);

    // Nothing selected shows the start page (coming up, start a meeting).
    // A selection that left the list (deleted, filtered out) goes back there.
    let mut selected = state.get_selected_meeting();
    if !selected.is_empty() && !rows.iter().any(|r| r.id == selected) {
        selected = SharedString::new();
        state.set_selected_meeting(selected.clone());
    }
    ctl.st
        .borrow_mut()
        .lists
        .meetings
        .set(rows, |m| state.set_meetings(m));

    // ---- Asking across all meetings ----
    let (all_chat, all_asking) = {
        let s = ctl.engine.shared.lock();
        (chat_rows(&s.all_chat, Some(&s.meetings)), s.asking_all)
    };
    state.set_all_asking(all_asking);
    {
        let key: Vec<SharedString> = all_chat.iter().map(|c| c.text.clone()).collect();
        let mut st = ctl.st.borrow_mut();
        if st.all_chat_key != key {
            st.all_chat_key = key;
            state.set_all_chat(model(all_chat));
        }
    }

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
        // Where it's filed, when, how long, and who was there.
        meta: {
            let mut parts = vec![];
            if !m.folder.is_empty() {
                parts.push(m.folder.clone());
            }
            parts.push(m.started_at.clone());
            parts.push(storage::duration_label(m.duration_secs));
            if !m.attendees.is_empty() {
                parts.push(format!("With {}", short_people(&m.attendees)));
            }
            parts.join(" · ")
        }
        .into(),
        has_notes: m.notes.is_some(),
        notes_edited: m.notes_edited && m.notes.is_some(),
        template_label: templates::name_for(&m.template).into(),
        template_index: template_index(&template),
        has_recording: m.audio_path().is_file() || m.system_audio_path().is_file(),
        retranscribe_hint: String::from("Wrong words? More › Re-transcribe").into(),
        busy,
        asking,
        my_notes: m.my_notes.as_str().into(),
        notes: m.notes.as_deref().unwrap_or("").into(),
        has_chat: !m.chat.is_empty(),
        folder: m.folder.as_str().into(),
    });
    state.set_detail_template(template_index(&template));
    state.set_has_detail(true);

    let notes = m.notes.as_deref().map(markdown::lines).unwrap_or_default();
    let my_notes = if m.my_notes.trim().is_empty() {
        Vec::new()
    } else {
        markdown::lines(&m.my_notes)
    };
    let find = state.get_transcript_search().trim().to_lowercase();
    let transcript: Vec<SegmentRow> = m
        .segments
        .iter()
        .filter(|s| find.is_empty() || s.text.to_lowercase().contains(&find))
        .map(|s| segment_row(s, m.speaker_name(&s.speaker)))
        .collect();
    let speakers: Vec<SpeakerRow> = m
        .speakers()
        .into_iter()
        .map(|label| SpeakerRow {
            name: m.speaker_name(&label).into(),
            me: label == "Me",
            label: label.into(),
        })
        .collect();
    if state.get_speakers().iter().ne(speakers.iter().cloned()) {
        state.set_speakers(model(speakers));
    }
    let names = attendee_names(&m.attendees);
    if state.get_attendee_names().iter().ne(names.iter().cloned()) {
        state.set_attendee_names(model(names));
    }
    let chat = chat_rows(&m.chat, None);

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

/// Names to offer when naming a speaker: each invited person's first name
/// ("dana@acme.com" becomes "Dana"), plus "Everyone else" when there are several.
fn attendee_names(attendees: &[String]) -> Vec<SharedString> {
    let names: Vec<String> = attendees
        .iter()
        .map(|a| {
            let a = a.trim();
            match a.split_once('@') {
                Some((local, _)) => {
                    let first = local.split(['.', '_', '-']).next().unwrap_or(local);
                    let mut c = first.chars();
                    c.next()
                        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                        .unwrap_or_default()
                }
                None => a.to_string(),
            }
        })
        .filter(|n| !n.is_empty())
        .take(6)
        .collect();
    let mut out: Vec<SharedString> = names
        .iter()
        .map(|n| n.split_whitespace().next().unwrap_or(n).into())
        .collect();
    if names.len() > 1 {
        out.push("Everyone else".into());
    }
    out
}

#[cfg(test)]
mod attendee_tests {
    #[test]
    fn names_from_attendees() {
        let n = super::attendee_names(&["Priya Natarajan".into(), "dana.w@acme.com".into()]);
        let n: Vec<&str> = n.iter().map(|s| s.as_str()).collect();
        assert_eq!(n, ["Priya", "Dana", "Everyone else"]);
        assert!(super::attendee_names(&[]).is_empty());
    }
}
