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
            crate::phonon::ensure_running(&base, &settings.stt_model)?;
            let mut result = openai_compatible("Phonon", &base, settings, samples);
            if result
                .as_ref()
                .is_err_and(|e| e.starts_with("Couldn't reach"))
            {
                // The server may have stopped since it last answered: check
                // (starting it again if needed) and try once more.
                crate::phonon::answered(false);
                crate::phonon::ensure_running(&base, &settings.stt_model)?;
                result = openai_compatible("Phonon", &base, settings, samples);
            }
            crate::phonon::answered(result.is_ok());
            result.map_err(|e| {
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
    // Your words: names and terms spelled your way, whatever the engine heard.
    if !vocab.is_empty() {
        t.text = crate::textproc::fix_vocabulary(&t.text, vocab);
        for seg in &mut t.segments {
            seg.text = crate::textproc::fix_vocabulary(&seg.text, vocab);
        }
    }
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
            "Add your {service} API key in Settings → API keys to use {service}."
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
pub(crate) mod local {
    use super::{Segment, Transcript};
    use crate::models;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use whisper_rs::{
        FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
    };

    /// A model ready to run. Loading takes a second or two and setting up its
    /// working memory another 50–100 ms, so both are kept between dictations.
    struct Loaded {
        path: PathBuf,
        state: WhisperState,
        /// Read from the model itself, so custom models with any file name
        /// are handled right (English-only ones skip language detection).
        multilingual: bool,
        /// Keeps the model alive for `state`.
        _ctx: WhisperContext,
    }

    static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);

    pub fn available() -> bool {
        true
    }

    /// The graphics card Whisper runs on (its index and name), picked once.
    static GPU: std::sync::OnceLock<Option<(i32, String)>> = std::sync::OnceLock::new();

    /// The graphics card Whisper runs on, e.g. "NVIDIA GeForce GTX 1650 Ti",
    /// or None when it runs on the processor.
    pub fn accelerator() -> Option<String> {
        GPU.get_or_init(pick_gpu).as_ref().map(|g| g.1.clone())
    }

    /// The same, without waiting: None until `accelerator` has run once
    /// (finding the cards takes a moment, so the UI never asks first).
    pub fn accelerator_if_known() -> Option<String> {
        GPU.get().and_then(|g| g.as_ref().map(|g| g.1.clone()))
    }

    /// UTTER_GPU=off runs on the processor; UTTER_GPU=<n> picks a device.
    fn gpu_override() -> Option<String> {
        std::env::var("UTTER_GPU")
            .ok()
            .map(|v| v.trim().to_lowercase())
    }

    /// With Vulkan, every graphics chip shows up, built-in ones often first.
    /// A dedicated card is many times faster (base.en: ~115 ms against
    /// ~1 s for 10 s of speech on a GTX 1650 Ti), so prefer it.
    #[cfg(feature = "vulkan")]
    fn pick_gpu() -> Option<(i32, String)> {
        let devices = whisper_rs::vulkan::list_devices();
        match gpu_override().as_deref() {
            Some("off") | Some("cpu") => return None,
            Some(n) => {
                if let Ok(id) = n.parse::<i32>() {
                    return devices
                        .iter()
                        .find(|d| d.id == id)
                        .map(|d| (d.id, d.name.clone()));
                }
            }
            None => {}
        }
        let score = |name: &str| -> i32 {
            let n = name.to_lowercase();
            if n.contains("llvmpipe") || n.contains("microsoft basic") || n.contains("swiftshader")
            {
                -1
            } else if [
                "nvidia",
                "geforce",
                "quadro",
                "rtx",
                "radeon rx",
                "radeon pro",
                "intel(r) arc",
                "intel arc",
            ]
            .iter()
            .any(|k| n.contains(k))
            {
                2
            } else {
                1
            }
        };
        devices
            .iter()
            .filter(|d| score(&d.name) > 0)
            .max_by_key(|d| (score(&d.name), d.vram.total))
            .map(|d| (d.id, d.name.clone()))
    }

    #[cfg(all(not(feature = "vulkan"), any(feature = "cuda", feature = "metal")))]
    fn pick_gpu() -> Option<(i32, String)> {
        if matches!(gpu_override().as_deref(), Some("off") | Some("cpu")) {
            return None;
        }
        let name = if cfg!(feature = "metal") {
            "Apple GPU"
        } else {
            "NVIDIA GPU (CUDA)"
        };
        Some((0, name.to_string()))
    }

    #[cfg(not(any(feature = "vulkan", feature = "cuda", feature = "metal")))]
    fn pick_gpu() -> Option<(i32, String)> {
        let _ = gpu_override;
        None
    }

    fn load(path: &PathBuf) -> Result<Loaded, String> {
        let mut params = WhisperContextParameters::default();
        // Flash attention: faster encoding, same text.
        params.flash_attn(true);
        match GPU.get_or_init(pick_gpu) {
            Some((id, _)) => {
                params.use_gpu(true);
                params.gpu_device(*id);
            }
            None => {
                params.use_gpu(false);
            }
        }
        let ctx = WhisperContext::new_with_params(path, params)
            .map_err(|e| format!("Couldn't load the Whisper model: {e:?}"))?;
        let state = ctx
            .create_state()
            .map_err(|e| format!("Whisper failed to start: {e:?}"))?;
        free_at_exit();
        Ok(Loaded {
            path: path.clone(),
            state,
            multilingual: ctx.is_multilingual(),
            _ctx: ctx,
        })
    }

    /// Loads a model ahead of time so the first dictation doesn't wait for it.
    pub fn preload(model_file: &str) {
        let path = models::model_path(model_file);
        if !path.is_file() {
            return;
        }
        {
            let Ok(mut slot) = LOADED.lock() else {
                return;
            };
            if slot.as_ref().is_some_and(|l| l.path == path) {
                return;
            }
            *slot = None; // free the old model first
            match load(&path) {
                Ok(l) => *slot = Some(l),
                Err(_) => return,
            }
        }
        // The first run is slower (buffers are sized on first use), so do one
        // on a second of silence now rather than on your first dictation.
        let _ = transcribe(model_file, &[0.0; 16_000], "en", "");
    }

    /// On macOS, quitting from the menu, with ⌘Q or a Quit event ends the
    /// process from inside AppKit, without returning to `main`. Then ggml's
    /// Metal backend finds a model still loaded while it shuts down and
    /// aborts (a crash report on every Quit). Exit handlers run newest
    /// first, so one registered after Metal started frees the model before
    /// Metal shuts down.
    #[cfg(target_os = "macos")]
    fn free_at_exit() {
        unsafe extern "C" {
            fn atexit(callback: extern "C" fn()) -> i32;
        }
        extern "C" fn free() {
            // Never wait at exit: if a transcription holds the lock, skip.
            if let Ok(mut slot) = LOADED.try_lock() {
                *slot = None;
            }
        }
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe {
            atexit(free);
        });
    }

    #[cfg(not(target_os = "macos"))]
    fn free_at_exit() {}

    /// Frees the model's memory (e.g. after switching to a cloud engine).
    pub fn unload() {
        if let Ok(mut slot) = LOADED.lock() {
            *slot = None;
        }
    }

    /// Whisper runs fastest with one thread per physical core: hyper-threads
    /// share a core's math units and only add waiting. UTTER_WHISPER_THREADS
    /// overrides it.
    fn threads() -> i32 {
        static THREADS: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        *THREADS.get_or_init(|| {
            if let Some(n) = std::env::var("UTTER_WHISPER_THREADS")
                .ok()
                .and_then(|v| v.parse::<i32>().ok())
                .filter(|n| *n > 0)
            {
                return n;
            }
            let logical = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4);
            let cores = physical_cores().unwrap_or(logical);
            cores.clamp(1, 8) as i32
        })
    }

    /// The number of physical CPU cores (not counting hyper-threads).
    #[cfg(target_os = "windows")]
    fn physical_cores() -> Option<usize> {
        // SYSTEM_LOGICAL_PROCESSOR_INFORMATION is 32 bytes on 64-bit Windows:
        // a mask (8), the relationship (4, padded to 8), then a 16-byte union.
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Info {
            mask: usize,
            relationship: u32,
            rest: [u64; 2],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLogicalProcessorInformation(buf: *mut Info, len: *mut u32) -> i32;
        }
        let mut len = 0u32;
        unsafe { GetLogicalProcessorInformation(std::ptr::null_mut(), &mut len) };
        let count = len as usize / std::mem::size_of::<Info>();
        if count == 0 {
            return None;
        }
        let empty = Info {
            mask: 0,
            relationship: 0,
            rest: [0; 2],
        };
        let mut buf = vec![empty; count];
        if unsafe { GetLogicalProcessorInformation(buf.as_mut_ptr(), &mut len) } == 0 {
            return None;
        }
        // Relationship 0 = RelationProcessorCore: one entry per physical core.
        let cores = buf.iter().filter(|i| i.relationship == 0).count();
        (cores > 0).then_some(cores)
    }

    /// The number of physical CPU cores (macOS: the performance cores).
    #[cfg(not(target_os = "windows"))]
    fn physical_cores() -> Option<usize> {
        let key = if cfg!(target_os = "macos") {
            "hw.perflevel0.physicalcpu"
        } else {
            return None;
        };
        let out = std::process::Command::new("sysctl")
            .args(["-n", key])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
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
        if slot.as_ref().is_none_or(|l| l.path != path) {
            *slot = None; // free the old model before loading the new one
            *slot = Some(load(&path)?);
        }
        let loaded = slot.as_mut().expect("model was just loaded");

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(threads());
        params.set_translate(false);
        let lang = if !loaded.multilingual {
            "en" // English-only model: skip language detection
        } else if language.is_empty() {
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

        let secs = audio.len() as f32 / 16_000.0;
        if secs < 28.0 {
            // Whisper always encodes a 30 s window. For a short clip, a window
            // sized to the audio (plus a margin) is several times faster.
            // (22 s → 0.75 s for a 10 s clip with base.en on a 4-core laptop.)
            // At least 256 frames (5 s): smaller windows are ~100 ms faster
            // but make Whisper loop on short clips ("Let's ship. Let's ship.").
            let frames = ((secs + 1.5) / 30.0 * 1500.0).ceil() as i32;
            params.set_audio_ctx(((frames + 63) / 64 * 64).clamp(256, 1500));
        }
        if secs < 20.0 {
            // A short clip can't hold more than about 6 tokens a second. The
            // cap stops Whisper's rare repeat loops (hearing a sentence
            // twice), which are also slow. (No-timestamps mode made those
            // loops more likely and wasn't faster, so timestamps stay on.)
            params.set_max_tokens((secs * 8.0) as i32 + 16);
        }

        let state = &mut loaded.state;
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
            let (start, end) = (
                seg.start_timestamp() as f32 / 100.0,
                seg.end_timestamp() as f32 / 100.0,
            );
            segments.push(Segment {
                start,
                end,
                text: piece,
                speaker: String::new(),
            });
        }
        Ok(Transcript { text, segments })
    }
}

#[cfg(not(feature = "local-whisper"))]
pub(crate) mod local {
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

    /// Times on-device Whisper on a WAV file. Run with:
    /// UTTER_BENCH_WAV=clip.wav cargo test --release bench_local -- --ignored --nocapture
    #[cfg(feature = "local-whisper")]
    #[test]
    #[ignore]
    fn bench_local() {
        let Ok(path) = std::env::var("UTTER_BENCH_WAV") else {
            return;
        };
        let mut reader = hound::WavReader::open(path).expect("wav");
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect();
        let model = std::env::var("UTTER_BENCH_MODEL").unwrap_or("ggml-base.en.bin".into());
        let lang = std::env::var("UTTER_BENCH_LANG").unwrap_or("auto".into());
        let t = std::time::Instant::now();
        super::local::preload(&model);
        println!("load: {:?}", t.elapsed());
        for run in 0..5 {
            let t = std::time::Instant::now();
            let out = super::local::transcribe(&model, &samples, &lang, "").expect("transcribe");
            println!(
                "run {run}: {:?} for {:.1}s audio: {}",
                t.elapsed(),
                samples.len() as f32 / 16000.0,
                out.text
            );
        }
        // Free it before exit, or ggml's Metal backend aborts the test run.
        super::local::unload();
    }

    /// On-device Whisper, then the tidy-up used without an AI service, on a
    /// WAV with ums in it. Run with:
    /// UTTER_CLEAN_WAV=clip.wav cargo test --release clean_end_to_end -- --ignored --nocapture
    #[cfg(feature = "local-whisper")]
    #[test]
    #[ignore]
    fn clean_end_to_end() {
        let Ok(path) = std::env::var("UTTER_CLEAN_WAV") else {
            return;
        };
        let mut reader = hound::WavReader::open(path).expect("wav");
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect();
        let model = "ggml-base.en.bin";
        super::local::preload(model);
        let raw = super::local::transcribe(model, &samples, "en", "")
            .expect("transcribe")
            .text;
        // The same order as a dictation: drop sound tags, voice commands, tidy.
        let shaped = crate::textproc::clean_up(&crate::textproc::apply_voice_commands(
            &super::clean_text(&raw),
        ));
        assert!(!shaped.contains('['), "a sound tag was left in: {shaped}");
        println!("heard:   {raw}");
        println!("cleaned: {shaped}");
        let lower = shaped.to_lowercase();
        for filler in [" um ", " uh ", "um,", "uh,"] {
            assert!(
                !format!(" {lower} ").contains(filler),
                "{filler:?} left in: {shaped}"
            );
        }
    }

    /// Times on-device Whisper on the first 1-7 s of a WAV (a live look).
    #[cfg(feature = "local-whisper")]
    #[test]
    #[ignore]
    fn bench_looks() {
        let Ok(path) = std::env::var("UTTER_BENCH_WAV") else {
            return;
        };
        let mut reader = hound::WavReader::open(path).expect("wav");
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect();
        let model = std::env::var("UTTER_BENCH_MODEL").unwrap_or("ggml-base.en.bin".into());
        super::local::preload(&model);
        for secs in [1.0f32, 1.5, 2.0, 3.0, 4.0, 5.0, 7.0] {
            let n = ((secs * 16000.0) as usize).min(samples.len());
            let mut best = std::time::Duration::MAX;
            let mut text = String::new();
            for _ in 0..3 {
                let t = std::time::Instant::now();
                text = super::local::transcribe(&model, &samples[..n], "en", "")
                    .expect("t")
                    .text;
                best = best.min(t.elapsed());
            }
            println!("look {secs}s: {best:?}: {text}");
        }
        super::local::unload();
    }

    /// Sends a WAV file through a provider the way a dictation does. Run with:
    /// UTTER_BENCH_WAV=clip.wav UTTER_BENCH_PROVIDER=Phonon UTTER_BENCH_MODEL=phonon-2.5-en
    ///   cargo test --release bench_provider -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_provider() {
        let (Ok(path), Ok(provider)) = (
            std::env::var("UTTER_BENCH_WAV"),
            std::env::var("UTTER_BENCH_PROVIDER"),
        ) else {
            return;
        };
        let mut reader = hound::WavReader::open(path).expect("wav");
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect();
        let mut settings = crate::config::Settings::default();
        settings.stt_provider =
            serde_json::from_value(serde_json::Value::String(provider)).expect("provider name");
        settings.stt_model = std::env::var("UTTER_BENCH_MODEL")
            .unwrap_or_else(|_| settings.stt_provider.default_model().to_string());
        settings.stt_base_url = std::env::var("UTTER_BENCH_URL").unwrap_or_default();
        if let Ok(k) = std::env::var("UTTER_BENCH_KEY") {
            settings.keys.openai = k.clone();
            settings.keys.groq = k.clone();
            settings.keys.openrouter = k.clone();
            settings.keys.huggingface = k;
        }
        for run in 0..5 {
            let t = std::time::Instant::now();
            let out = super::transcribe(&settings, &samples);
            println!("run {run}: {:?}: {:?}", t.elapsed(), out.map(|t| t.text));
        }
    }

    #[test]
    fn strips_whisper_noise_tags() {
        assert_eq!(clean_text(" [BLANK_AUDIO] "), "");
        assert_eq!(clean_text("Hello (music) world"), "Hello world");
        assert_eq!(clean_text("Call me (maybe) later"), "Call me (maybe) later");
    }
}
