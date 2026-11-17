//! Home page: the big record button, live status, writing style, last result.

use super::theme::*;
use super::{Page, UtterApp};
use crate::config::{HotkeyMode, Settings, SttProvider, WritingStyle};
use crate::engine::{Cmd, Phase};
use crate::storage::Dictation;
use crate::{hotkey, models, storage, textproc, transcribe};
use eframe::egui::{self, RichText};

impl UtterApp {
    pub(super) fn dictate_page(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        phase: Phase,
        level: f32,
        time: f64,
    ) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                page_header(
                    ui,
                    "Dictate",
                    "Talk in any app. Utter writes it down for you.",
                );

                if !settings.onboarded {
                    self.welcome_card(ui, settings);
                    ui.add_space(14.0);
                }
                self.engine_warning(ui, settings);

                // ---- Hero ------------------------------------------------
                card(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(6.0);
                        let state = match phase {
                            Phase::Idle => OrbState::Idle,
                            Phase::Recording => OrbState::Recording,
                            Phase::Transcribing | Phase::Polishing => OrbState::Working,
                        };
                        let resp = orb(ui, 168.0, state, level, time);
                        if resp.clicked()
                            && phase != Phase::Transcribing
                            && phase != Phase::Polishing
                        {
                            self.engine.send(Cmd::ToggleDictation);
                        }
                        ui.add_space(4.0);

                        let keys = hotkey::pretty(&settings.hotkey);
                        match phase {
                            Phase::Idle => {
                                let line = match settings.hotkey_mode {
                                    HotkeyMode::Hold => "Hold the shortcut, speak, let go.",
                                    HotkeyMode::Toggle => {
                                        "Press the shortcut to start, again to finish."
                                    }
                                };
                                ui.label(RichText::new(line).size(18.0).strong().color(TEXT));
                                ui.horizontal(|ui| {
                                    // centre the key + caption
                                    let w = 260.0;
                                    ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                                    kbd(ui, &keys);
                                    ui.label(
                                        RichText::new("works in every app · or click the button")
                                            .color(MUTED),
                                    );
                                });
                            }
                            Phase::Recording => {
                                let command = self.engine.shared.lock().command_mode;
                                let secs = self
                                    .engine
                                    .shared
                                    .lock()
                                    .recording_since
                                    .map(|t| t.elapsed().as_secs_f32())
                                    .unwrap_or(0.0);
                                let (what, color) = if command {
                                    ("Listening for a command", ACCENT)
                                } else {
                                    ("Listening", RED)
                                };
                                ui.label(
                                    RichText::new(format!("{what}  {}", storage::clock(secs)))
                                        .size(18.0)
                                        .strong()
                                        .color(color),
                                );
                                level_bars(ui, level, time, color, 220.0, 26.0);
                                if small_button(ui, "Cancel").clicked() {
                                    self.engine.send(Cmd::CancelDictation);
                                }
                            }
                            Phase::Transcribing => {
                                ui.label(
                                    RichText::new("Turning speech into text…")
                                        .size(18.0)
                                        .strong()
                                        .color(ACCENT_2),
                                );
                                ui.label(RichText::new(settings.stt_label()).color(MUTED));
                            }
                            Phase::Polishing => {
                                ui.label(
                                    RichText::new("Polishing your words…")
                                        .size(18.0)
                                        .strong()
                                        .color(ACCENT),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {}",
                                        settings.style.label(),
                                        settings.llm_model
                                    ))
                                    .color(MUTED),
                                );
                            }
                        }
                        ui.add_space(6.0);
                    });
                });

                ui.add_space(14.0);

                // ---- Writing style ----------------------------------------
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        section_label(ui, "Writing style");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.checkbox(&mut settings.polish, "AI polish");
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for style in WritingStyle::ALL {
                            if pill(ui, style.label(), settings.style == style).clicked() {
                                settings.style = style;
                                if style != WritingStyle::Verbatim {
                                    settings.polish = true;
                                }
                            }
                        }
                    });
                    ui.add_space(2.0);
                    let effective = if settings.polish {
                        settings.style
                    } else {
                        WritingStyle::Verbatim
                    };
                    muted(ui, effective.hint());
                    if settings.polish && settings.app_aware && !settings.app_rules.is_empty() {
                        ui.add_space(2.0);
                        let examples: Vec<String> = settings
                            .app_rules
                            .iter()
                            .take(3)
                            .map(|r| format!("{} → {}", r.app, r.style.label()))
                            .collect();
                        ui.label(
                            RichText::new(format!(
                                "✨ Smart: the style follows the app you're in ({}, …). Edit in Settings.",
                                examples.join(", ")
                            ))
                            .size(12.5)
                            .color(ACCENT_2),
                        );
                    }
                    if settings.polish
                        && settings.style != WritingStyle::Verbatim
                        && !settings.llm_ready()
                    {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Needs an AI provider. Add a {} key, or switch to Ollama.",
                                    settings.llm_provider.label()
                                ))
                                .color(AMBER),
                            );
                            if small_button(ui, "Open Settings").clicked() {
                                self.page = Page::Settings;
                            }
                        });
                    }
                });

                ui.add_space(14.0);

                // ---- Your stats ---------------------------------------------
                let stats = Stats::from(&self.engine.shared.lock().history);
                if stats.total_words > 0 {
                    stats_card(ui, &stats);
                    ui.add_space(14.0);
                }

                // ---- Last result --------------------------------------------
                let last = self.engine.shared.lock().last.clone();
                if let Some(d) = last {
                    card(ui, |ui| {
                        ui.style_mut().interaction.selectable_labels = true;
                        ui.horizontal(|ui| {
                            section_label(
                                ui,
                                if d.command.is_some() { "Last voice command" } else { "Last dictation" },
                            );
                            let mut meta = format!("{} · {:.1}s · {}", d.at, d.secs, d.style.label());
                            if let Some(app) = &d.app {
                                meta.push_str(&format!(" · in {app}"));
                            }
                            ui.label(RichText::new(meta).size(12.0).color(FAINT));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if small_button(ui, "Copy").clicked() {
                                        ui.ctx().copy_text(d.text.clone());
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);
                        if let Some(cmd) = &d.command {
                            ui.label(RichText::new(format!("“{cmd}”")).italics().color(ACCENT));
                            ui.add_space(2.0);
                        }
                        ui.label(RichText::new(&d.text).size(15.5).color(TEXT));
                        if d.command.is_none() && d.raw != d.text {
                            ui.add_space(4.0);
                            ui.collapsing(
                                RichText::new("What you said").size(12.5).color(MUTED),
                                |ui| {
                                    ui.label(RichText::new(&d.raw).color(MUTED));
                                },
                            );
                        }
                    });
                }
            });
    }

    fn welcome_card(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        card(ui, |ui| {
            ui.label(
                RichText::new("Welcome to Utter 👋")
                    .size(18.0)
                    .strong()
                    .color(TEXT),
            );
            muted(
                ui,
                "Three quick steps and you can talk instead of type, anywhere on your computer.",
            );
            ui.add_space(10.0);

            step(
                ui,
                "1",
                "Pick how speech becomes text",
                "On-device Whisper is private and free. Download the Base model (142 MB) to start, or use a cloud key on the Models page.",
            );
            ui.horizontal(|ui| {
                ui.add_space(34.0);
                let file = "ggml-base.en.bin";
                if models::is_downloaded(file) {
                    chip(ui, "✓ Base model ready", GREEN);
                } else if self.engine.shared.lock().downloads.contains_key(file) {
                    chip(ui, "Downloading…", ACCENT_2);
                } else if primary_button(ui, "Download Base model").clicked() {
                    self.engine.send(Cmd::Download {
                        url: models::catalog_url(file),
                        file: file.into(),
                    });
                    settings.stt_provider = SttProvider::Local;
                    settings.stt_model = file.into();
                }
                if ghost_button(ui, "Other options").clicked() {
                    self.page = Page::Models;
                }
            });
            ui.add_space(8.0);

            let perms = if cfg!(target_os = "macos") {
                "macOS will ask for Microphone access the first time. To paste into other apps, also allow Utter (or your terminal, while developing) under System Settings → Privacy & Security → Accessibility."
            } else {
                "Windows may ask for microphone access the first time. Allow it."
            };
            step(ui, "2", "Allow the microphone (and paste)", perms);
            ui.add_space(8.0);

            step(
                ui,
                "3",
                "Try it",
                &format!(
                    "Click into any text box, hold {} and say something. Let go and it appears. Bonus: select some text, hold {} and say “make this shorter”.",
                    hotkey::pretty(&settings.hotkey),
                    hotkey::pretty(&settings.command_hotkey)
                ),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(34.0);
                if primary_button(ui, "I'm set, let's go").clicked() {
                    settings.onboarded = true;
                }
            });
        });
    }

    /// A clear, fixable message when the chosen engine can't work yet.
    fn engine_warning(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        let problem: Option<String> = match settings.stt_provider {
            SttProvider::Local if !transcribe::local_available() => Some(
                "This build doesn't include on-device Whisper. Pick a cloud engine on the Models page.".into(),
            ),
            SttProvider::Local if !models::is_downloaded(&settings.stt_model) => {
                if self.engine.shared.lock().downloads.contains_key(&settings.stt_model) {
                    None // the download is in progress; the Models page shows it
                } else {
                    Some(format!("The model “{}” isn't downloaded yet.", settings.stt_model))
                }
            }
            SttProvider::Local | SttProvider::Custom => None,
            p if settings.stt_key().trim().is_empty() => {
                Some(format!("{} needs an API key. Add it in Settings → Keys.", p.label()))
            }
            _ => None,
        };
        let Some(text) = problem else { return };
        if !settings.onboarded && settings.stt_provider == SttProvider::Local {
            return; // the welcome card already covers this
        }
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("⚠").color(AMBER));
                ui.label(RichText::new(text).color(AMBER));
                if settings.stt_provider == SttProvider::Local
                    && models::CATALOG.iter().any(|m| m.file == settings.stt_model)
                {
                    if small_button(ui, "Download now").clicked() {
                        self.engine.send(Cmd::Download {
                            url: models::catalog_url(&settings.stt_model),
                            file: settings.stt_model.clone(),
                        });
                    }
                }
                if small_button(ui, "Models").clicked() {
                    self.page = Page::Models;
                }
                if small_button(ui, "Keys").clicked() {
                    self.page = Page::Settings;
                }
            });
        });
        ui.add_space(14.0);
    }
}

fn step(ui: &mut egui::Ui, n: &str, title: &str, body: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 12.0, soft(ACCENT));
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            n,
            egui::FontId::proportional(13.0),
            ACCENT,
        );
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).strong().color(TEXT));
            ui.label(RichText::new(body).color(MUTED));
        });
    });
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

fn stats_card(ui: &mut egui::Ui, st: &Stats) {
    card(ui, |ui| {
        section_label(ui, "Your voice, by the numbers");
        ui.add_space(6.0);
        ui.columns(4, |cols| {
            stat(&mut cols[0], &st.today_words.to_string(), "words today");
            stat(&mut cols[1], &st.week_words.to_string(), "this week");
            stat(
                &mut cols[2],
                &if st.wpm > 0.0 {
                    format!("{:.0}", st.wpm)
                } else {
                    "–".into()
                },
                "words per minute",
            );
            let saved = if st.minutes_saved >= 60.0 {
                format!("{:.1} h", st.minutes_saved / 60.0)
            } else {
                format!("{:.0} min", st.minutes_saved)
            };
            stat(&mut cols[3], &saved, "saved vs typing");
        });
        if st.streak > 1 {
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("🔥 {}-day streak", st.streak))
                    .size(12.5)
                    .color(AMBER),
            );
        }
    });
}

fn stat(ui: &mut egui::Ui, value: &str, label: &str) {
    ui.label(RichText::new(value).size(24.0).strong().color(TEXT));
    ui.label(RichText::new(label).size(12.0).color(MUTED));
}
