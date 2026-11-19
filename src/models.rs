//! On-device Whisper models: a curated catalog from Hugging Face, plus any
//! custom GGML model (`owner/repo` + file name, or a direct URL).

use crate::config;
use std::io::{Read, Write};
use std::path::PathBuf;

pub struct CatalogModel {
    pub file: &'static str,
    pub name: &'static str,
    pub size_mb: u32,
    /// Rough RAM while transcribing.
    pub ram: &'static str,
    pub note: &'static str,
    pub english_only: bool,
}

/// All of these live in the `ggerganov/whisper.cpp` repository on Hugging Face.
pub const CATALOG: &[CatalogModel] = &[
    CatalogModel {
        file: "ggml-tiny.en.bin",
        name: "Tiny (English)",
        size_mb: 75,
        ram: "~0.3 GB",
        note: "Instant, rough. Good for testing.",
        english_only: true,
    },
    CatalogModel {
        file: "ggml-base.en.bin",
        name: "Base (English)",
        size_mb: 142,
        ram: "~0.4 GB",
        note: "Fast and decent. Great default for dictation.",
        english_only: true,
    },
    CatalogModel {
        file: "ggml-small.en.bin",
        name: "Small (English)",
        size_mb: 466,
        ram: "~0.9 GB",
        note: "Noticeably more accurate, still quick.",
        english_only: true,
    },
    CatalogModel {
        file: "ggml-base.bin",
        name: "Base (99 languages)",
        size_mb: 142,
        ram: "~0.4 GB",
        note: "Multilingual version of Base.",
        english_only: false,
    },
    CatalogModel {
        file: "ggml-small.bin",
        name: "Small (99 languages)",
        size_mb: 466,
        ram: "~0.9 GB",
        note: "Multilingual, good accuracy.",
        english_only: false,
    },
    CatalogModel {
        file: "ggml-large-v3-turbo-q5_0.bin",
        name: "Large v3 Turbo (compressed)",
        size_mb: 547,
        ram: "~1.0 GB",
        note: "Best accuracy per GB. Recommended for meetings.",
        english_only: false,
    },
    CatalogModel {
        file: "ggml-large-v3-turbo.bin",
        name: "Large v3 Turbo",
        size_mb: 1620,
        ram: "~2.0 GB",
        note: "Top quality. Heavy on an 8 GB machine.",
        english_only: false,
    },
];

pub fn catalog_url(file: &str) -> String {
    format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{file}")
}

/// Turns what the user typed into (download URL, local file name).
///
/// Accepts:
/// * a full `https://huggingface.co/.../resolve/main/model.bin` URL
/// * `owner/repo` plus a file name, e.g. `distil-whisper/distil-large-v3-ggml` + `ggml-distil-large-v3.bin`
pub fn custom_source(repo_or_url: &str, file: &str) -> Result<(String, String), String> {
    let repo_or_url = repo_or_url.trim();
    let file = file.trim();
    if repo_or_url.starts_with("http://") || repo_or_url.starts_with("https://") {
        let name = repo_or_url
            .rsplit('/')
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or("custom-model.bin")
            .split('?')
            .next()
            .unwrap_or("custom-model.bin")
            .to_string();
        return Ok((repo_or_url.to_string(), name));
    }
    if repo_or_url.split('/').count() != 2 {
        return Err("Use the form owner/repo, or paste a full download URL.".into());
    }
    if file.is_empty() {
        return Err("Enter the model's file name (it usually ends in .bin).".into());
    }
    Ok((
        format!("https://huggingface.co/{repo_or_url}/resolve/main/{file}"),
        file.to_string(),
    ))
}

pub fn model_path(file: &str) -> PathBuf {
    config::models_dir().join(file)
}

pub fn is_downloaded(file: &str) -> bool {
    model_path(file).is_file()
}

/// Every model file sitting in the models folder (catalog or custom).
pub fn downloaded_models() -> Vec<(String, u64)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(config::models_dir()) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            // Folders hold other models (speakers, streaming), not Whisper ones.
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if is_dir || name.ends_with(".part") || name.starts_with('.') {
                continue;
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((name, size));
        }
    }
    out.sort();
    out
}

pub fn delete(file: &str) -> Result<(), String> {
    std::fs::remove_file(model_path(file)).map_err(|e| e.to_string())
}

/// Downloads `url` into the models folder as `file`, reporting progress (0.0–1.0).
/// Writes to `file.part` first so a cancelled download never looks complete.
pub fn download(
    url: &str,
    file: &str,
    hf_token: &str,
    mut on_progress: impl FnMut(f32, u64),
) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(None::<std::time::Duration>)
        .connect_timeout(std::time::Duration::from_secs(20))
        .user_agent("Utter/0.1")
        .build()
        .map_err(|e| e.to_string())?;

    let mut req = client.get(url);
    if !hf_token.trim().is_empty() && url.contains("huggingface.co") {
        // Only needed for gated/private repos.
        req = req.bearer_auth(hf_token.trim());
    }
    let mut resp = req.send().map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Download failed: HTTP {} — check the repo and file name.",
            resp.status()
        ));
    }
    let total = resp.content_length().unwrap_or(0);

    let final_path = model_path(file);
    let part_path = final_path.with_extension("part");
    let mut out = std::fs::File::create(&part_path).map_err(|e| e.to_string())?;

    let mut buf = vec![0u8; 256 * 1024];
    let mut done: u64 = 0;
    let mut last_report = std::time::Instant::now();
    loop {
        let n = resp
            .read(&mut buf)
            .map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if last_report.elapsed().as_millis() > 120 {
            last_report = std::time::Instant::now();
            let frac = if total > 0 {
                done as f32 / total as f32
            } else {
                0.0
            };
            on_progress(frac, done);
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);

    if total > 0 && done < total {
        let _ = std::fs::remove_file(&part_path);
        return Err("Download ended early. Please try again.".into());
    }
    let mut head = [0u8; 4];
    let read_head = std::fs::File::open(&part_path).and_then(|mut f| f.read_exact(&mut head));
    if read_head.is_err() || !is_whisper_model(&head) {
        let _ = std::fs::remove_file(&part_path);
        return Err(
            "That file isn't a whisper.cpp model. Use a GGML file: its name usually starts with \"ggml-\" and ends in .bin, often in a repo whose name ends in \"-ggml\"."
                .into(),
        );
    }
    std::fs::rename(&part_path, &final_path).map_err(|e| e.to_string())?;
    on_progress(1.0, done);
    Ok(())
}

/// Whether a file starts like a whisper.cpp (GGML) model. Catches web pages,
/// PyTorch and GGUF files downloaded by mistake.
fn is_whisper_model(head: &[u8]) -> bool {
    // The magic number 0x67676d6c ("ggml"), stored little-endian.
    head.starts_with(b"lmgg")
}

pub fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_repo_and_file() {
        let (url, name) = custom_source(
            "distil-whisper/distil-large-v3-ggml",
            "ggml-distil-large-v3.bin",
        )
        .unwrap();
        assert_eq!(
            url,
            "https://huggingface.co/distil-whisper/distil-large-v3-ggml/resolve/main/ggml-distil-large-v3.bin"
        );
        assert_eq!(name, "ggml-distil-large-v3.bin");
    }

    #[test]
    fn custom_full_url() {
        let (_, name) = custom_source(
            "https://huggingface.co/a/b/resolve/main/m.bin?download=true",
            "",
        )
        .unwrap();
        assert_eq!(name, "m.bin");
    }

    #[test]
    fn spots_whisper_files() {
        assert!(is_whisper_model(b"lmgg "));
        assert!(!is_whisper_model(b"<!DOCTYPE html>"));
        assert!(!is_whisper_model(b"GGUF"));
        assert!(!is_whisper_model(b"lm"));
    }

    #[test]
    fn custom_rejects_garbage() {
        assert!(custom_source("not-a-repo", "x.bin").is_err());
    }
}
