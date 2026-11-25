//! Settings: what the user chose, saved as JSON in the app's data folder.
//!
//! API keys are kept in the OS password store (Windows Credential Manager or
//! the macOS Keychain, see `secrets.rs`). If that isn't available they stay in
//! this file, which on macOS/Linux is readable only by the current user.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// `~/Library/Application Support/Utter` on macOS, `%APPDATA%\Utter` on Windows.
pub fn data_dir() -> PathBuf {
    // For testing: UTTER_DATA_DIR=folder keeps settings and history there.
    if let Ok(d) = std::env::var("UTTER_DATA_DIR")
        && !d.trim().is_empty()
    {
        let dir = PathBuf::from(d);
        let _ = std::fs::create_dir_all(&dir);
        return dir;
    }
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    // Demo mode keeps its sample data apart from yours.
    let dir = base.join(if crate::demo::on() {
        "Utter-demo"
    } else {
        "Utter"
    });
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn models_dir() -> PathBuf {
    // Shared with demo mode: models are big and the same either way.
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("Utter").join("models");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn meetings_dir() -> PathBuf {
    let dir = data_dir().join("meetings");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

// ---------------------------------------------------------------------------
// Choices
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HotkeyMode {
    /// Hold the shortcut while you talk, release to finish.
    Hold,
    /// Press once to start, press again to finish.
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputMode {
    /// Put text on the clipboard and press Cmd/Ctrl+V for you. Fastest.
    Paste,
    /// Type the text key by key. Slower, but never touches your clipboard.
    Type,
    /// Only copy it. You paste it yourself.
    CopyOnly,
}

/// Where speech becomes text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SttProvider {
    /// whisper.cpp on this computer, with models downloaded from Hugging Face.
    Local,
    /// Any server with an OpenAI-style `/audio/transcriptions` endpoint.
    OpenAi,
    Groq,
    /// Audio-capable chat models on OpenRouter (Gemini, GPT-4o audio, ...).
    OpenRouter,
    /// Hugging Face Inference Providers (any speech-recognition model id).
    HuggingFace,
    /// Your own OpenAI-compatible server (e.g. a self-hosted faster-whisper).
    Custom,
    /// Fermion Research's Phonon models (Parakeet-based, ~160 MB), served on this
    /// computer by `fermion serve phonon-2` with an OpenAI-style API.
    Phonon,
}

/// Where `fermion serve` listens by default.
pub const PHONON_URL: &str = "http://127.0.0.1:8000/v1";

impl SttProvider {
    pub const ALL: [SttProvider; 7] = [
        SttProvider::Local,
        SttProvider::OpenAi,
        SttProvider::Groq,
        SttProvider::OpenRouter,
        SttProvider::HuggingFace,
        SttProvider::Custom,
        SttProvider::Phonon,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SttProvider::Local => "On-device Whisper",
            SttProvider::OpenAi => "OpenAI",
            SttProvider::Groq => "Groq",
            SttProvider::OpenRouter => "OpenRouter",
            SttProvider::HuggingFace => "Hugging Face",
            SttProvider::Custom => "Custom server",
            SttProvider::Phonon => "Phonon (local)",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            SttProvider::Local => "Private and free. Runs on your computer, works offline.",
            SttProvider::OpenAi => "gpt-4o-transcribe and Whisper. Bring your OpenAI key.",
            SttProvider::Groq => "Whisper large-v3 at very high speed. Generous free tier.",
            SttProvider::OpenRouter => "One key, many audio-capable models (Gemini, GPT-4o).",
            SttProvider::HuggingFace => "Any speech model hosted on Hugging Face.",
            SttProvider::Custom => "Point at any OpenAI-compatible transcription server.",
            SttProvider::Phonon => {
                "Small, fast, very accurate English. Runs on this computer via fermion serve."
            }
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            SttProvider::Local => "ggml-base.en.bin",
            SttProvider::OpenAi => "gpt-4o-mini-transcribe",
            SttProvider::Groq => "whisper-large-v3-turbo",
            SttProvider::OpenRouter => "google/gemini-2.5-flash",
            SttProvider::HuggingFace => "openai/whisper-large-v3-turbo",
            SttProvider::Custom => "whisper-1",
            SttProvider::Phonon => "phonon-2",
        }
    }
}

/// Which AI writes the polished text and the meeting notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmProvider {
    OpenRouter,
    OpenAi,
    Groq,
    /// Local models via Ollama: free and private.
    Ollama,
    Custom,
}

impl LlmProvider {
    pub const ALL: [LlmProvider; 5] = [
        LlmProvider::OpenRouter,
        LlmProvider::OpenAi,
        LlmProvider::Groq,
        LlmProvider::Ollama,
        LlmProvider::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LlmProvider::OpenRouter => "OpenRouter",
            LlmProvider::OpenAi => "OpenAI",
            LlmProvider::Groq => "Groq",
            LlmProvider::Ollama => "Ollama (local)",
            LlmProvider::Custom => "Custom server",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            LlmProvider::OpenRouter => "https://openrouter.ai/api/v1",
            LlmProvider::OpenAi => "https://api.openai.com/v1",
            LlmProvider::Groq => "https://api.groq.com/openai/v1",
            LlmProvider::Ollama => "http://localhost:11434/v1",
            LlmProvider::Custom => "http://localhost:8000/v1",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            // Free, so a new OpenRouter key works without credits.
            LlmProvider::OpenRouter => "baidu/ernie-5.5-flash-preview:free",
            LlmProvider::OpenAi => "gpt-4o-mini",
            LlmProvider::Groq => "llama-3.3-70b-versatile",
            LlmProvider::Ollama => "llama3.2",
            LlmProvider::Custom => "default",
        }
    }
}

/// How dictated text gets rewritten (only when AI polish is on).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WritingStyle {
    /// Exactly what you said. No AI involved.
    Verbatim,
    /// Removes filler words, fixes punctuation. Keeps your voice.
    Clean,
    /// Clear, professional prose.
    Formal,
    /// Turned into a friendly, concise email body.
    Email,
    /// Rewritten as a clear, well-structured prompt for an AI model.
    Prompt,
    /// A conventional git commit message.
    Commit,
    /// Tidy bullet points.
    Bullets,
}

impl WritingStyle {
    pub const ALL: [WritingStyle; 7] = [
        WritingStyle::Verbatim,
        WritingStyle::Clean,
        WritingStyle::Formal,
        WritingStyle::Email,
        WritingStyle::Prompt,
        WritingStyle::Commit,
        WritingStyle::Bullets,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WritingStyle::Verbatim => "Verbatim",
            WritingStyle::Clean => "Clean",
            WritingStyle::Formal => "Formal",
            WritingStyle::Email => "Email",
            WritingStyle::Prompt => "AI prompt",
            WritingStyle::Commit => "Commit msg",
            WritingStyle::Bullets => "Bullets",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            WritingStyle::Verbatim => "Exactly what you said, nothing added.",
            WritingStyle::Clean => "Drops the ums, fixes punctuation, keeps your voice.",
            WritingStyle::Formal => "Clear, professional wording.",
            WritingStyle::Email => "A ready-to-send email body.",
            WritingStyle::Prompt => "A crisp, structured prompt for ChatGPT, Claude & co.",
            WritingStyle::Commit => "A conventional git commit message.",
            WritingStyle::Bullets => "Tidy bullet points.",
        }
    }
}

// ---------------------------------------------------------------------------
// The settings file
// ---------------------------------------------------------------------------

/// "When I'm in Slack, use the Clean style" — matched against the app's name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppRule {
    /// Case-insensitive; matches if the app name contains it ("slack", "mail").
    pub app: String,
    pub style: WritingStyle,
}

/// Say the trigger, get the expansion ("my calendar link" → https://cal.com/…).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    pub trigger: String,
    pub text: String,
}

pub fn default_app_rules() -> Vec<AppRule> {
    let rule = |app: &str, style| AppRule {
        app: app.into(),
        style,
    };
    vec![
        rule("slack", WritingStyle::Clean),
        rule("discord", WritingStyle::Clean),
        rule("messages", WritingStyle::Clean),
        rule("whatsapp", WritingStyle::Clean),
        rule("mail", WritingStyle::Email),
        rule("outlook", WritingStyle::Email),
        rule("superhuman", WritingStyle::Email),
        rule("chatgpt", WritingStyle::Prompt),
        rule("claude", WritingStyle::Prompt),
        rule("perplexity", WritingStyle::Prompt),
        rule("terminal", WritingStyle::Verbatim),
        rule("iterm", WritingStyle::Verbatim),
        rule("warp", WritingStyle::Verbatim),
        rule("ghostty", WritingStyle::Verbatim),
        rule("word", WritingStyle::Formal),
        rule("pages", WritingStyle::Formal),
    ]
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiKeys {
    pub openai: String,
    pub groq: String,
    pub openrouter: String,
    pub huggingface: String,
    pub custom: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Shortcut
    pub hotkey: String,
    pub hotkey_mode: HotkeyMode,

    // Microphone + language
    /// `None` = the system default microphone.
    pub input_device: Option<String>,
    /// Whisper language code ("en", "de", ...) or "auto".
    pub language: String,

    // Speech to text
    pub stt_provider: SttProvider,
    pub stt_model: String,
    pub stt_base_url: String,

    // AI writing (polish + meeting notes)
    pub llm_provider: LlmProvider,
    pub llm_model: String,
    pub llm_base_url: String,
    /// The model you last picked for each writing service, by its label, so
    /// switching services and back keeps your choice.
    pub llm_models: std::collections::BTreeMap<String, String>,
    pub polish: bool,
    pub style: WritingStyle,
    /// Names, product terms and jargon. Helps both Whisper and the AI spell them right.
    pub vocabulary: String,

    // Output
    pub output: OutputMode,
    pub restore_clipboard: bool,
    pub sounds: bool,
    pub overlay: bool,

    // Meetings
    pub meeting_save_audio: bool,
    pub meeting_auto_notes: bool,
    /// Audio is transcribed in slices of about this many seconds while you record.
    pub meeting_chunk_secs: u32,

    /// Notes template id for new meetings (see `templates.rs`).
    pub meeting_template: String,
    /// Your own template, used when `meeting_template` is "custom".
    pub custom_template: String,
    /// Also record what you hear (the other people on a call) as "Them".
    pub meeting_system_audio: bool,
    /// Notice when a call starts (Zoom, Teams, browser calls…) and offer to take notes.
    pub detect_meetings: bool,
    /// Your calendar's private iCal link (see calendar.rs). Empty = none.
    pub calendar_url: String,
    /// Where the window was last (x, y, width, height in physical pixels), so it
    /// opens there again. None = centred on the screen.
    pub window_frame: Option<[i32; 4]>,

    // Smart dictation
    /// Second shortcut: edit selected text (or ask AI) by voice.
    pub command_hotkey: String,
    /// Third shortcut: paste your last dictation again.
    pub paste_last_hotkey: String,
    /// Pick the writing style from the app you're dictating into.
    pub app_aware: bool,
    pub app_rules: Vec<AppRule>,
    pub snippets: Vec<Snippet>,
    /// "new line", "new paragraph", "scratch that".
    pub voice_commands: bool,
    /// Type each phrase as soon as you pause, instead of everything at the end.
    pub live_typing: bool,
    /// In press-to-start mode, stop after this many seconds of silence (0 = never).
    pub auto_stop_silence_secs: f32,
    /// Safety net: stop a dictation after this many seconds.
    pub max_dictation_secs: u32,
    /// Load the on-device model at startup so the first dictation is instant.
    pub warm_up: bool,

    // App
    /// Closing the window keeps Utter running in the menu bar / tray.
    pub run_in_background: bool,
    pub launch_at_login: bool,
    /// Light or dark: 0 follows Windows, 1 light, 2 dark.
    pub appearance: u8,

    pub keys: ApiKeys,
    pub onboarded: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: default_hotkey().to_string(),
            hotkey_mode: HotkeyMode::Hold,
            input_device: None,
            language: "auto".into(),
            stt_provider: SttProvider::Local,
            stt_model: SttProvider::Local.default_model().into(),
            stt_base_url: "http://localhost:8000/v1".into(),
            llm_provider: LlmProvider::OpenRouter,
            llm_model: LlmProvider::OpenRouter.default_model().into(),
            llm_base_url: LlmProvider::OpenRouter.default_base_url().into(),
            llm_models: Default::default(),
            // On: without an AI service, Clean still runs on this computer.
            polish: true,
            style: WritingStyle::Clean,
            vocabulary: String::new(),
            output: OutputMode::Paste,
            restore_clipboard: true,
            sounds: true,
            overlay: true,
            meeting_save_audio: true,
            meeting_auto_notes: true,
            meeting_chunk_secs: 25,
            meeting_template: "general".into(),
            custom_template: String::new(),
            meeting_system_audio: true,
            detect_meetings: true,
            calendar_url: String::new(),
            window_frame: None,
            command_hotkey: default_command_hotkey().to_string(),
            paste_last_hotkey: default_paste_last_hotkey().to_string(),
            app_aware: true,
            app_rules: default_app_rules(),
            snippets: Vec::new(),
            voice_commands: true,
            live_typing: true,
            auto_stop_silence_secs: 0.0,
            max_dictation_secs: 600,
            warm_up: true,
            run_in_background: true,
            launch_at_login: false,
            appearance: 0,
            keys: ApiKeys::default(),
            onboarded: false,
        }
    }
}

/// Alt/Option+Space on macOS. On Windows, hold Right Alt on its own: one
/// finger, and nothing else uses it on its own.
pub fn default_hotkey() -> &'static str {
    if cfg!(target_os = "macos") {
        "Alt+Space"
    } else {
        "RightAlt"
    }
}

pub fn default_command_hotkey() -> &'static str {
    if cfg!(target_os = "macos") {
        "Alt+Shift+Space"
    } else {
        "Ctrl+Alt+Space"
    }
}

pub fn default_paste_last_hotkey() -> &'static str {
    if cfg!(target_os = "macos") {
        "Alt+Shift+V"
    } else {
        "Ctrl+Alt+V"
    }
}

impl Settings {
    /// The writing style for text going into `app` (None = unknown app).
    /// Returns `Verbatim` when AI polish is off.
    pub fn style_for_app(&self, app: Option<&str>) -> WritingStyle {
        if !self.polish {
            return WritingStyle::Verbatim;
        }
        if self.app_aware
            && let Some(app) = app
        {
            let app = app.to_lowercase();
            for rule in &self.app_rules {
                let key = rule.app.trim().to_lowercase();
                if !key.is_empty() && app.contains(&key) {
                    return rule.style;
                }
            }
        }
        self.style
    }

    pub fn load() -> Self {
        let mut settings = match std::fs::read_to_string(settings_path()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                crate::output::warn(format!(
                    "settings.json could not be read ({e}); using defaults"
                ));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        // Keys still written in settings.json (older versions) move to the
        // password store on this save; the rest come from the store.
        let had_plain_keys = settings.keys != ApiKeys::default();
        crate::secrets::fill_from_store(&mut settings.keys);
        if had_plain_keys {
            let _ = settings.save();
        }
        settings
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        let json = if crate::secrets::save_to_store(&self.keys) {
            let mut on_disk = self.clone();
            on_disk.keys = ApiKeys::default();
            serde_json::to_string_pretty(&on_disk)
        } else {
            serde_json::to_string_pretty(self)
        }
        .map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| format!("Could not save settings: {e}"))?;
        restrict_permissions(&path);
        Ok(())
    }

    /// The API key the current speech-to-text provider needs (empty if none).
    pub fn stt_key(&self) -> &str {
        match self.stt_provider {
            SttProvider::Local => "",
            SttProvider::OpenAi => or_env(&self.keys.openai, "OPENAI_API_KEY"),
            SttProvider::Groq => or_env(&self.keys.groq, "GROQ_API_KEY"),
            SttProvider::OpenRouter => or_env(&self.keys.openrouter, "OPENROUTER_API_KEY"),
            SttProvider::HuggingFace => or_env(&self.keys.huggingface, "HF_TOKEN"),
            SttProvider::Custom | SttProvider::Phonon => &self.keys.custom,
        }
    }

    /// The API key the current AI-writing provider needs (empty if none).
    pub fn llm_key(&self) -> &str {
        match self.llm_provider {
            LlmProvider::OpenRouter => or_env(&self.keys.openrouter, "OPENROUTER_API_KEY"),
            LlmProvider::OpenAi => or_env(&self.keys.openai, "OPENAI_API_KEY"),
            LlmProvider::Groq => or_env(&self.keys.groq, "GROQ_API_KEY"),
            LlmProvider::Ollama => "",
            LlmProvider::Custom => &self.keys.custom,
        }
    }

    /// Is the AI-writing provider set up well enough to try?
    pub fn llm_ready(&self) -> bool {
        crate::demo::on()
            || matches!(self.llm_provider, LlmProvider::Ollama | LlmProvider::Custom)
            || !self.llm_key().trim().is_empty()
    }

    /// Short label like "On-device · ggml-base.en.bin" for chips in the UI.
    pub fn stt_label(&self) -> String {
        let model = self
            .stt_model
            .trim_start_matches("ggml-")
            .trim_end_matches(".bin");
        #[allow(unused_mut)]
        let mut label = format!("{} · {}", self.stt_provider.label(), model);
        #[cfg(feature = "local-whisper")]
        if self.stt_provider == SttProvider::Local
            && crate::transcribe::local::accelerator_if_known().is_some()
        {
            label.push_str(" · GPU");
        }
        label
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &std::path::Path) {
    // On Windows, %APPDATA% is already private to the user account.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_rules_pick_style() {
        let s = Settings {
            polish: true,
            style: WritingStyle::Clean,
            ..Settings::default()
        };
        assert_eq!(s.style_for_app(Some("Mail")), WritingStyle::Email);
        assert_eq!(s.style_for_app(Some("iTerm2")), WritingStyle::Verbatim);
        assert_eq!(s.style_for_app(Some("Figma")), WritingStyle::Clean);
        assert_eq!(s.style_for_app(None), WritingStyle::Clean);
    }

    #[test]
    fn polish_off_means_verbatim() {
        let s = Settings {
            polish: false,
            ..Settings::default()
        };
        assert_eq!(s.style_for_app(Some("Mail")), WritingStyle::Verbatim);
    }

    #[test]
    fn old_settings_files_still_load() {
        let s: Settings = serde_json::from_str(r#"{"hotkey":"F5"}"#).unwrap();
        assert_eq!(s.hotkey, "F5");
        assert!(!s.app_rules.is_empty());
    }
}

// ---------------------------------------------------------------------------
// Keys from the environment or a .env file
// ---------------------------------------------------------------------------

/// The saved key, or else one from the environment / a `.env` file. Keys
/// found this way are only read, never saved to the credential store.
fn or_env<'a>(saved: &'a str, name: &str) -> &'a str {
    if !saved.trim().is_empty() {
        return saved;
    }
    env_keys()
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .unwrap_or(saved)
}

/// Whether a key with this name comes from the environment or `.env`.
pub fn env_has(name: &str) -> bool {
    env_keys().iter().any(|(k, _)| k == name)
}

/// API keys from the process environment, then from the first `.env` found
/// in the working folder, next to the app, or one folder up (so a checkout's
/// `.env` works for `dist\Utter.exe`). Read once.
fn env_keys() -> &'static [(String, String)] {
    static KEYS: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| {
        const NAMES: [&str; 4] = [
            "OPENROUTER_API_KEY",
            "OPENAI_API_KEY",
            "GROQ_API_KEY",
            "HF_TOKEN",
        ];
        let mut found: Vec<(String, String)> = NAMES
            .iter()
            .filter_map(|n| {
                let v = std::env::var(n).ok()?;
                (!v.trim().is_empty()).then(|| (n.to_string(), v.trim().to_string()))
            })
            .collect();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from));
        let candidates = [
            std::env::current_dir().ok(),
            exe_dir.clone(),
            exe_dir.and_then(|d| d.parent().map(PathBuf::from)),
        ];
        if let Some(text) = candidates
            .into_iter()
            .flatten()
            .find_map(|d| std::fs::read_to_string(d.join(".env")).ok())
        {
            for (k, v) in parse_env(&text) {
                if NAMES.contains(&k.as_str()) && !found.iter().any(|(f, _)| *f == k) {
                    found.push((k, v));
                }
            }
        }
        found
    })
}

/// `KEY=value` lines; `#` comments, blank values and quotes are handled.
fn parse_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let (k, v) = line.split_once('=')?;
            let v = v.trim().trim_matches('"').trim_matches('\'').trim();
            (!v.is_empty()).then(|| (k.trim().to_string(), v.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod env_tests {
    #[test]
    fn parses_env_lines() {
        let got = super::parse_env(
            "# comment\nOPENROUTER_API_KEY=\"sk-or-1\"\nexport GROQ_API_KEY = gsk_2\nEMPTY=\n\n",
        );
        assert_eq!(
            got,
            vec![
                ("OPENROUTER_API_KEY".to_string(), "sk-or-1".to_string()),
                ("GROQ_API_KEY".to_string(), "gsk_2".to_string()),
            ]
        );
    }
}
