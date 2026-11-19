//! Choose the speech engine (on-device or bring-your-own-key) and the AI that
//! polishes text and writes meeting notes.

use super::{AppState, Ctl, ModelRow, strings};
use crate::config::{LlmProvider, Settings, SttProvider};
use crate::engine::{Cmd, DownloadState};
use crate::models;
use slint::{ComponentHandle, SharedString};
use std::collections::BTreeMap;
use std::rc::Rc;

pub(super) fn wire(ctl: &Rc<Ctl>) {
    let state = ctl.app.global::<AppState>();
    {
        let c = ctl.clone();
        state.on_pick_stt(move |i| {
            let Some(&p) = usize::try_from(i)
                .ok()
                .and_then(|i| SttProvider::ALL.get(i))
            else {
                return;
            };
            c.update_settings(|s| {
                if s.stt_provider == p {
                    return;
                }
                s.stt_provider = p;
                if p == SttProvider::Phonon {
                    s.stt_base_url = crate::config::PHONON_URL.to_string();
                }
                s.stt_model = if p == SttProvider::Local {
                    // Prefer a model that's already downloaded.
                    models::downloaded_models()
                        .first()
                        .map(|(f, _)| f.clone())
                        .unwrap_or_else(|| p.default_model().to_string())
                } else {
                    p.default_model().to_string()
                };
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_pick_llm(move |i| {
            let Some(&p) = usize::try_from(i)
                .ok()
                .and_then(|i| LlmProvider::ALL.get(i))
            else {
                return;
            };
            c.update_settings(|s| {
                if s.llm_provider == p {
                    return;
                }
                // Remember this service's model, and bring back the other's.
                let old = s.llm_provider.label().to_string();
                s.llm_models.insert(old, s.llm_model.clone());
                s.llm_provider = p;
                s.llm_base_url = p.default_base_url().to_string();
                s.llm_model = s
                    .llm_models
                    .get(p.label())
                    .filter(|m| !m.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| p.default_model().to_string());
            });
        });
    }
    {
        let c = ctl.clone();
        state.on_download_model(move |file| {
            let file = file.to_string();
            if !models::CATALOG.iter().any(|m| m.file == file) {
                return; // custom models are downloaded from their own form
            }
            c.send(Cmd::Download {
                url: models::catalog_url(&file),
                file: file.clone(),
            });
            if !models::is_downloaded(&c.settings().stt_model) {
                // Nothing usable yet: make this the active model once it lands.
                c.update_settings(|s| s.stt_model = file);
            }
        });
    }
    {
        let c = ctl.clone();
        state.on_use_model(move |file| c.update_settings(|s| s.stt_model = file.to_string()));
    }
    {
        let c = ctl.clone();
        state.on_delete_model(move |file| {
            if let Err(e) = models::delete(&file) {
                c.st.borrow_mut().custom_error = Some(e);
            }
            c.mark_dirty();
        });
    }
    {
        let c = ctl.clone();
        state.on_download_custom(move || {
            let state = c.app.global::<AppState>();
            let repo = state.get_custom_repo().to_string();
            let file = state.get_custom_file().to_string();
            match models::custom_source(&repo, &file) {
                Ok((url, file)) => {
                    c.st.borrow_mut().custom_error = None;
                    c.send(Cmd::Download { url, file });
                }
                Err(e) => c.st.borrow_mut().custom_error = Some(e),
            }
            c.mark_dirty();
        });
    }
    state.on_open_models_folder(|| {
        let _ = open::that(crate::config::models_dir());
    });
}

fn model_row(
    file: &str,
    name: String,
    info: String,
    english: bool,
    settings: &Settings,
    downloaded: bool,
    catalog: bool,
    downloads: &BTreeMap<String, DownloadState>,
) -> ModelRow {
    let d = downloads.get(file);
    ModelRow {
        file: file.into(),
        name: name.into(),
        info: info.into(),
        english,
        in_use: settings.stt_model == file,
        downloaded,
        downloading: d.is_some_and(|d| d.error.is_none()),
        progress: d.map(|d| d.progress).unwrap_or(0.0),
        failed: d.is_some_and(|d| d.error.is_some()),
        can_retry: catalog,
        can_download: catalog,
    }
}

pub(super) fn refresh(ctl: &Ctl, settings: &Settings) {
    let state = ctl.app.global::<AppState>();
    let downloads = ctl.engine.shared.lock().downloads.clone();

    // ---- On-device models ----
    let catalog: Vec<ModelRow> = models::CATALOG
        .iter()
        .map(|m| {
            model_row(
                m.file,
                m.name.to_string(),
                format!(
                    "{} download · {} RAM\n{}",
                    size_label(m.size_mb),
                    m.ram,
                    m.note
                ),
                m.english_only,
                settings,
                models::is_downloaded(m.file),
                true,
                &downloads,
            )
        })
        .collect();

    // Custom models already on disk (or downloading).
    let mut custom: Vec<(String, Option<u64>)> = models::downloaded_models()
        .into_iter()
        .filter(|(f, _)| !models::CATALOG.iter().any(|m| m.file == f.as_str()))
        .map(|(f, size)| (f, Some(size)))
        .collect();
    for f in downloads.keys() {
        if !models::CATALOG.iter().any(|m| m.file == f.as_str())
            && !custom.iter().any(|(c, _)| c == f)
        {
            custom.push((f.clone(), None));
        }
    }
    let custom: Vec<ModelRow> = custom
        .into_iter()
        .map(|(file, size)| {
            model_row(
                &file,
                file.clone(),
                size.map(models::human_size).unwrap_or_default(),
                false,
                settings,
                size.is_some(),
                false,
                &downloads,
            )
        })
        .collect();

    // ---- Cloud speech to text ----
    let stt_suggestions: &[&str] = match settings.stt_provider {
        SttProvider::OpenAi => &["gpt-4o-mini-transcribe", "gpt-4o-transcribe", "whisper-1"],
        SttProvider::Groq => &["whisper-large-v3-turbo", "whisper-large-v3"],
        SttProvider::OpenRouter => &["google/gemini-2.5-flash", "google/gemini-2.5-flash-lite"],
        SttProvider::HuggingFace => &["openai/whisper-large-v3-turbo", "openai/whisper-large-v3"],
        SttProvider::Phonon => &["phonon-2", "phonon-2.5-en", "phonon-2.5"],
        _ => &[],
    };
    state.set_stt_key_ok(!settings.stt_key().trim().is_empty());
    state.set_stt_needs_key(!matches!(
        settings.stt_provider,
        SttProvider::Custom | SttProvider::Phonon
    ));

    // ---- AI writing ----
    let llm_suggestions: &[&str] = match settings.llm_provider {
        LlmProvider::OpenRouter => &[
            // Free (rate-limited), handy for trying it out.
            "baidu/ernie-5.5-flash-preview:free",
            "google/gemini-2.5-flash",
            "anthropic/claude-haiku-4.5",
            "openai/gpt-4o-mini",
            "meta-llama/llama-3.3-70b-instruct",
        ],
        LlmProvider::OpenAi => &["gpt-4o-mini", "gpt-4.1-mini"],
        LlmProvider::Groq => &["llama-3.3-70b-versatile", "llama-3.1-8b-instant"],
        LlmProvider::Ollama => &["llama3.2", "qwen2.5:7b", "gemma3:4b"],
        LlmProvider::Custom => &[],
    };
    state.set_llm_note(
        match settings.llm_provider {
            LlmProvider::Ollama => "Free and private. Install Ollama, run `ollama pull llama3.2`, and keep it running. Small models are fine for polishing; notes are better with 7B+.",
            LlmProvider::OpenRouter => "One key for hundreds of models. Any model id from openrouter.ai/models works.",
            _ => "",
        }
        .into(),
    );
    state.set_llm_key_ok(!settings.llm_key().trim().is_empty());
    state.set_llm_needs_key(!matches!(
        settings.llm_provider,
        LlmProvider::Ollama | LlmProvider::Custom
    ));

    let mut st = ctl.st.borrow_mut();
    state.set_custom_error(
        st.custom_error
            .clone()
            .map(SharedString::from)
            .unwrap_or_default(),
    );
    st.lists.catalog.set(catalog, |m| state.set_catalog(m));
    st.lists
        .custom_models
        .set(custom, |m| state.set_custom_models(m));
    st.lists
        .stt_suggestions
        .set(strings(stt_suggestions.iter().copied()), |m| {
            state.set_stt_suggestions(m)
        });
    st.lists
        .llm_suggestions
        .set(strings(llm_suggestions.iter().copied()), |m| {
            state.set_llm_suggestions(m)
        });
}

/// "142 MB", or "1.6 GB" once it's past a thousand.
fn size_label(mb: u32) -> String {
    if mb >= 1000 {
        format!("{:.1} GB", f64::from(mb) / 1000.0)
    } else {
        format!("{mb} MB")
    }
}
