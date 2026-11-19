//! True streaming speech-to-text: NVIDIA's Nemotron Speech Streaming model,
//! run on this computer by sherpa-onnx.
//!
//! Unlike Whisper or Phonon, which hear a whole clip at once (so live typing
//! has to look at the phrase again and again), a streaming model takes the
//! audio in small chunks (160 ms) as you speak and only ever works on the new
//! chunk. Its words come out in step with your voice at a fixed, small cost.
//!
//! The model lives in `<data dir>/streaming/<model folder>` with
//! `encoder*.onnx`, `decoder*.onnx`, `joiner*.onnx` and `tokens.txt`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig, OnlineStream};

use crate::audio::TARGET_RATE;
use crate::config;

/// Silence added after you stop, so the model hears the end of the last word.
const TAIL_SECS: f32 = 0.6;

/// The folder holding the streaming models.
pub fn models_dir() -> PathBuf {
    config::data_dir().join("streaming")
}

/// The four files a model needs, found in its folder.
struct ModelFiles {
    encoder: PathBuf,
    decoder: PathBuf,
    joiner: PathBuf,
    tokens: PathBuf,
}

fn find_model() -> Option<ModelFiles> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(models_dir())
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.into_iter().find_map(|dir| {
        let pick = |stem: &str| -> Option<PathBuf> {
            let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
                .ok()?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    name.starts_with(stem) && name.ends_with(".onnx")
                })
                .collect();
            // Prefer the int8 files: a quarter of the size, nearly as accurate.
            found.sort_by_key(|p| !p.to_string_lossy().contains("int8"));
            found.into_iter().next()
        };
        let tokens = dir.join("tokens.txt");
        Some(ModelFiles {
            encoder: pick("encoder")?,
            decoder: pick("decoder")?,
            joiner: pick("joiner")?,
            tokens: tokens.is_file().then_some(tokens)?,
        })
    })
}

/// Whether a streaming model is installed.
pub fn available() -> bool {
    find_model().is_some()
}

/// The loaded model, kept between dictations (loading takes about a second).
static LOADED: Mutex<Option<Arc<OnlineRecognizer>>> = Mutex::new(None);

fn threads() -> i32 {
    if let Some(n) = std::env::var("UTTER_STREAM_THREADS")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|n| *n > 0)
    {
        return n;
    }
    // Each 160 ms chunk is small: a few threads help, more just wait on
    // each other (and take cores from the app you're typing into).
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (logical / 2).clamp(1, 4) as i32
}

fn recognizer() -> Result<Arc<OnlineRecognizer>, String> {
    let mut slot = LOADED.lock().map_err(|_| "The streaming model is busy.")?;
    if let Some(r) = slot.as_ref() {
        return Ok(r.clone());
    }
    let files = find_model().ok_or_else(|| {
        format!(
            "No streaming model found in {}. Put the Nemotron streaming model's folder there.",
            models_dir().display()
        )
    })?;
    let s = |p: &PathBuf| Some(p.to_string_lossy().into_owned());
    let mut cfg = OnlineRecognizerConfig::default();
    cfg.model_config.transducer.encoder = s(&files.encoder);
    cfg.model_config.transducer.decoder = s(&files.decoder);
    cfg.model_config.transducer.joiner = s(&files.joiner);
    cfg.model_config.tokens = s(&files.tokens);
    cfg.model_config.num_threads = threads();
    cfg.model_config.provider = Some("cpu".into());
    cfg.decoding_method = Some("greedy_search".into());
    // Utter cuts phrases itself; the model's own endpoints only start a new
    // segment (it keeps its memory short).
    cfg.enable_endpoint = true;
    cfg.rule1_min_trailing_silence = 2.4;
    cfg.rule2_min_trailing_silence = 0.8;
    cfg.rule3_min_utterance_length = 20.0;
    let rec = OnlineRecognizer::create(&cfg)
        .ok_or("The streaming model couldn't be loaded (a file may be damaged).")?;
    let rec = Arc::new(rec);
    *slot = Some(rec.clone());
    Ok(rec)
}

/// Loads the model ahead of the first dictation.
pub fn preload() {
    if let Ok(rec) = recognizer() {
        // The first decode sets up buffers; do it now on a bit of silence.
        let mut s = Session::with(rec);
        s.feed(&[0.0; TARGET_RATE as usize / 2]);
        let _ = s.finish();
    }
}

/// Frees the model's memory.
pub fn unload() {
    if let Ok(mut slot) = LOADED.lock() {
        *slot = None;
    }
}

/// One dictation: feed it audio as it comes; it tells you the text so far.
pub struct Session {
    rec: Arc<OnlineRecognizer>,
    stream: OnlineStream,
    /// Text of the segments the model has already closed.
    closed: String,
    /// The whole text last reported.
    last: String,
}

impl Session {
    pub fn new() -> Result<Self, String> {
        Ok(Self::with(recognizer()?))
    }

    fn with(rec: Arc<OnlineRecognizer>) -> Self {
        let stream = rec.create_stream();
        Self {
            rec,
            stream,
            closed: String::new(),
            last: String::new(),
        }
    }

    /// Takes 16 kHz mono audio; returns the whole text so far if it changed.
    pub fn feed(&mut self, samples: &[f32]) -> Option<String> {
        if !samples.is_empty() {
            self.stream.accept_waveform(TARGET_RATE as i32, samples);
        }
        self.decode()
    }

    fn decode(&mut self) -> Option<String> {
        while self.rec.is_ready(&self.stream) {
            self.rec.decode(&self.stream);
        }
        let current = self
            .rec
            .get_result(&self.stream)
            .map(|r| r.text.trim().to_string())
            .unwrap_or_default();
        let text = join(&self.closed, &current);
        if self.rec.is_endpoint(&self.stream) {
            self.closed = text.clone();
            self.rec.reset(&self.stream);
        }
        (text != self.last).then(|| {
            self.last = text.clone();
            text
        })
    }

    /// You stopped: hears the end of the audio and returns the final text.
    pub fn finish(mut self) -> String {
        let tail = vec![0.0; (TARGET_RATE as f32 * TAIL_SECS) as usize];
        self.stream.accept_waveform(TARGET_RATE as i32, &tail);
        self.stream.input_finished();
        self.decode();
        self.last
    }
}

fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a} {b}"),
    }
}

/// A whole clip at once (meetings, files, the non-live path).
pub fn transcribe(samples: &[f32]) -> Result<String, String> {
    let mut s = Session::new()?;
    // Feed in chunks like a mic would, so the model's memory stays bounded.
    for chunk in samples.chunks(TARGET_RATE as usize) {
        s.feed(chunk);
    }
    Ok(s.finish())
}

#[cfg(test)]
mod tests {
    /// Speed on a real clip, fed in 20 ms pieces like the mic:
    ///   UTTER_BENCH_WAV=clip.wav cargo test --release bench_streaming -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_streaming() {
        let Ok(path) = std::env::var("UTTER_BENCH_WAV") else {
            return;
        };
        let mut reader = hound::WavReader::open(path).expect("wav");
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect();
        let t = std::time::Instant::now();
        super::preload();
        println!("load: {:?}", t.elapsed());
        for run in 0..3 {
            let t = std::time::Instant::now();
            let mut s = super::Session::new().expect("model");
            let mut worst = std::time::Duration::ZERO;
            let mut updates = 0;
            for chunk in samples.chunks(320) {
                let c = std::time::Instant::now();
                if let Some(text) = s.feed(chunk) {
                    updates += 1;
                    if run == 0 {
                        println!("  {:.2}s: {text}", t.elapsed().as_secs_f32());
                    }
                }
                worst = worst.max(c.elapsed());
            }
            let fed = t.elapsed();
            let f = std::time::Instant::now();
            let text = s.finish();
            println!(
                "run {run}: {:.1}s of audio in {fed:?} ({updates} updates, worst chunk {worst:?}), finish {:?}: {text}",
                samples.len() as f32 / 16000.0,
                f.elapsed()
            );
        }
    }
}
