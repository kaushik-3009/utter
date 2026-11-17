//! Speech → text. One function, `transcribe`, that dispatches to whichever
//! engine the user picked: on-device Whisper or a bring-your-own-key service.

use crate::audio;
use crate::config::{Settings, SttProvider};
use crate::net;
use base64::Engine as _;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Segment {
    /// Seconds from the start of the audio.
    pub start: f32,
    pub end: f32,
    pub text: String,
    /// "Me" (microphone) or "Them" (computer audio) in meetings; empty otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub speaker: String,
}

#[derive(Clone, Debug, Default)]
pub struct Transcript {
    pub text: String,
    pub segments: Vec<Segment>,
}

/// `samples` must be 16 kHz mono.
pub fn transcribe(settings: &Settings, samples: &[f32]) -> Result<Transcript, String> {
    let duration = audio::duration_secs(samples);
    let language = settings.language.trim();
    let vocab = settings.vocabulary.trim();

    let mut t = match settings.stt_provider {
        SttProvider::Local => local::transcribe(&settings.stt_model, samples, language, vocab)?,
        SttProvider::OpenAi => {
            openai_compatible("OpenAI", "https://api.openai.com/v1", settings, samples)?
        }
        SttProvider::Groq => {
            openai_compatible("Groq", "https://api.groq.com/openai/v1", settings, samples)?
        }
        SttProvider::Custom => {
            let base = settings.stt_base_url.clone();
            openai_compatible("Your server", &base, settings, samples)?
        }
        SttProvider::Phonon => {
            let base = if settings.stt_base_url.trim().is_empty() {
                crate::config::PHONON_URL.to_string()
            } else {
                settings.stt_base_url.clone()
            };
            openai_compatible("Phonon", &base, settings, samples).map_err(|e| {
                format!(
                    "{e} Is the Phonon server running? Start it with: fermion serve {}",
                    settings.stt_model.trim()
                )
            })?
        }
        SttProvider::OpenRouter => openrouter(settings, samples)?,
        SttProvider::HuggingFace => huggingface(settings, samples)?,
    };

    t.text = clean_text(&t.text);
    if t.segments.is_empty() && !t.text.is_empty() {
        // Cloud engines return plain text: treat the whole clip as one segment.
        t.segments.push(Segment {
            start: 0.0,
            end: duration,
            text: t.text.clone(),
            speaker: String::new(),
        });
    }
    Ok(t)
}

/// Whisper sometimes "hears" things in silence. Strip the usual suspects.
fn clean_text(s: &str) -> String {
    let mut out = String::new();
    for word in s.split_whitespace() {
        let w = word.trim();
        // "[BLANK_AUDIO]", "[MUSIC]", "(music)" ... but keep normal "(maybe)".
        let noise = (w.starts_with('[') && w.ends_with(']')) || is_sound_tag(w);
        if noise {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out.trim().to_string()
}

fn is_sound_tag(w: &str) -> bool {
    if !(w.starts_with('(') && w.ends_with(')')) {
        return false;
    }
    let inner = w.trim_matches(|c| c == '(' || c == ')').to_lowercase();
    matches!(
        inner.as_str(),
        "music" | "silence" | "applause" | "laughs" | "laughter" | "coughs" | "inaudible" | "noise"
    )
}

fn check_key(settings: &Settings, service: &str) -> Result<String, String> {
    let key = settings.stt_key().trim().to_string();
    if key.is_empty()
        && !matches!(
            settings.stt_provider,
            SttProvider::Custom | SttProvider::Phonon
        )
    {
        return Err(format!(
            "Add your {service} API key in Settings → Keys to use {service}."
        ));
    }
    Ok(key)
}

// ---------------------------------------------------------------------------
// OpenAI-style /audio/transcriptions (OpenAI, Groq, self-hosted servers)
// ---------------------------------------------------------------------------

fn openai_compatible(
    service: &str,
    base_url: &str,
    settings: &Settings,
    samples: &[f32],
) -> Result<Transcript, String> {
    let key = check_key(settings, service)?;
    let wav = audio::to_wav_bytes(samples)?;
    let file = reqwest::blocking::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .map_err(|e| e.to_string())?;
    let mut form = reqwest::blocking::multipart::Form::new()
        .part("file", file)
        .text("model", settings.stt_model.trim().to_string())
        .text("response_format", "json");
    let lang = settings.language.trim();
    if !lang.is_empty() && lang != "auto" {
        form = form.text("language", lang.to_string());
    }
    if !settings.vocabulary.trim().is_empty() {
        form = form.text("prompt", settings.vocabulary.trim().to_string());
    }

    let client = net::client(180)?;
    let mut req = client
        .post(net::join_url(base_url, "audio/transcriptions"))
        .multipart(form);
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let json = net::send_json(req, service)?;
    let text = json
        .get("text")
        .and_then(|t| t.as_str())
        .ok_or_else(|| format!("{service} replied without any text."))?;
    Ok(Transcript {
        text: text.to_string(),
        segments: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// OpenRouter: audio goes to an audio-capable chat model as `input_audio`.
// ---------------------------------------------------------------------------

fn openrouter(settings: &Settings, samples: &[f32]) -> Result<Transcript, String> {
    let key = check_key(settings, "OpenRouter")?;
    let wav = audio::to_wav_bytes(samples)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&wav);

    let mut instruction = String::from(
        "Transcribe this audio verbatim. Output only the transcript text — no quotes, no labels, no commentary. If nothing is said, output nothing.",
    );
    let lang = settings.language.trim();
    if !lang.is_empty() && lang != "auto" {
        instruction.push_str(&format!(" The language is '{lang}'."));
    }
    if !settings.vocabulary.trim().is_empty() {
        instruction.push_str(&format!(
            " These names and terms may appear; spell them exactly like this: {}.",
            settings.vocabulary.trim()
        ));
    }

    let body = serde_json::json!({
        "model": settings.stt_model.trim(),
        "temperature": 0,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": instruction },
                { "type": "input_audio", "input_audio": { "data": b64, "format": "wav" } }
            ]
        }]
    });

    let client = net::client(180)?;
    let req = client
        .post("https://openrouter.ai/api/v1/chat/completions")
        .bearer_auth(key)
        .header("X-Title", "Utter")
        .json(&body);
    let json = net::send_json(req, "OpenRouter")?;
    let text = json
        .pointer("/choices/0/message/content")
        .and_then(|t| t.as_str())
        .ok_or_else(|| {
            "OpenRouter replied without any text. Is this model able to listen to audio?"
                .to_string()
        })?;
    Ok(Transcript {
        text: text.to_string(),
        segments: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Hugging Face Inference Providers: raw audio bytes in, {"text": ...} out.
// ---------------------------------------------------------------------------

fn huggingface(settings: &Settings, samples: &[f32]) -> Result<Transcript, String> {
    let key = check_key(settings, "Hugging Face")?;
    let wav = audio::to_wav_bytes(samples)?;
    let model = settings.stt_model.trim();
    let url = format!("https://router.huggingface.co/hf-inference/models/{model}");

    let client = net::client(180)?;
    let req = client
        .post(url)
        .bearer_auth(key)
        .header("Content-Type", "audio/wav")
        .body(wav);
    let json = net::send_json(req, "Hugging Face")?;
    let text = json
        .get("text")
        .and_then(|t| t.as_str())
        .ok_or_else(|| "Hugging Face replied without any text.".to_string())?;
    Ok(Transcript {
        text: text.to_string(),
        segments: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// On-device whisper.cpp
// ---------------------------------------------------------------------------

#[cfg(feature = "local-whisper")]
mod local {
    use super::{Segment, Transcript};
    use crate::models;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    /// Loading a model takes a second or two, so keep the last one in memory.
    static LOADED: Mutex<Option<(PathBuf, WhisperContext)>> = Mutex::new(None);

    pub fn available() -> bool {
        true
    }

    /// Loads a model ahead of time so the first dictation doesn't wait for it.
    pub fn preload(model_file: &str) {
        let path = models::model_path(model_file);
        if !path.is_file() {
            return;
        }
        if let Ok(mut slot) = LOADED.lock() {
            if slot.as_ref().map(|(p, _)| p == &path).unwrap_or(false) {
                return;
            }
            *slot = None;
            if let Ok(ctx) =
                WhisperContext::new_with_params(&path, WhisperContextParameters::default())
            {
                *slot = Some((path, ctx));
            }
        }
    }

    /// Frees the model's memory (e.g. after switching to a cloud engine).
    pub fn unload() {
        if let Ok(mut slot) = LOADED.lock() {
            *slot = None;
        }
    }

    pub fn transcribe(
        model_file: &str,
        samples: &[f32],
        language: &str,
        vocabulary: &str,
    ) -> Result<Transcript, String> {
        let path = models::model_path(model_file);
        if !path.is_file() {
            return Err(format!(
                "The model \"{model_file}\" isn't downloaded yet. Get it on the Models page."
            ));
        }

        let mut slot = LOADED.lock().map_err(|_| "Whisper is busy.".to_string())?;
        if slot.as_ref().map(|(p, _)| p != &path).unwrap_or(true) {
            *slot = None; // free the old model before loading the new one
            let ctx = WhisperContext::new_with_params(&path, WhisperContextParameters::default())
                .map_err(|e| format!("Couldn't load the Whisper model: {e:?}"))?;
            *slot = Some((path.clone(), ctx));
        }
        let (_, ctx) = slot.as_ref().expect("model was just loaded");

        let mut state = ctx
            .create_state()
            .map_err(|e| format!("Whisper failed to start: {e:?}"))?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8) as i32;
        params.set_n_threads(threads);
        params.set_translate(false);
        let lang = if language.is_empty() {
            "auto"
        } else {
            language
        };
        params.set_language(Some(lang));
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        params.set_suppress_blank(true);
        params.set_no_context(true);
        if !vocabulary.is_empty() {
            params.set_initial_prompt(vocabulary);
        }

        // whisper.cpp wants at least ~1 s of audio; pad short clips with silence.
        let mut audio = samples.to_vec();
        if audio.len() < 17_600 {
            audio.resize(17_600, 0.0);
        }

        state
            .full(params, &audio)
            .map_err(|e| format!("Whisper failed: {e:?}"))?;

        let mut segments = Vec::new();
        let mut text = String::new();
        for seg in state.as_iter() {
            let piece = seg
                .to_str_lossy()
                .map(|c| c.to_string())
                .unwrap_or_default();
            let piece = piece.trim().to_string();
            if piece.is_empty() {
                continue;
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&piece);
            segments.push(Segment {
                start: seg.start_timestamp() as f32 / 100.0,
                end: seg.end_timestamp() as f32 / 100.0,
                text: piece,
                speaker: String::new(),
            });
        }
        Ok(Transcript { text, segments })
    }
}

#[cfg(not(feature = "local-whisper"))]
mod local {
    use super::Transcript;

    pub fn available() -> bool {
        false
    }

    pub fn unload() {}

    pub fn preload(_: &str) {}

    pub fn transcribe(_: &str, _: &[f32], _: &str, _: &str) -> Result<Transcript, String> {
        Err("This build doesn't include on-device Whisper. Rebuild with the `local-whisper` feature, or pick a cloud engine in Models.".into())
    }
}

pub use local::{available as local_available, preload as preload_local, unload as unload_local};

#[cfg(test)]
mod tests {
    use super::clean_text;

    #[test]
    fn strips_whisper_noise_tags() {
        assert_eq!(clean_text(" [BLANK_AUDIO] "), "");
        assert_eq!(clean_text("Hello (music) world"), "Hello world");
        assert_eq!(clean_text("Call me (maybe) later"), "Call me (maybe) later");
    }
}
