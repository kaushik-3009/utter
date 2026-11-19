//! Saved dictations (history.json) and meetings (one folder each).

use crate::config::{self, WritingStyle};
use crate::llm::ChatMsg;
use crate::transcribe::Segment;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const HISTORY_LIMIT: usize = 500;

// ---------------------------------------------------------------------------
// Dictation history
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dictation {
    /// Milliseconds since 1970: unique and sortable.
    pub id: i64,
    /// Local time, e.g. "2026-11-16 21:04".
    pub at: String,
    /// What the speech engine heard.
    pub raw: String,
    /// What was delivered (polished, or the same as `raw`).
    pub text: String,
    pub style: WritingStyle,
    pub secs: f32,
    pub engine: String,
    /// The app it was dictated into, if known.
    #[serde(default)]
    pub app: Option<String>,
    /// For voice commands: what you asked for ("make this friendlier").
    #[serde(default)]
    pub command: Option<String>,
}

fn history_path() -> PathBuf {
    config::data_dir().join("history.json")
}

pub fn load_history() -> Vec<Dictation> {
    std::fs::read_to_string(history_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_history(items: &[Dictation]) {
    let items = &items[..items.len().min(HISTORY_LIMIT)];
    if let Ok(json) = serde_json::to_string_pretty(items) {
        let _ = std::fs::write(history_path(), json);
    }
}

// ---------------------------------------------------------------------------
// Meetings
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meeting {
    /// Folder name, e.g. "2026-11-16_210455".
    pub id: String,
    pub title: String,
    /// Local time, e.g. "Mon 16 Nov 2026, 21:04".
    pub started_at: String,
    pub duration_secs: f32,
    pub segments: Vec<Segment>,
    /// AI-written Markdown notes.
    pub notes: Option<String>,
    pub has_audio: bool,
    pub engine: String,
    /// What you typed yourself during the meeting.
    pub my_notes: String,
    /// Notes template id (see templates.rs).
    pub template: String,
    /// Questions you asked about this meeting, and the answers.
    pub chat: Vec<ChatMsg>,
    /// A second recording of the computer's audio ("Them").
    pub has_system_audio: bool,
    /// True while the title is still the automatic "Meeting · date" one.
    pub auto_title: bool,
    /// Who was invited, from the calendar event.
    pub attendees: Vec<String>,
    /// The folder it's filed in ("" = none), like "Acme" or "Hiring".
    pub folder: String,
    /// Names you gave the speakers, by their label in the recording
    /// ("Them" → "Priya"). The segments keep the original label.
    pub speaker_names: std::collections::BTreeMap<String, String>,
    /// You changed the AI notes by hand, so a rewrite asks first.
    pub notes_edited: bool,
}

impl Meeting {
    /// What to call a speaker: your name for them, or the recorded label.
    pub fn speaker_name<'a>(&'a self, label: &'a str) -> &'a str {
        if let Some(n) = self
            .speaker_names
            .get(label)
            .map(String::as_str)
            .filter(|n| !n.trim().is_empty())
        {
            return n;
        }
        // A 1:1 from the calendar: "Them" can only be the one person invited.
        if label == "Them"
            && let [one] = self.attendees.as_slice()
            && !one.contains('@')
            && !one.trim().is_empty()
        {
            return one.trim();
        }
        label
    }

    /// The distinct speaker labels, in order of first appearance.
    pub fn speakers(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in &self.segments {
            if !s.speaker.is_empty() && !out.contains(&s.speaker) {
                out.push(s.speaker.clone());
            }
        }
        out
    }

    /// The title, plus who was invited (for the AI).
    pub fn title_with_people(&self) -> String {
        if self.attendees.is_empty() {
            self.title.clone()
        } else {
            format!("{} (invited: {})", self.title, self.attendees.join(", "))
        }
    }

    pub fn dir(&self) -> PathBuf {
        config::meetings_dir().join(&self.id)
    }

    pub fn audio_path(&self) -> PathBuf {
        self.dir().join("audio.wav")
    }

    pub fn system_audio_path(&self) -> PathBuf {
        self.dir().join("system.wav")
    }

    /// The transcript as text, optionally with [mm:ss] timestamps.
    pub fn transcript(&self, timestamps: bool) -> String {
        let mut out = String::new();
        for s in &self.segments {
            if timestamps {
                out.push_str(&format!("[{}] ", clock(s.start)));
            }
            if !s.speaker.is_empty() {
                out.push_str(self.speaker_name(&s.speaker));
                out.push_str(": ");
            }
            out.push_str(s.text.trim());
            out.push('\n');
        }
        out.trim_end().to_string()
    }

    /// Notes + transcript as one Markdown document.
    pub fn to_markdown(&self) -> String {
        let mut md = format!(
            "# {}\n\n*{} · {}*\n\n",
            self.title,
            self.started_at,
            duration_label(self.duration_secs)
        );
        if let Some(notes) = &self.notes {
            md.push_str(notes.trim());
            md.push_str("\n\n");
        }
        if !self.my_notes.trim().is_empty() {
            md.push_str("## My notes\n\n");
            md.push_str(self.my_notes.trim());
            md.push_str("\n\n");
        }
        md.push_str("## Transcript\n\n");
        for s in &self.segments {
            let who = if s.speaker.is_empty() {
                String::new()
            } else {
                format!("{}: ", self.speaker_name(&s.speaker))
            };
            md.push_str(&format!(
                "**{}** {who}{}\n\n",
                clock(s.start),
                s.text.trim()
            ));
        }
        md
    }
}

impl Meeting {
    /// The notes as Slack formats them: *bold* headings, • bullets, ☐ tasks.
    pub fn to_slack(&self) -> String {
        let mut out = format!(
            "*{}* · {}\n",
            self.title,
            self.started_at
                .split(',')
                .next()
                .unwrap_or(&self.started_at)
        );
        let notes = self.notes.as_deref().unwrap_or(self.my_notes.as_str());
        // Headings bring their own gap, so blank lines would double it.
        for line in notes.lines().filter(|l| !l.trim().is_empty()) {
            let (prefix, text) = line_parts(line);
            let text = text.replace("**", "*");
            let marker = prefix.trim();
            let indent = " ".repeat(prefix.len() - prefix.trim_start().len());
            out.push_str(&match marker {
                "#" | "##" | "###" => format!("\n*{}*", md_plain(&text)),
                "- [ ]" | "* [ ]" => format!("{indent}☐ {text}"),
                "- [x]" | "- [X]" | "* [x]" => format!("{indent}☑ {text}"),
                "-" | "*" => format!("{indent}• {text}"),
                _ => format!(
                    "{indent}{marker}{}{text}",
                    if marker.is_empty() { "" } else { " " }
                ),
            });
            out.push('\n');
        }
        out.trim_end().to_string()
    }

    /// A follow-up email: subject, and the notes as plain text.
    pub fn to_email(&self) -> (String, String) {
        let mut body = String::from("Hi all,\n\nHere are my notes from today.\n");
        let notes = self.notes.as_deref().unwrap_or(self.my_notes.as_str());
        // Headings bring their own gap, so blank lines would double it.
        for line in notes.lines().filter(|l| !l.trim().is_empty()) {
            let (prefix, text) = line_parts(line);
            let text = md_plain(text);
            let indent = " ".repeat(prefix.len() - prefix.trim_start().len());
            body.push_str(&match prefix.trim() {
                "#" | "##" | "###" => format!("\n{}\n", text.to_uppercase()),
                "- [ ]" | "* [ ]" => format!("{indent}[ ] {text}\n"),
                "- [x]" | "- [X]" | "* [x]" => format!("{indent}[done] {text}\n"),
                "-" | "*" => format!("{indent}- {text}\n"),
                other if !other.is_empty() => format!("{indent}{other} {text}\n"),
                _ => format!("{text}\n"),
            });
        }
        body.push_str("\nThanks,\n");
        (format!("Notes: {}", self.title), body)
    }

    /// The invited people that are email addresses, for the To line.
    pub fn attendee_emails(&self) -> Vec<String> {
        self.attendees
            .iter()
            .filter(|a| a.contains('@') && !a.contains(' '))
            .cloned()
            .collect()
    }
}

/// The transcript times an answer cites, like "[12:34]" or "[1:02:05]", in
/// seconds, in order and without repeats.
pub fn cited_times(text: &str) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    for part in text.split('[').skip(1) {
        let Some(inside) = part.split(']').next() else {
            continue;
        };
        let nums: Vec<&str> = inside.trim().split(':').collect();
        if !(2..=3).contains(&nums.len()) || nums.iter().any(|n| n.is_empty() || n.len() > 2) {
            continue;
        }
        let Ok(vals) = nums
            .iter()
            .map(|n| n.parse::<u32>())
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        let secs = vals.iter().fold(0, |acc, v| acc * 60 + v) as f32;
        if !out.contains(&secs) {
            out.push(secs);
        }
    }
    out
}
/// Percent-encodes text for a mailto: link.
pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
impl Meeting {
    /// Does this meeting mention `query` anywhere (case-insensitive)?
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        self.title.to_lowercase().contains(&q)
            || self.my_notes.to_lowercase().contains(&q)
            || self
                .notes
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&q)
            || self
                .segments
                .iter()
                .any(|s| s.text.to_lowercase().contains(&q))
    }
}

/// Words too common to tell meetings apart.
const STOP: &[&str] = &[
    "the",
    "and",
    "for",
    "that",
    "this",
    "with",
    "what",
    "did",
    "was",
    "were",
    "are",
    "you",
    "our",
    "about",
    "from",
    "have",
    "has",
    "had",
    "who",
    "when",
    "where",
    "which",
    "how",
    "why",
    "all",
    "any",
    "can",
    "could",
    "would",
    "should",
    "they",
    "them",
    "their",
    "there",
    "been",
    "will",
    "into",
    "over",
    "last",
    "meeting",
    "meetings",
    "call",
    "calls",
    "tell",
    "say",
    "said",
    "does",
    "just",
    "some",
    "more",
    "most",
    "week",
    "today",
    "yesterday",
    "month",
];

/// The material for a question asked across all meetings: the ones that
/// mention its words most (plus the latest few, for "this week" questions),
/// each with its date, notes and as much transcript as fits in `budget`
/// characters.
pub fn context_for_question(meetings: &[Meeting], question: &str, budget: usize) -> String {
    let words: Vec<String> = question
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 3 && !STOP.contains(&w.as_str()))
        .collect();
    // Meetings are stored newest first.
    let mut scored: Vec<(f32, usize)> = meetings
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let title = m.title.to_lowercase();
            let body = format!(
                "{} {} {}",
                m.my_notes,
                m.notes.as_deref().unwrap_or(""),
                m.transcript(false)
            )
            .to_lowercase();
            let mut score = 0.0;
            for w in &words {
                if title.contains(w.as_str()) {
                    score += 3.0;
                }
                score += (body.matches(w.as_str()).count() as f32).min(5.0);
            }
            // A little weight for being recent.
            score += 1.5 / (1.0 + i as f32);
            (score, i)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut out = String::new();
    for (_, i) in scored.into_iter().take(8) {
        let m = &meetings[i];
        let mut part = format!("\n# {} ({})\n", m.title, m.started_at);
        if !m.my_notes.trim().is_empty() {
            part.push_str(&format!("## My notes\n{}\n", m.my_notes.trim()));
        }
        if let Some(n) = m.notes.as_deref().filter(|n| !n.trim().is_empty()) {
            part.push_str(&format!("## AI notes\n{}\n", n.trim()));
        }
        let room = budget.saturating_sub(out.len() + part.len());
        if room < 400 {
            break;
        }
        let transcript = m.transcript(false);
        if !transcript.trim().is_empty() {
            // Notes already say the gist; the transcript fills the rest.
            let cap = room.min(12_000);
            let cut: String = transcript.chars().take(cap).collect();
            part.push_str("## Transcript\n");
            part.push_str(&cut);
            if cut.len() < transcript.len() {
                part.push_str("\n[…]\n");
            }
        }
        out.push_str(&part);
    }
    out
}

/// Puts transcript segments from both sources in time order.
/// Ticks or unticks the task on line `line` ("- [ ] …" ↔ "- [x] …").
pub fn toggle_task(md: &str, line: usize) -> String {
    let mut out: Vec<String> = md.lines().map(str::to_string).collect();
    if let Some(l) = out.get_mut(line) {
        let indent = l.len() - l.trim_start().len();
        let rest = l[indent..].to_string();
        let flipped = if let Some(r) = rest.strip_prefix("- [ ] ") {
            Some(format!("- [x] {r}"))
        } else if let Some(r) = rest
            .strip_prefix("- [x] ")
            .or_else(|| rest.strip_prefix("- [X] "))
        {
            Some(format!("- [ ] {r}"))
        } else {
            rest.strip_prefix("* [ ] ").map(|r| format!("* [x] {r}"))
        };
        if let Some(f) = flipped {
            *l = format!("{}{f}", &l[..indent]);
        }
    }
    let mut joined = out.join("\n");
    if md.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// Drops inline markers (**bold**, *italic*, `code`), for plain display.
pub fn md_plain(s: &str) -> String {
    let s = s.replace("**", "").replace("__", "").replace('`', "");
    // A lone * is emphasis when it hugs a word: "*this*", not "2 * 3".
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == '*' {
            let before = i.checked_sub(1).map(|j| chars[j]);
            let after = chars.get(i + 1).copied();
            let opens = before.is_none_or(|b| !b.is_alphanumeric())
                && after.is_some_and(|a| !a.is_whitespace());
            let closes = before.is_some_and(|b| !b.is_whitespace())
                && after.is_none_or(|a| !a.is_alphanumeric());
            if opens || closes {
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// Your edit of a line, typed as plain text, with the bold/italic/code of the
/// old line put back on the words that are still there.
pub fn keep_emphasis(old: &str, new: &str) -> String {
    let new = new.trim();
    if md_plain(old).trim() == new {
        return old.trim().to_string();
    }
    // The marked-up spans of the old line, in order: ("**", "Marco:").
    let mut spans: Vec<(&str, &str)> = Vec::new();
    let mut rest = old;
    while !rest.is_empty() {
        let next = ["**", "__", "`", "*"]
            .iter()
            .filter_map(|d| rest.find(d).map(|i| (i, *d)))
            .min_by_key(|&(i, d)| (i, std::cmp::Reverse(d.len())));
        let Some((i, d)) = next else { break };
        let after = &rest[i + d.len()..];
        match after.find(d) {
            Some(j) if j > 0 && !after[..j].starts_with(' ') && !after[..j].ends_with(' ') => {
                spans.push((d, &after[..j]));
                rest = &after[j + d.len()..];
            }
            _ => rest = after,
        }
    }
    let mut out = String::new();
    let mut tail = new;
    for (d, inner) in spans {
        let inner = md_plain(inner);
        if let Some(i) = tail.find(inner.as_str()) {
            out.push_str(&tail[..i]);
            out.push_str(d);
            out.push_str(&inner);
            out.push_str(d);
            tail = &tail[i + inner.len()..];
        }
    }
    out.push_str(tail);
    out
}
/// Splits a Markdown line into its prefix (indent plus "- ", "- [ ] ", "## ",
/// "3. " …) and its text.
pub fn line_parts(line: &str) -> (&str, &str) {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    for p in [
        "- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] ", "### ", "## ", "# ", "- ", "* ",
    ] {
        if rest.starts_with(p) {
            return line.split_at(indent + p.len());
        }
    }
    if let Some(dot) = rest.find(". ")
        && (1..=3).contains(&dot)
        && rest[..dot].chars().all(|c| c.is_ascii_digit())
    {
        return line.split_at(indent + dot + 2);
    }
    line.split_at(indent)
}

/// The prefix for a new line under `line`: a heading or bullet gets a bullet,
/// a task an open task, a numbered item the next number; same indent.
fn next_prefix(line: &str) -> String {
    let (prefix, _) = line_parts(line);
    let indent = &prefix[..prefix.len() - prefix.trim_start().len()];
    let marker = prefix.trim_start();
    let next = if marker.contains("[ ]") || marker.contains("[x]") || marker.contains("[X]") {
        "- [ ] ".to_string()
    } else if let Some(n) = marker
        .strip_suffix(". ")
        .and_then(|n| n.parse::<u32>().ok())
    {
        format!("{}. ", n + 1)
    } else if marker.starts_with('#') {
        return "- ".into();
    } else if marker.is_empty() {
        String::new()
    } else {
        "- ".to_string()
    };
    format!("{indent}{next}")
}

fn rejoin(lines: Vec<String>, like: &str) -> String {
    let mut joined = lines.join("\n");
    if like.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// Replaces the text of one line, keeping its bullet/task/heading prefix.
/// Empty text removes the line.
pub fn set_line(md: &str, line: usize, text: &str) -> String {
    let mut out: Vec<String> = md.lines().map(str::to_string).collect();
    let text = text.trim();
    if line < out.len() {
        if text.is_empty() {
            out.remove(line);
        } else {
            let prefix = line_parts(&out[line]).0.to_string();
            out[line] = format!("{prefix}{text}");
        }
    }
    rejoin(out, md)
}

/// Adds a line after `line`, shaped like it (see `next_prefix`).
pub fn insert_line(md: &str, line: usize, text: &str) -> String {
    let mut out: Vec<String> = md.lines().map(str::to_string).collect();
    let text = text.trim();
    if text.is_empty() {
        return md.to_string();
    }
    let prefix = out.get(line).map(|l| next_prefix(l)).unwrap_or_default();
    let at = (line + 1).min(out.len());
    out.insert(at, format!("{prefix}{text}"));
    rejoin(out, md)
}

pub fn sort_segments(segments: &mut [Segment]) {
    segments.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

pub fn new_meeting_id() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H%M%S").to_string()
}

pub fn now_label() -> String {
    chrono::Local::now()
        .format("%a %-d %b %Y, %H:%M")
        .to_string()
}

pub fn now_short() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn save_meeting(m: &Meeting) -> Result<(), String> {
    let dir = m.dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("meeting.json"), json).map_err(|e| e.to_string())?;
    // A Markdown copy, handy for Obsidian/Notion or grep.
    std::fs::write(dir.join("notes.md"), m.to_markdown()).map_err(|e| e.to_string())?;
    Ok(())
}

/// All saved meetings, newest first.
pub fn load_meetings() -> Vec<Meeting> {
    let mut out: Vec<Meeting> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(config::meetings_dir()) {
        for e in entries.flatten() {
            let file = e.path().join("meeting.json");
            if let Ok(text) = std::fs::read_to_string(&file)
                && let Ok(m) = serde_json::from_str::<Meeting>(&text)
            {
                out.push(m);
            }
        }
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// Moves the meeting's folder to the trash-like `deleted` folder rather than
/// erasing it outright, so a slip of the mouse is recoverable.
pub fn delete_meeting(id: &str) -> Result<(), String> {
    let src = config::meetings_dir().join(id);
    let bin = config::data_dir().join("deleted");
    std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    std::fs::rename(&src, bin.join(id)).map_err(|e| e.to_string())
}

/// Reads a saved meeting recording back as 16 kHz mono samples.
pub fn read_wav(path: &std::path::Path) -> Result<Vec<f32>, String> {
    let mut reader =
        hound::WavReader::open(path).map_err(|e| format!("Couldn't open the recording: {e}"))?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => reader
            .samples::<i16>()
            .filter_map(Result::ok)
            .map(|s| s as f32 / i16::MAX as f32)
            .collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
    };
    Ok(samples)
}

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

/// 75.0 → "01:15", 3725.0 → "1:02:05"
/// "about 1 minute", "about 25 minutes", "about 2 hours"; None under a minute.
pub fn time_saved(minutes: f32) -> Option<String> {
    let (n, unit) = if minutes >= 90.0 {
        ((minutes / 60.0).round(), "hour")
    } else if minutes >= 1.0 {
        (minutes.round(), "minute")
    } else {
        return None;
    };
    let s = if n == 1.0 { "" } else { "s" };
    Some(format!("about {n:.0} {unit}{s}"))
}

pub fn clock(secs: f32) -> String {
    let s = secs.max(0.0) as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// 75.0 → "1 min", 3725.0 → "1 h 2 min", 20.0 → "20 s"
pub fn duration_label(secs: f32) -> String {
    let s = secs.max(0.0) as u64;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", s / 60)
    } else {
        format!("{} h {} min", s / 3600, (s % 3600) / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_keep_emphasis() {
        let old = "**Marco:** confirm *SOC 2* dates";
        // Untouched: exactly as it was.
        assert_eq!(keep_emphasis(old, "Marco: confirm SOC 2 dates"), old);
        // Edited: bold and italic stay on the words that are still there.
        assert_eq!(
            keep_emphasis(old, "Marco: confirm SOC 2 dates by Friday"),
            "**Marco:** confirm *SOC 2* dates by Friday"
        );
        assert_eq!(
            keep_emphasis(old, "Anna: confirm dates"),
            "Anna: confirm dates"
        );
        assert_eq!(keep_emphasis("2 * 3 = 6", "2 * 3 = 7"), "2 * 3 = 7");
    }

    #[test]
    fn finds_cited_times() {
        assert_eq!(
            cited_times("Dana asked for it [00:31], and again [1:02:05] and [00:31]."),
            vec![31.0, 3725.0]
        );
        assert!(cited_times("See [the doc] or [x:y] or [123:45]").is_empty());
    }
    #[test]
    fn one_on_one_names_the_other_person() {
        let mut m = Meeting {
            attendees: vec!["Priya Natarajan".into()],
            ..Default::default()
        };
        assert_eq!(m.speaker_name("Them"), "Priya Natarajan");
        assert_eq!(m.speaker_name("Me"), "Me");
        m.attendees.push("Lee".into());
        assert_eq!(m.speaker_name("Them"), "Them");
        m.attendees = vec!["lee@x.com".into()];
        assert_eq!(m.speaker_name("Them"), "Them");
    }
    #[test]
    fn sharing_formats() {
        let m = Meeting {
            title: "Acme sync".into(),
            started_at: "Mon 16 Nov 2026, 10:00".into(),
            notes: Some("## Decisions\n- Ship **Friday**\n## Action items\n- [ ] Send quote\n- [x] Call Dana".into()),
            attendees: vec!["dana@acme.com".into(), "Marco Ruiz".into()],
            ..Default::default()
        };
        let slack = m.to_slack();
        assert!(slack.starts_with("*Acme sync* · Mon 16 Nov 2026"));
        assert!(slack.contains("\n*Decisions*\n• Ship *Friday*\n"));
        assert!(slack.contains("☐ Send quote\n☑ Call Dana"));
        let (subject, body) = m.to_email();
        assert_eq!(subject, "Notes: Acme sync");
        assert!(body.contains("\nDECISIONS\n- Ship Friday\n"));
        assert!(body.contains("[ ] Send quote\n[done] Call Dana\n"));
        assert_eq!(m.attendee_emails(), vec!["dana@acme.com".to_string()]);
        assert_eq!(url_encode("a b&c\n"), "a%20b%26c%0A");
    }
    #[test]
    fn editing_lines_in_place() {
        let md = "## Decisions\n- Ship Friday\n  - [x] Call Dana\n2. Second\nPlain words";
        assert_eq!(line_parts("  - [x] Call Dana"), ("  - [x] ", "Call Dana"));
        assert_eq!(line_parts("12. Twelve"), ("12. ", "Twelve"));
        assert_eq!(line_parts("Plain"), ("", "Plain"));
        let e = set_line(md, 1, "Ship **Monday**");
        assert!(e.contains("\n- Ship **Monday**\n"));
        let e = set_line(md, 2, "Call Marco");
        assert!(e.contains("\n  - [x] Call Marco\n"));
        // Empty text removes the line.
        assert!(!set_line(md, 1, " ").contains("Ship"));
        // New lines take the shape of the one above.
        assert!(insert_line(md, 0, "New").starts_with("## Decisions\n- New\n- Ship"));
        assert!(insert_line(md, 2, "Next").contains("  - [x] Call Dana\n  - [ ] Next\n"));
        assert!(insert_line(md, 3, "Third").contains("2. Second\n3. Third"));
        assert!(insert_line(md, 4, "More").ends_with("Plain words\nMore"));
        assert_eq!(insert_line(md, 1, "  "), md);
    }
    #[test]
    fn ticking_tasks() {
        let md = "## Action items\n- [ ] Send quote\n  - [x] Call Dana\nText";
        assert_eq!(
            super::toggle_task(md, 1),
            "## Action items\n- [x] Send quote\n  - [x] Call Dana\nText"
        );
        assert_eq!(
            super::toggle_task(md, 2),
            "## Action items\n- [ ] Send quote\n  - [ ] Call Dana\nText"
        );
        assert_eq!(super::toggle_task(md, 0), md);
    }

    #[test]
    fn questions_pick_the_right_meetings() {
        let m = |title: &str, said: &str| Meeting {
            id: title.into(),
            title: title.into(),
            segments: vec![Segment {
                start: 0.0,
                end: 5.0,
                text: said.into(),
                speaker: String::new(),
            }],
            ..Default::default()
        };
        let meetings = vec![
            m("Stand-up", "Shipping the onboarding on Thursday."),
            m("Acme pricing call", "They want annual pricing and SSO."),
            m("1:1 with Sam", "Career chat."),
        ];
        let ctx = context_for_question(&meetings, "What did Acme say about pricing?", 60_000);
        let acme = ctx.find("# Acme pricing call").expect("Acme is included");
        let standup = ctx.find("# Stand-up").expect("recent ones too");
        assert!(acme < standup, "the best match comes first");
        assert!(ctx.contains("annual pricing"));
        // A tight budget keeps only what fits.
        let small = context_for_question(&meetings, "pricing", 500);
        assert!(small.len() <= 600, "{}", small.len());
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(75.0), "01:15");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(duration_label(20.0), "20 s");
        assert_eq!(duration_label(3725.0), "1 h 2 min");
    }

    #[test]
    fn markdown_has_sections() {
        let m = Meeting {
            title: "Standup".into(),
            notes: Some("## Summary\nAll good.".into()),
            segments: vec![Segment {
                start: 3.0,
                end: 5.0,
                text: "Hello team".into(),
                speaker: "Me".into(),
            }],
            ..Default::default()
        };
        let md = m.to_markdown();
        assert!(md.starts_with("# Standup"));
        assert!(md.contains("## Summary"));
        assert!(md.contains("**00:03** Me: Hello team"));
        assert!(m.matches("TEAM"));
        assert!(!m.matches("budget"));

        let mut named = m.clone();
        named.speaker_names.insert("Me".into(), "Kai".into());
        assert!(named.to_markdown().contains("**00:03** Kai: Hello team"));
        assert_eq!(named.speakers(), vec!["Me".to_string()]);
    }
}
