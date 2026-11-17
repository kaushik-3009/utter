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
}

impl Meeting {
    pub fn dir(&self) -> PathBuf {
        config::meetings_dir().join(&self.id)
    }

    pub fn audio_path(&self) -> PathBuf {
        self.dir().join("audio.wav")
    }

    pub fn system_audio_path(&self) -> PathBuf {
        self.dir().join("system.wav")
    }

    pub fn word_count(&self) -> usize {
        self.segments
            .iter()
            .map(|s| s.text.split_whitespace().count())
            .sum()
    }

    /// The transcript as text, optionally with [mm:ss] timestamps.
    pub fn transcript(&self, timestamps: bool) -> String {
        let mut out = String::new();
        for s in &self.segments {
            if timestamps {
                out.push_str(&format!("[{}] ", clock(s.start)));
            }
            if !s.speaker.is_empty() {
                out.push_str(&s.speaker);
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
                format!("{}: ", s.speaker)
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

/// Puts transcript segments from both sources in time order.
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
            if let Ok(text) = std::fs::read_to_string(&file) {
                if let Ok(m) = serde_json::from_str::<Meeting>(&text) {
                    out.push(m);
                }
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
    }
}
