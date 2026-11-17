//! Choose the speech engine (on-device or bring-your-own-key) and the AI that
//! polishes text and writes meeting notes.

use super::theme::*;
use super::{Page, UtterApp};
use crate::config::{LlmProvider, Settings, SttProvider};
use crate::engine::Cmd;
use crate::{models, transcribe};
use eframe::egui::{self, RichText, vec2};

impl UtterApp {
    pub(super) fn models_page(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                page_header(
                    ui,
                    "Models",
                    "Run Whisper privately on this computer, or bring your own key for a cloud model.",
                );

                section_label(ui, "Speech to text");
                ui.add_space(4.0);
                self.stt_picker(ui, settings);
                ui.add_space(12.0);

                if settings.stt_provider == SttProvider::Local {
                    self.local_models(ui, settings);
                } else {
                    self.cloud_stt(ui, settings);
                }

                ui.add_space(22.0);
                section_label(ui, "AI writing · polish & meeting notes");
                ui.add_space(4.0);
                self.llm_setup(ui, settings);
                ui.add_space(20.0);
            });
    }

    fn stt_picker(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        let width = ((ui.available_width() - 2.0 * 10.0) / 3.0).max(180.0);
        for row in SttProvider::ALL.chunks(3) {
            ui.horizontal(|ui| {
                for &p in row {
                    let selected = settings.stt_provider == p;
                    let resp = choice_card(
                        ui,
                        width,
                        p.label(),
                        p.blurb(),
                        selected,
                        p == SttProvider::Local,
                    );
                    if resp.clicked() && !selected {
                        settings.stt_provider = p;
                        settings.stt_model = if p == SttProvider::Local {
                            // Prefer a model that's already downloaded.
                            models::downloaded_models()
                                .first()
                                .map(|(f, _)| f.clone())
                                .unwrap_or_else(|| p.default_model().to_string())
                        } else {
                            p.default_model().to_string()
                        };
                    }
                }
            });
            ui.add_space(6.0);
        }
    }

    fn local_models(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        if !transcribe::local_available() {
            card(ui, |ui| {
                ui.label(RichText::new("On-device Whisper isn't part of this build.").color(AMBER));
                muted(
                    ui,
                    "Rebuild with `cargo run --features metal` (Mac) or `cargo run` (needs cmake), or pick a cloud engine above.",
                );
            });
            return;
        }

        let downloads = self.engine.shared.lock().downloads.clone();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Whisper models")
                        .size(16.0)
                        .strong()
                        .color(TEXT),
                );
                ui.label(
                    RichText::new("from huggingface.co/ggerganov/whisper.cpp")
                        .size(12.0)
                        .color(FAINT),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if small_button(ui, "Open folder").clicked() {
                        let _ = open::that(crate::config::models_dir());
                    }
                });
            });
            muted(
                ui,
                "Bigger = more accurate but slower. On an 8 GB Mac, Base or Large v3 Turbo (compressed) are the sweet spots.",
            );
            ui.add_space(8.0);

            for m in models::CATALOG {
                let in_use = settings.stt_model == m.file;
                let downloaded = models::is_downloaded(m.file);
                egui::Frame::new()
                    .fill(if in_use { soft(ACCENT) } else { FIELD })
                    .stroke(egui::Stroke::new(
                        1.0,
                        if in_use {
                            ACCENT.gamma_multiply(0.7)
                        } else {
                            BORDER
                        },
                    ))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(m.name).strong().color(TEXT));
                                    if m.english_only {
                                        chip(ui, "English", ACCENT_2);
                                    }
                                    if in_use && downloaded {
                                        chip(ui, "In use", GREEN);
                                    }
                                });
                                ui.label(
                                    RichText::new(format!(
                                        "{} MB download · {} RAM · {}",
                                        m.size_mb, m.ram, m.note
                                    ))
                                    .size(12.5)
                                    .color(MUTED),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    self.model_actions(
                                        ui,
                                        settings,
                                        m.file,
                                        &models::catalog_url(m.file),
                                        downloaded,
                                        in_use,
                                        &downloads,
                                    );
                                },
                            );
                        });
                    });
                ui.add_space(6.0);
            }
        });

        ui.add_space(12.0);

        // ---- Custom Hugging Face model ----
        card(ui, |ui| {
            ui.label(
                RichText::new("Any GGML Whisper model from Hugging Face")
                    .size(16.0)
                    .strong()
                    .color(TEXT),
            );
            muted(
                ui,
                "Fine-tunes, distilled models, other languages… Enter the repo and file name, or paste a direct download link.",
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.custom_repo)
                        .hint_text("owner/repo  or  https://…/model.bin")
                        .desired_width(300.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.custom_file)
                        .hint_text("ggml-model.bin")
                        .desired_width(200.0),
                );
                if primary_button(ui, "Download").clicked() {
                    match models::custom_source(&self.custom_repo, &self.custom_file) {
                        Ok((url, file)) => {
                            self.custom_error = None;
                            self.engine.send(Cmd::Download { url, file });
                        }
                        Err(e) => self.custom_error = Some(e),
                    }
                }
            });
            ui.label(
                RichText::new(
                    "Example: distil-whisper/distil-large-v3-ggml  +  ggml-distil-large-v3.bin",
                )
                .size(12.0)
                .color(FAINT),
            );
            if let Some(e) = &self.custom_error {
                ui.label(RichText::new(e).color(RED));
            }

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
            if !custom.is_empty() {
                ui.add_space(8.0);
                for (file, size) in custom {
                    let in_use = settings.stt_model == file;
                    let downloaded = size.is_some();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&file).monospace().color(TEXT));
                        if let Some(sz) = size {
                            ui.label(
                                RichText::new(models::human_size(sz))
                                    .size(12.0)
                                    .color(MUTED),
                            );
                        }
                        if in_use && downloaded {
                            chip(ui, "In use", GREEN);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.model_actions(
                                ui, settings, &file, "", downloaded, in_use, &downloads,
                            );
                        });
                    });
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn model_actions(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        file: &str,
        url: &str,
        downloaded: bool,
        in_use: bool,
        downloads: &std::collections::BTreeMap<String, crate::engine::DownloadState>,
    ) {
        if let Some(d) = downloads.get(file) {
            match &d.error {
                Some(_) if !url.is_empty() => {
                    if small_button(ui, "Retry").clicked() {
                        self.engine.send(Cmd::Download {
                            url: url.to_string(),
                            file: file.to_string(),
                        });
                    }
                    ui.label(RichText::new("Failed").color(RED));
                }
                Some(_) => {
                    ui.label(RichText::new("Download failed").color(RED));
                }
                None => {
                    ui.add(
                        egui::ProgressBar::new(d.progress)
                            .desired_width(160.0)
                            .desired_height(8.0)
                            .fill(ACCENT)
                            .corner_radius(egui::CornerRadius::same(4)),
                    );
                    ui.label(
                        RichText::new(format!("{:.0}%", d.progress * 100.0))
                            .size(12.5)
                            .color(MUTED),
                    );
                }
            }
            return;
        }
        if downloaded {
            if !in_use {
                if small_button(ui, "🗑")
                    .on_hover_text("Delete from disk")
                    .clicked()
                {
                    if let Err(e) = models::delete(file) {
                        self.custom_error = Some(e);
                    }
                }
                if primary_button(ui, "Use").clicked() {
                    settings.stt_model = file.to_string();
                }
            }
        } else if !url.is_empty() && ghost_button(ui, "⬇  Download").clicked() {
            self.engine.send(Cmd::Download {
                url: url.to_string(),
                file: file.to_string(),
            });
            if !models::is_downloaded(&settings.stt_model) {
                // Nothing usable yet: make this the active model once it lands.
                settings.stt_model = file.to_string();
            }
        }
    }

    fn cloud_stt(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        let p = settings.stt_provider;
        card(ui, |ui| {
            ui.label(
                RichText::new(format!("{} settings", p.label()))
                    .size(16.0)
                    .strong()
                    .color(TEXT),
            );
            ui.add_space(6.0);

            if p == SttProvider::Custom {
                field(ui, "Server URL", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut settings.stt_base_url)
                            .hint_text("http://localhost:8000/v1")
                            .desired_width(340.0),
                    );
                });
                muted(
                    ui,
                    "Any server with an OpenAI-style /audio/transcriptions endpoint (faster-whisper-server, LocalAI, vLLM, …).",
                );
                ui.add_space(4.0);
            }

            field(ui, "Model", |ui| {
                ui.add(egui::TextEdit::singleline(&mut settings.stt_model).desired_width(340.0));
            });
            let suggestions: &[&str] = match p {
                SttProvider::OpenAi => {
                    &["gpt-4o-mini-transcribe", "gpt-4o-transcribe", "whisper-1"]
                }
                SttProvider::Groq => &["whisper-large-v3-turbo", "whisper-large-v3"],
                SttProvider::OpenRouter => {
                    &["google/gemini-2.5-flash", "google/gemini-2.5-flash-lite"]
                }
                SttProvider::HuggingFace => {
                    &["openai/whisper-large-v3-turbo", "openai/whisper-large-v3"]
                }
                _ => &[],
            };
            if !suggestions.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Try:").size(12.5).color(FAINT));
                    for s in suggestions {
                        if pill(ui, s, settings.stt_model == *s).clicked() {
                            settings.stt_model = s.to_string();
                        }
                    }
                });
            }
            if p == SttProvider::OpenRouter {
                muted(
                    ui,
                    "Pick a model that accepts audio input. Utter sends your clip and asks for a verbatim transcript.",
                );
            }
            ui.add_space(6.0);
            key_status(
                ui,
                &mut self.page,
                !settings.stt_key().trim().is_empty(),
                p != SttProvider::Custom,
            );
        });
    }

    fn llm_setup(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for p in LlmProvider::ALL {
                    if pill(ui, p.label(), settings.llm_provider == p).clicked()
                        && settings.llm_provider != p
                    {
                        settings.llm_provider = p;
                        settings.llm_base_url = p.default_base_url().to_string();
                        settings.llm_model = p.default_model().to_string();
                    }
                }
            });
            ui.add_space(8.0);
            field(ui, "Model", |ui| {
                ui.add(egui::TextEdit::singleline(&mut settings.llm_model).desired_width(340.0));
            });
            let suggestions: &[&str] = match settings.llm_provider {
                LlmProvider::OpenRouter => &[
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
            if !suggestions.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Try:").size(12.5).color(FAINT));
                    for s in suggestions {
                        if pill(ui, s, settings.llm_model == *s).clicked() {
                            settings.llm_model = s.to_string();
                        }
                    }
                });
            }
            field(ui, "API base URL", |ui| {
                ui.add(egui::TextEdit::singleline(&mut settings.llm_base_url).desired_width(340.0));
            });
            match settings.llm_provider {
                LlmProvider::Ollama => muted(
                    ui,
                    "Free and private. Install Ollama, run `ollama pull llama3.2`, and keep it running. Small models are fine for polishing; notes are better with 7B+.",
                ),
                LlmProvider::OpenRouter => muted(
                    ui,
                    "One key for hundreds of models. Any model id from openrouter.ai/models works.",
                ),
                _ => {}
            }
            ui.add_space(6.0);
            let needs_key = !matches!(
                settings.llm_provider,
                LlmProvider::Ollama | LlmProvider::Custom
            );
            key_status(
                ui,
                &mut self.page,
                !settings.llm_key().trim().is_empty(),
                needs_key,
            );
        });
    }
}

/// A clickable card for choosing between options.
fn choice_card(
    ui: &mut egui::Ui,
    width: f32,
    title: &str,
    body: &str,
    selected: bool,
    badge_private: bool,
) -> egui::Response {
    let inner = egui::Frame::new()
        .fill(if selected { soft(ACCENT) } else { CARD })
        .stroke(egui::Stroke::new(
            1.0,
            if selected { ACCENT } else { BORDER },
        ))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(width - 28.0);
            ui.set_min_height(58.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().color(TEXT));
                if badge_private {
                    chip(ui, "Private", GREEN);
                }
            });
            ui.label(RichText::new(body).size(12.5).color(MUTED));
        });
    ui.interact(
        inner.response.rect,
        ui.scope_id().with(("choice", title)),
        egui::Sense::click(),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(110.0, 24.0),
            egui::Label::new(RichText::new(label).color(MUTED)),
        );
        add(ui);
    });
}

fn key_status(ui: &mut egui::Ui, page: &mut Page, has_key: bool, needs_key: bool) {
    ui.horizontal(|ui| {
        if !needs_key {
            chip(ui, "No key needed", GREEN);
        } else if has_key {
            chip(ui, "✓ API key added", GREEN);
        } else {
            chip(ui, "API key missing", AMBER);
        }
        if needs_key && small_button(ui, if has_key { "Change key" } else { "Add key" }).clicked() {
            *page = Page::Settings;
        }
    });
}
