//! Demo mode (`UTTER_DEMO=1`): Utter runs on its own data folder
//! (`Utter-demo` next to the real one) filled with sample meetings, folders,
//! chats, dictation history and a calendar, so every screen can be seen and
//! tried without real recordings or an AI key. AI replies are canned.
//! Speech models are shared with the real folder; nothing real is touched.

use crate::config::{self, Settings, Snippet, SttProvider, WritingStyle};
use crate::llm::ChatMsg;
use crate::storage::{self, Dictation, Meeting};
use crate::transcribe::Segment;
use chrono::{Duration, Local, NaiveDateTime, Timelike};

/// Is Utter running in demo mode?
pub fn on() -> bool {
    std::env::var("UTTER_DEMO").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// Fills the demo folder the first time, and refreshes the sample calendar
/// (its events are relative to now) on every start.
pub fn seed() {
    if !on() {
        return;
    }
    let ics = config::data_dir().join("demo-calendar.ics");
    let _ = std::fs::write(&ics, calendar(Local::now().naive_local()));
    if storage::load_meetings().is_empty() {
        for m in meetings() {
            let _ = storage::save_meeting(&m);
        }
        storage::save_history(&history());
        let mut s = Settings::load();
        s.onboarded = true;
        s.stt_provider = SttProvider::Local;
        s.stt_model = "ggml-base.en.bin".into();
        s.calendar_url = ics.to_string_lossy().into_owned();
        s.vocabulary = "Priya, Acme Cloud, Kubernetes, PostgreSQL, OKRs, prio -> Priya".into();
        s.snippets = vec![Snippet {
            trigger: "my calendar link".into(),
            text: "https://cal.com/sam/30min".into(),
        }];
        let _ = s.save();
    }
    // A quiet placeholder recording, so playback can be tried.
    for m in storage::load_meetings() {
        if !m.segments.is_empty() && !m.audio_path().is_file() {
            write_hum(&m);
        }
    }
}

/// A canned AI reply, chosen by what was asked.
pub fn reply(system: &str, messages: &[ChatMsg]) -> Result<String, String> {
    // Long enough to see the "thinking" state.
    std::thread::sleep(std::time::Duration::from_millis(900));
    let last = messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.text.clone())
        .unwrap_or_default();
    let reply = if system.contains("short, specific title") {
        "Pricing review with Acme".to_string()
    } else if system.contains("excellent meeting notes") {
        notes_for(&last)
    } else if system.contains("user's meetings") {
        format!(
            "Here's what I found for “{}”:\n\n- **Acme pricing review** (Monday): you promised Dana a revised quote with the 3-year discount by **Friday**.\n- **1:1 with Priya** (Tuesday): you agreed to review her OKR draft before Thursday's planning.\n- **Weekly team sync** (Wednesday): you'll own the Postgres upgrade runbook.\n\n*Demo mode: this is a sample answer.*",
            last.trim()
        )
    } else if system.contains("questions about a meeting") {
        // Quote three lines of this meeting's transcript, with their times.
        let points: Vec<String> = system
            .split("## Transcript")
            .nth(1)
            .unwrap_or("")
            .lines()
            .filter_map(|l| {
                let (time, rest) = l.trim().strip_prefix('[')?.split_once("] ")?;
                let (who, said) = rest.split_once(": ").unwrap_or(("Someone", rest));
                Some(format!("- **{who}:** {said} [{time}]"))
            })
            .skip(1)
            .step_by(2)
            .take(3)
            .collect();
        format!(
            "{}\n\n*Demo mode: this is a sample answer.*",
            if points.is_empty() {
                "That isn't in this meeting.".to_string()
            } else {
                points.join("\n")
            }
        )
    } else {
        // Polishing and voice commands: give the text back, tidied.
        let text = last.rsplit("Text:\n").next().unwrap_or(&last).trim();
        text.to_string()
    };
    Ok(reply)
}

/// Sample notes built from the meeting's own title and transcript.
fn notes_for(request: &str) -> String {
    let title = request
        .lines()
        .find_map(|l| l.strip_prefix("Meeting title: "))
        .unwrap_or("this meeting");
    let said: Vec<&str> = request
        .split("Transcript:")
        .nth(1)
        .unwrap_or("")
        .lines()
        .map(|l| l.split_once(": ").map_or(l, |(_, t)| t).trim())
        .filter(|l| !l.is_empty())
        .take(4)
        .collect();
    let mut out =
        format!("## Summary\nA short sample summary of {title} (demo mode).\n\n## Key points\n");
    for l in &said {
        out.push_str(&format!("- {l}\n"));
    }
    out.push_str("\n## Action items\n- [ ] Follow up on the points above\n");
    out
}

/// Soft tones where people speak (a different pitch per speaker), silence between.
fn write_hum(m: &Meeting) {
    const RATE: u32 = 16_000;
    let end = m.segments.iter().map(|s| s.end).fold(0.0, f32::max) + 1.0;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let Ok(mut w) = hound::WavWriter::create(m.audio_path(), spec) else {
        return;
    };
    for i in 0..(end * RATE as f32) as usize {
        let t = i as f32 / RATE as f32;
        let pitch = m
            .segments
            .iter()
            .find(|s| t >= s.start && t < s.end - 0.5)
            .map(|s| if s.speaker == "Me" { 330.0 } else { 262.0 });
        let v = pitch.map_or(0.0, |f| {
            (t * f * std::f32::consts::TAU).sin() * 0.04 * (1.0 + (t * 3.0).sin()) / 2.0
        });
        let _ = w.write_sample((v * i16::MAX as f32) as i16);
    }
    let _ = w.finalize();
}

fn seg(start: f32, speaker: &str, text: &str) -> Segment {
    Segment {
        start,
        end: start + 6.0,
        text: text.into(),
        speaker: speaker.into(),
    }
}

fn chat(pairs: &[(&str, &str)]) -> Vec<ChatMsg> {
    pairs
        .iter()
        .map(|(role, text)| ChatMsg {
            role: role.to_string(),
            text: text.to_string(),
        })
        .collect()
}

const NOTES_ACME: &str = "## Summary\nAcme is ready to move to the annual plan if the 3-year discount is written into the quote. Security review is the last blocker.\n\n## Decisions\n- Offer the 3-year plan at 18% off list.\n- Keep onboarding support included for the first 90 days.\n\n## Action items\n- [ ] **You:** send the revised quote to Dana by Friday\n- [ ] **Marco:** confirm SOC 2 report dates\n- [ ] **Dana:** loop in procurement next week\n\n## Open questions\n- Do they need SSO on day one, or in the second quarter?";

fn meetings() -> Vec<Meeting> {
    let now = Local::now();
    let at = |days: i64, h: u32, m: u32| {
        let t = (now - Duration::days(days))
            .with_hour(h)
            .and_then(|t| t.with_minute(m))
            .and_then(|t| t.with_second(0))
            .unwrap_or(now);
        // Never in the future: a meeting "today" later than now moves to
        // an hour ago.
        let t = if t > now {
            now - Duration::minutes(60 + i64::from(h))
        } else {
            t
        };
        (
            t.format("%Y-%m-%d_%H%M%S").to_string(),
            t.format("%a %-d %b %Y, %H:%M").to_string(),
        )
    };
    let make = |days, h, m, title: &str, folder: &str, people: &[&str], secs: f32| {
        let (id, started_at) = at(days, h, m);
        Meeting {
            id,
            title: title.into(),
            started_at,
            duration_secs: secs,
            engine: "On-device Whisper · base.en".into(),
            template: "general".into(),
            attendees: people.iter().map(|p| p.to_string()).collect(),
            folder: folder.into(),
            has_system_audio: true,
            ..Default::default()
        }
    };

    let mut acme = make(
        2,
        10,
        0,
        "Acme pricing review",
        "Acme",
        &["Dana Whitfield", "Marco Ruiz"],
        1860.0,
    );
    acme.template = "customer_call".into();
    acme.segments = vec![
        seg(
            0.0,
            "Them",
            "Thanks for making time. We looked at the proposal over the weekend.",
        ),
        seg(
            7.0,
            "Me",
            "Great. Where did you land on the annual versus the three-year plan?",
        ),
        seg(
            14.0,
            "Them",
            "Three years works if the discount is in writing. Procurement will ask.",
        ),
        seg(
            22.0,
            "Me",
            "Makes sense. I can put eighteen percent off list in the quote and send it by Friday.",
        ),
        seg(
            31.0,
            "Them",
            "Perfect. The other thing is security review. We need your SOC 2 report.",
        ),
        seg(
            39.0,
            "Me",
            "Marco, can you confirm the dates on the new report?",
        ),
        seg(44.0, "Them", "Yes, I'll check with our auditor today."),
        seg(50.0, "Them", "And will SSO be ready on day one, or later?"),
        seg(
            57.0,
            "Me",
            "Let me confirm that and get back to you with the quote.",
        ),
    ];
    acme.notes = Some(NOTES_ACME.into());
    acme.my_notes = "- 3yr ok if discount in writing\n- SOC2 dates → Marco\n- SSO day one??".into();
    acme.chat = chat(&[
        ("user", "What did I promise Dana?"),
        (
            "assistant",
            "- A revised quote with **18% off list** for the 3-year plan, by **Friday**.\n- An answer on whether **SSO** is ready on day one.",
        ),
    ]);

    let mut acme2 = make(
        9,
        15,
        30,
        "Acme kickoff",
        "Acme",
        &["Dana Whitfield"],
        2400.0,
    );
    acme2.segments = vec![
        seg(
            0.0,
            "Them",
            "We're mostly on spreadsheets today, and it's slowing the team down.",
        ),
        seg(8.0, "Me", "Got it. Who would use this day to day?"),
        seg(14.0, "Them", "About forty people across ops and finance."),
    ];
    acme2.notes = Some("## Summary\nAcme's ops and finance teams (about 40 people) want off spreadsheets.\n\n## Next steps\n- [ ] **You:** send a proposal with annual and 3-year options".into());

    let mut priya = make(
        1,
        11,
        30,
        "1:1 with Priya",
        "Team",
        &["Priya Natarajan"],
        1500.0,
    );
    priya.template = "one_on_one".into();
    priya.segments = vec![
        seg(0.0, "Me", "How's the OKR draft coming along?"),
        seg(
            5.0,
            "Them",
            "Nearly done. Could you review it before Thursday's planning?",
        ),
        seg(12.0, "Me", "Yes, I'll read it tomorrow morning."),
        seg(
            18.0,
            "Them",
            "Also, I'd like to lead the Kubernetes migration next quarter.",
        ),
    ];
    priya.notes = Some("## Summary\nPriya's OKR draft is nearly done; she wants to lead the Kubernetes migration.\n\n## Action items\n- [ ] **You:** review Priya's OKR draft before Thursday\n- [ ] **Priya:** share a one-page migration plan".into());

    let mut sync = make(
        0,
        9,
        30,
        "Weekly team sync",
        "Team",
        &["Priya Natarajan", "Marco Ruiz", "Lee Chen"],
        1320.0,
    );
    sync.template = "standup".into();
    sync.segments = vec![
        seg(
            0.0,
            "Speaker 1",
            "Release is on track for Thursday. QA signed off on the billing fixes last night.",
        ),
        seg(7.0, "Me", "Great. Any blockers on the migration side?"),
        seg(
            11.0,
            "Speaker 2",
            "Postgres 16 is the big one. We need a runbook before we touch production.",
        ),
        seg(
            18.0,
            "Me",
            "I'll take the Postgres upgrade runbook. Draft by Monday.",
        ),
        seg(
            24.0,
            "Speaker 1",
            "Lee is out Friday, so let's do the demo Wednesday.",
        ),
        seg(
            30.0,
            "Speaker 1",
            "Marco, can you check the flaky retry test before then? It failed twice this week.",
        ),
        seg(
            37.0,
            "Speaker 2",
            "Yes, I think it's a timeout in the billing worker. I'll pair with Priya on it.",
        ),
        seg(
            44.0,
            "Me",
            "Let's also decide on the on-call rotation. Two weeks each?",
        ),
        seg(
            50.0,
            "Speaker 1",
            "Two weeks works. Priya starts, then Marco.",
        ),
        seg(56.0, "Me", "Done. I'll update the calendar."),
    ];
    // Told apart by voice (src/speakers.rs); one already renamed.
    sync.speaker_names
        .insert("Speaker 1".into(), "Priya".into());
    sync.notes = Some("## Updates\n- Release on track for Thursday; QA signed off on the billing fixes.\n- Postgres 16 upgrade is the main migration risk: no production changes without a runbook.\n- The flaky retry test failed twice this week, likely a timeout in the billing worker.\n\n## Decisions\n- Demo moves to **Wednesday** (Lee is out Friday).\n- On-call rotation is two weeks each: Priya first, then Marco.\n\n## Action items\n- [ ] **You:** write the PostgreSQL upgrade runbook (draft by Monday)\n- [ ] **Marco + Priya:** fix the flaky retry test before the demo\n- [ ] **You:** put the on-call rotation in the calendar".into());

    let mut interview = make(
        4,
        14,
        0,
        "Interview: senior backend engineer",
        "Hiring",
        &["Jordan Blake"],
        2700.0,
    );
    interview.template = "interview".into();
    interview.segments = vec![
        seg(0.0, "Me", "Tell me about a system you scaled."),
        seg(
            6.0,
            "Them",
            "I moved our billing service from a single Postgres to a sharded setup.",
        ),
    ];
    interview.notes = Some("## Strengths\n- Clear on sharding trade-offs\n\n## Concerns\n- Little on-call experience\n\n## Recommendation\nLean hire; follow up on incident handling.".into());

    // One without AI notes yet, and no folder, to show those states.
    let mut idea = make(0, 16, 45, "Product ideas", "", &[], 420.0);
    idea.auto_title = false;
    idea.segments = vec![
        seg(
            0.0,
            "Me",
            "What if the meeting notes could be shared as a link?",
        ),
        seg(
            6.0,
            "Me",
            "And a weekly digest of action items every Monday.",
        ),
    ];
    idea.my_notes = "share link, weekly digest".into();

    vec![acme, acme2, priya, sync, interview, idea]
}

fn history() -> Vec<Dictation> {
    let now = Local::now();
    type Item<'a> = (i64, &'a str, &'a str, WritingStyle, Option<&'a str>);
    let items: [Item; 9] = [
        (
            3,
            "Slack",
            "Sounds good, let's ship the onboarding changes on Thursday.",
            WritingStyle::Clean,
            None,
        ),
        (
            12,
            "Outlook",
            "Hi Dana,\n\nThanks for the call today. I'll send the revised quote with the three-year discount by Friday.\n\nBest,\nSam",
            WritingStyle::Email,
            None,
        ),
        (
            25,
            "Code",
            "Fix flaky retry in the billing worker",
            WritingStyle::Commit,
            None,
        ),
        (
            47,
            "ChatGPT",
            "Summarise this PostgreSQL slow-query log and suggest the three most useful indexes. Output a table.",
            WritingStyle::Prompt,
            None,
        ),
        (
            95,
            "Notion",
            "Priya will lead the Kubernetes migration next quarter.",
            WritingStyle::Clean,
            None,
        ),
        (
            180,
            "Slack",
            "Could you take a look at the OKR doc before planning?",
            WritingStyle::Clean,
            Some("make this friendlier"),
        ),
        (
            300,
            "Notepad",
            "Groceries: oat milk, coffee, lemons.",
            WritingStyle::Verbatim,
            None,
        ),
        (
            1500,
            "Outlook",
            "Running five minutes late, start without me.",
            WritingStyle::Clean,
            None,
        ),
        (
            2900,
            "Discord",
            "gg, same time tomorrow?",
            WritingStyle::Verbatim,
            None,
        ),
    ];
    items
        .iter()
        .map(|(mins_ago, app, text, style, command)| {
            let t = now - Duration::minutes(*mins_ago);
            Dictation {
                id: t.timestamp_millis(),
                at: t.format("%Y-%m-%d %H:%M").to_string(),
                raw: text.to_lowercase().replace(['.', ','], ""),
                text: text.to_string(),
                style: *style,
                secs: (text.split_whitespace().count() as f32 / 2.5).max(1.5),
                engine: "On-device Whisper · base.en".into(),
                app: Some(app.to_string()),
                command: command.map(str::to_string),
            }
        })
        .collect()
}

/// An .ics with a meeting about to start (so the "starting" banner shows),
/// two later today or tomorrow, and a weekly standup.
fn calendar(now: NaiveDateTime) -> String {
    let fmt = |t: NaiveDateTime| t.format("%Y%m%dT%H%M%S").to_string();
    let event = |uid: &str, title: &str, start: NaiveDateTime, mins: i64, extra: &str| {
        format!(
            "BEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:{title}\r\nDTSTART:{}\r\nDTEND:{}\r\n{extra}END:VEVENT\r\n",
            fmt(start),
            fmt(start + Duration::minutes(mins))
        )
    };
    let soon = now + Duration::minutes(1);
    let later = now + Duration::hours(3);
    let tomorrow = (now + Duration::days(1))
        .with_hour(10)
        .and_then(|t| t.with_minute(0))
        .unwrap_or(now);
    let standup = (now + Duration::days(2))
        .with_hour(9)
        .and_then(|t| t.with_minute(30))
        .unwrap_or(now);
    let mut s = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Utter//Demo//EN\r\n");
    s += &event(
        "d1",
        "Acme security review",
        soon,
        30,
        "ATTENDEE;CN=Dana Whitfield:mailto:dana@example.com\r\nATTENDEE;CN=Marco Ruiz:mailto:marco@example.com\r\nLOCATION:https://meet.google.com/abc-defg-hij\r\n",
    );
    s += &event(
        "d2",
        "Design review",
        later,
        45,
        "ATTENDEE;CN=Lee Chen:mailto:lee@example.com\r\n",
    );
    s += &event(
        "d3",
        "1:1 with Priya",
        tomorrow,
        30,
        "ATTENDEE;CN=Priya Natarajan:mailto:priya@example.com\r\n",
    );
    s += &event(
        "d4",
        "Weekly team sync",
        standup,
        25,
        "RRULE:FREQ=WEEKLY;COUNT=6\r\n",
    );
    s += "END:VCALENDAR\r\n";
    s
}
