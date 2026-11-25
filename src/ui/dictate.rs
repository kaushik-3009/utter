//! Home page: the big record button, live status, writing style, last result.

use super::{AppState, Ctl, Stat};
use crate::config::{HotkeyMode, Settings, SttProvider, WritingStyle};
use crate::engine::{Cmd, Phase};
use crate::storage::Dictation;
use crate::{hotkey, models, textproc, transcribe};
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;

pub(super) fn wire(ctl: &Rc<Ctl>) {
    let state = ctl.app.global::<AppState>();
    {
        let c = ctl.clone();
        state.on_toggle_dictation(move || c.send(Cmd::ToggleDictation));
    }
    {
        let c = ctl.clone();
        state.on_cancel_dictation(move || c.send(Cmd::CancelDictation));
    }
    {
        let c = ctl.clone();
        state.on_download_base(move || {
            let file = "ggml-base.en.bin";
            c.send(Cmd::Download {
                url: models::catalog_url(file),
                file: file.into(),
            });
            c.update_settings(|s| {
                s.stt_provider = SttProvider::Local;
                s.stt_model = file.into();
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_download_current(move || {
            let file = c.settings().stt_model;
            c.send(Cmd::Download {
                url: models::catalog_url(&file),
                file,
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_finish_onboarding(move || c.update_settings(|s| s.onboarded = true));
    }
}

pub(super) fn refresh(ctl: &Ctl, settings: &Settings) {
    let state = ctl.app.global::<AppState>();
    let (history_stats, last, downloading_base, downloading_current) = {
        let s = ctl.engine.shared.lock();
        (
            Stats::from(&s.history),
            s.last.clone(),
            s.downloads.contains_key("ggml-base.en.bin"),
            s.downloads.contains_key(&settings.stt_model),
        )
    };

    // ---- Hero texts ----
    state.set_idle_line(
        match settings.hotkey_mode {
            HotkeyMode::Hold => "Hold it, talk, let go. It's typed wherever your cursor is.",
            HotkeyMode::Toggle => "Press it once to start, again when you're done.",
        }
        .into(),
    );
    let phase = ctl.engine.shared.lock().phase;
    let (line, sub) = match phase {
        Phase::Polishing => (
            "Tidying it up…".to_string(),
            format!("{} · {}", settings.style.label(), settings.llm_model),
        ),
        _ => ("Writing it down…".to_string(), settings.stt_label()),
    };
    state.set_working_line(line.into());
    state.set_working_sub(sub.into());

    // ---- Welcome ----
    // Ready when the model you use is here (tiny, small…), not only Base,
    // or when a cloud service does the listening.
    let have_model =
        settings.stt_provider != SttProvider::Local || models::is_downloaded(&settings.stt_model);
    state.set_welcome_model(
        if have_model {
            format!("{}. Ready to go.", settings.stt_label())
        } else {
            "Whisper Base, 142 MB. Runs on this computer and works offline.".to_string()
        }
        .into(),
    );
    state.set_base_model(if have_model || models::is_downloaded("ggml-base.en.bin") {
        2
    } else if downloading_base {
        1
    } else {
        0
    });
    state.set_welcome_perms(
        if cfg!(target_os = "macos") {
            "macOS asks for the microphone the first time. To paste into other apps, allow Utter under Privacy & Security → Accessibility."
        } else {
            "Windows asks for the microphone the first time you record. Utter only listens while you hold the shortcut."
        }
        .into(),
    );
    state.set_welcome_try(
        format!(
            "Hold {} anywhere, speak, and let go: your words appear where the cursor is. Later, select text and hold {} to change it by voice.",
            hotkey::pretty(&settings.hotkey),
            hotkey::pretty(&settings.command_hotkey)
        )
        .into(),
    );

    // ---- A clear, fixable message when the chosen engine can't work yet ----
    let warning: Option<String> = match settings.stt_provider {
        SttProvider::Local if !transcribe::local_available() => Some(
            "This build doesn't include on-device Whisper. Pick a cloud engine under Speech & AI."
                .into(),
        ),
        SttProvider::Local if !models::is_downloaded(&settings.stt_model) => {
            if downloading_current {
                None // the Models page shows the progress
            } else {
                Some(format!(
                    "The model “{}” isn't downloaded yet.",
                    settings.stt_model
                ))
            }
        }
        SttProvider::Local | SttProvider::Custom | SttProvider::Phonon => None,
        p if settings.stt_key().trim().is_empty() => Some(format!(
            "{} needs an API key. Add it in Settings → API keys.",
            p.label()
        )),
        _ => None,
    };
    // The welcome card already covers a missing model before onboarding.
    let warning =
        warning.filter(|_| settings.onboarded || settings.stt_provider != SttProvider::Local);
    state.set_engine_warning(warning.unwrap_or_default().into());
    state.set_engine_warning_download(
        settings.stt_provider == SttProvider::Local
            && transcribe::local_available()
            && !models::is_downloaded(&settings.stt_model)
            && models::CATALOG.iter().any(|m| m.file == settings.stt_model),
    );

    // ---- Writing style ----
    // The chosen tone's description; with AI polish off you get Verbatim.
    let hint = if settings.polish {
        settings.style.hint().to_string()
    } else {
        format!(
            "{} Pick another tone and AI tidies your words to match.",
            WritingStyle::Verbatim.hint()
        )
    };
    state.set_style_hint(hint.into());
    let smart = if settings.polish && settings.app_aware && !settings.app_rules.is_empty() {
        // "Clean in Slack, Discord; Email in Mail, Outlook", not one line per app.
        let mut groups: Vec<(WritingStyle, Vec<String>)> = Vec::new();
        for r in &settings.app_rules {
            let app = title_case(&r.app);
            match groups.iter_mut().find(|(s, _)| *s == r.style) {
                Some((_, apps)) => apps.push(app),
                None => groups.push((r.style, vec![app])),
            }
        }
        let parts: Vec<String> = groups
            .iter()
            .take(3)
            .map(|(style, apps)| {
                let more = if apps.len() > 3 { ", …" } else { "" };
                let shown = apps[..apps.len().min(3)].join(", ");
                format!("{} in {shown}{more}", style.label())
            })
            .collect();
        format!("The tone follows the app you're in: {}.", parts.join("; "))
    } else {
        String::new()
    };
    state.set_smart_hint(smart.into());
    let needs_llm = if settings.polish
        && settings.style != WritingStyle::Verbatim
        && !settings.llm_ready()
    {
        // "an OpenRouter key", "a Groq key".
        let label = settings.llm_provider.label();
        let key = if label.starts_with(['A', 'E', 'I', 'O', 'U']) {
            format!("an {label} key")
        } else {
            format!("a {label} key")
        };
        if settings.style == WritingStyle::Clean {
            format!(
                "Without an AI service, Utter tidies on this computer: ums and repeated words go. Add {key} for the full tone.",
            )
        } else {
            format!(
                "Without an AI service, Utter only tidies on this computer (ums and repeated words go). Add {key} for this tone.",
            )
        }
    } else {
        String::new()
    };
    state.set_needs_llm(needs_llm.into());

    // ---- Stats ----
    let st = history_stats;
    let stats = if st.total_words > 0 {
        let wpm = if st.wpm > 0.0 {
            format!("{:.0}", st.wpm)
        } else {
            "–".into()
        };
        let saved = if st.minutes_saved >= 60.0 {
            format!("{:.1} h", st.minutes_saved / 60.0)
        } else {
            format!("{:.0} min", st.minutes_saved)
        };
        vec![
            stat(st.today_words.to_string(), "words today"),
            stat(st.week_words.to_string(), "this week"),
            stat(wpm, "words per minute"),
            stat(saved, "saved vs typing"),
        ]
    } else {
        Vec::new()
    };
    ctl.st
        .borrow_mut()
        .lists
        .stats
        .set(stats, |m| state.set_stats(m));
    state.set_today(chrono::Local::now().format("%A, %-d %B").to_string().into());
    state.set_stats_line(stats_line(&st).into());
    state.set_streak(if st.streak > 1 {
        format!("{}-day streak", st.streak).into()
    } else {
        SharedString::new()
    });

    // ---- Last result ----
    match last {
        Some(d) => {
            state.set_has_last(true);
            state.set_last_title(
                if d.command.is_some() {
                    "Latest edit by voice"
                } else {
                    "Latest"
                }
                .into(),
            );
            let mut meta = short_when(&d.at);
            if let Some(app) = &d.app {
                meta.push_str(&format!(" in {}", title_case(app)));
            }
            meta.push_str(&format!(" · {}", d.style.label()));
            state.set_last_meta(meta.into());
            state.set_last_command(d.command.clone().unwrap_or_default().into());
            state.set_last_text(d.text.as_str().into());
            state.set_last_raw(if d.command.is_none() && d.raw != d.text {
                d.raw.as_str().into()
            } else {
                SharedString::new()
            });
        }
        None => state.set_has_last(false),
    }
}

/// "You've said 1,240 words today, about 25 minutes of typing saved."
fn stats_line(st: &Stats) -> String {
    if st.total_words == 0 {
        return String::new();
    }
    let saved = match crate::storage::time_saved(st.minutes_saved) {
        Some(t) => format!("{t} of typing saved"),
        None => "every one of them typed for you".to_string(),
    };
    let mut line = if st.today_words > 0 {
        format!(
            "You've said {} words today, {saved}.",
            thousands(st.today_words)
        )
    } else {
        format!("{} words so far, {saved}.", thousands(st.total_words))
    };
    if st.streak > 1 {
        line.push_str(&format!(" {} days in a row.", st.streak));
    }
    line
}

/// 41880 → "41,880".
pub(super) fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "2026-11-17 09:42" → "9:42" today, "Yesterday 18:05", or "14 Nov, 18:05".
pub(super) fn short_when(at: &str) -> String {
    let Ok(t) = chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M") else {
        return at.to_string();
    };
    let today = chrono::Local::now().date_naive();
    let time = t.format("%H:%M").to_string();
    match (today - t.date()).num_days() {
        0 => time,
        1 => format!("Yesterday {time}"),
        _ => format!("{}, {time}", t.format("%-d %b")),
    }
}

fn stat(value: String, label: &str) -> Stat {
    Stat {
        value: value.into(),
        label: label.into(),
    }
}

/// Wispr-style stats: how much you've talked instead of typed.
#[derive(Default)]
struct Stats {
    today_words: usize,
    week_words: usize,
    total_words: usize,
    /// Average speaking speed across all dictations.
    wpm: f32,
    /// Minutes saved versus typing at 40 words per minute.
    minutes_saved: f32,
    /// Days in a row with at least one dictation, ending today or yesterday.
    streak: u32,
}

impl Stats {
    fn from(history: &[Dictation]) -> Self {
        use chrono::NaiveDate;
        let today = chrono::Local::now().date_naive();
        let mut st = Stats::default();
        let mut secs = 0.0f32;
        let mut days = std::collections::BTreeSet::new();
        for d in history {
            if d.command.is_some() {
                continue;
            }
            let words = textproc::word_count(&d.raw);
            st.total_words += words;
            secs += d.secs;
            let Some(day) =
                d.at.get(..10)
                    .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
            else {
                continue;
            };
            days.insert(day);
            let age = (today - day).num_days();
            if age == 0 {
                st.today_words += words;
            }
            if (0..7).contains(&age) {
                st.week_words += words;
            }
        }
        if secs > 1.0 {
            st.wpm = st.total_words as f32 / (secs / 60.0);
        }
        st.minutes_saved = (st.total_words as f32 / 40.0 - secs / 60.0).max(0.0);
        let mut day = today;
        if !days.contains(&day) {
            day = day.pred_opt().unwrap_or(day);
        }
        while days.contains(&day) {
            st.streak += 1;
            match day.pred_opt() {
                Some(d) => day = d,
                None => break,
            }
        }
        st
    }
}

/// "visual studio code" → "Visual Studio Code".
pub(super) fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            // Names that don't follow the usual capitalisation.
            match w {
                "chatgpt" => return "ChatGPT".to_string(),
                "vscode" => return "VS Code".to_string(),
                "iterm" | "iterm2" => return "iTerm".to_string(),
                "whatsapp" => return "WhatsApp".to_string(),
                "linkedin" => return "LinkedIn".to_string(),
                "github" => return "GitHub".to_string(),
                "code" => return "VS Code".to_string(),
                "msedge" => return "Edge".to_string(),
                "winword" => return "Word".to_string(),
                "powerpnt" => return "PowerPoint".to_string(),
                "ms-teams" | "msteams" => return "Teams".to_string(),
                _ => {}
            }
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
