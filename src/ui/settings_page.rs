//! Shortcut, microphone, output, vocabulary, API keys, meetings.

use super::UtterApp;
use super::theme::*;
use crate::config::{self, HotkeyMode, OutputMode, Settings, WritingStyle};
use crate::hotkey::{self, Action};
use crate::templates;
use eframe::egui::{self, RichText, vec2};

const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Detect automatically"),
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("nl", "Dutch"),
    ("hi", "Hindi"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("zh", "Chinese"),
    ("ru", "Russian"),
    ("ar", "Arabic"),
];

impl UtterApp {
    pub(super) fn settings_page(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                page_header(ui, "Settings", "Make Utter fit the way you work.");

                // ---- Shortcuts ----
                card(ui, |ui| {
                    title(ui, "Shortcuts", "Work system-wide, whatever app is in front. Leave one empty to turn it off.");
                    for action in Action::ALL {
                        self.shortcut_row(ui, settings, action);
                    }
                    ui.label(
                        RichText::new("Format: modifiers then one key, e.g. Alt+Space, Ctrl+Shift+D, Cmd+Shift+Semicolon, F5.")
                            .size(12.5)
                            .color(FAINT),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if pill(ui, "Hold to talk", settings.hotkey_mode == HotkeyMode::Hold).clicked() {
                            settings.hotkey_mode = HotkeyMode::Hold;
                        }
                        if pill(ui, "Press to start / stop", settings.hotkey_mode == HotkeyMode::Toggle).clicked() {
                            settings.hotkey_mode = HotkeyMode::Toggle;
                        }
                    });
                    muted(
                        ui,
                        match settings.hotkey_mode {
                            HotkeyMode::Hold => "Hold the keys while you talk; let go to finish. Best for quick messages.",
                            HotkeyMode::Toggle => "Press once to start and again to finish. Best for long thoughts.",
                        },
                    );
                    muted(ui, "Voice command: select text anywhere, hold the command shortcut and say what to do (“make this friendlier”, “translate to Spanish”). With nothing selected, it writes what you ask for (“reply saying I'll be 10 minutes late”).");
                });
                ui.add_space(12.0);

                // ---- Recording ----
                card(ui, |ui| {
                    title(ui, "Recording", "");
                    ui.horizontal(|ui| {
                        let mut auto = settings.auto_stop_silence_secs > 0.0;
                        if ui.checkbox(&mut auto, "Stop by itself after").changed() {
                            settings.auto_stop_silence_secs = if auto { 2.5 } else { 0.0 };
                        }
                        ui.add_enabled(
                            auto,
                            egui::Slider::new(&mut settings.auto_stop_silence_secs, 1.0..=8.0)
                                .step_by(0.5)
                                .suffix(" s of silence"),
                        );
                    });
                    muted(ui, "Only in press-to-start mode or when you start from the app. Holding the keys always stops when you let go.");
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Longest dictation").color(MUTED));
                        let mut mins = (settings.max_dictation_secs / 60).max(1);
                        if ui.add(egui::Slider::new(&mut mins, 1..=30).suffix(" min")).changed() {
                            settings.max_dictation_secs = mins * 60;
                        }
                    });
                    ui.checkbox(&mut settings.warm_up, "Keep the on-device model loaded so dictation starts instantly")
                        .on_hover_text("Uses RAM (about the model's size) while Utter is open. Turn off on low-memory machines.");
                });
                ui.add_space(12.0);

                // ---- Smart formatting ----
                card(ui, |ui| {
                    title(ui, "Smart formatting", "Utter adapts to what you're doing.");
                    ui.checkbox(&mut settings.voice_commands, "Spoken edits: “new line”, “new paragraph”, “scratch that”");
                    ui.checkbox(&mut settings.app_aware, "Pick the writing style from the app you're in (needs AI polish on)");
                    if settings.app_aware {
                        ui.add_space(4.0);
                        let mut remove = None;
                        egui::Grid::new("app-rules").num_columns(3).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                            ui.label(RichText::new("App name contains").size(12.0).color(FAINT));
                            ui.label(RichText::new("Style").size(12.0).color(FAINT));
                            ui.end_row();
                            for (i, rule) in settings.app_rules.iter_mut().enumerate() {
                                ui.add(egui::TextEdit::singleline(&mut rule.app).desired_width(180.0));
                                style_combo(ui, ("rule", i), &mut rule.style);
                                if small_button(ui, "✕").clicked() {
                                    remove = Some(i);
                                }
                                ui.end_row();
                            }
                        });
                        if let Some(i) = remove {
                            settings.app_rules.remove(i);
                        }
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.new_rule_app).hint_text("e.g. notion").desired_width(180.0));
                            if small_button(ui, "+ Add app").clicked() && !self.new_rule_app.trim().is_empty() {
                                settings.app_rules.push(config::AppRule {
                                    app: std::mem::take(&mut self.new_rule_app).trim().to_lowercase(),
                                    style: WritingStyle::Clean,
                                });
                            }
                            if small_button(ui, "Reset to defaults").clicked() {
                                settings.app_rules = config::default_app_rules();
                            }
                        });
                        muted(ui, "Apps not listed use the style picked on the Dictate page.");
                    }
                });
                ui.add_space(12.0);

                // ---- Snippets ----
                card(ui, |ui| {
                    title(ui, "Snippets", "Say a phrase, get saved text. Great for links, addresses and sign-offs.");
                    let mut remove = None;
                    for (i, sn) in settings.snippets.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut sn.trigger).desired_width(170.0));
                            ui.label(RichText::new("→").color(FAINT));
                            let w = (ui.available_width() - 40.0).max(160.0);
                            ui.add(egui::TextEdit::singleline(&mut sn.text).desired_width(w));
                            if small_button(ui, "✕").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        settings.snippets.remove(i);
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.new_snippet.0).hint_text("my calendar link").desired_width(170.0));
                        ui.label(RichText::new("→").color(FAINT));
                        let w = (ui.available_width() - 70.0).max(160.0);
                        ui.add(egui::TextEdit::singleline(&mut self.new_snippet.1).hint_text("https://cal.com/you/30min").desired_width(w));
                        if small_button(ui, "+ Add").clicked()
                            && !self.new_snippet.0.trim().is_empty()
                            && !self.new_snippet.1.trim().is_empty()
                        {
                            let (t, x) = std::mem::take(&mut self.new_snippet);
                            settings.snippets.push(config::Snippet { trigger: t.trim().to_string(), text: x });
                        }
                    });
                    muted(ui, "Say just the phrase to insert the text, or use it inside a sentence.");
                });
                ui.add_space(12.0);

                // ---- Microphone & language ----
                card(ui, |ui| {
                    title(ui, "Microphone & language", "");
                    ui.horizontal(|ui| {
                        let current = settings.input_device.clone().unwrap_or_else(|| "System default".into());
                        egui::ComboBox::from_id_salt("mic")
                            .selected_text(current)
                            .width(300.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut settings.input_device, None, "System default");
                                for d in &self.devices {
                                    ui.selectable_value(&mut settings.input_device, Some(d.clone()), d);
                                }
                            });
                        if small_button(ui, "↻ Refresh").clicked() {
                            self.devices = crate::audio::input_device_names();
                        }
                    });
                    ui.add_space(4.0);
                    let lang_label = LANGUAGES
                        .iter()
                        .find(|(code, _)| *code == settings.language)
                        .map(|(_, name)| name.to_string())
                        .unwrap_or_else(|| settings.language.clone());
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("language")
                            .selected_text(lang_label)
                            .width(300.0)
                            .show_ui(ui, |ui| {
                                for (code, name) in LANGUAGES {
                                    ui.selectable_value(&mut settings.language, code.to_string(), *name);
                                }
                            });
                    });
                    muted(ui, "Setting your language is a little faster and more accurate than auto-detect. English-only (.en) models always use English.");
                });
                ui.add_space(12.0);

                // ---- Output ----
                card(ui, |ui| {
                    title(ui, "When you finish talking", "");
                    ui.horizontal(|ui| {
                        if pill(ui, "Paste into the app", settings.output == OutputMode::Paste).clicked() {
                            settings.output = OutputMode::Paste;
                        }
                        if pill(ui, "Type it out", settings.output == OutputMode::Type).clicked() {
                            settings.output = OutputMode::Type;
                        }
                        if pill(ui, "Copy only", settings.output == OutputMode::CopyOnly).clicked() {
                            settings.output = OutputMode::CopyOnly;
                        }
                    });
                    muted(
                        ui,
                        match settings.output {
                            OutputMode::Paste => "Fastest. Briefly uses your clipboard, then puts back what was there.",
                            OutputMode::Type => "Types character by character. Slower, but never touches the clipboard.",
                            OutputMode::CopyOnly => "Puts the text on your clipboard. You paste it where you like.",
                        },
                    );
                    if settings.output == OutputMode::Paste {
                        ui.checkbox(&mut settings.restore_clipboard, "Restore my clipboard after pasting");
                    }
                    ui.checkbox(&mut settings.sounds, "Play a soft sound when recording starts and stops");
                    ui.checkbox(&mut settings.overlay, "Show a floating “Listening” pill while dictating");
                });
                ui.add_space(12.0);

                // ---- Vocabulary ----
                card(ui, |ui| {
                    title(ui, "Your vocabulary", "Names, products and jargon Utter should spell right.");
                    ui.add(
                        egui::TextEdit::multiline(&mut settings.vocabulary)
                            .hint_text("e.g. Priya, Acme Cloud, Tauri, egui, Kubernetes, PostgreSQL, OKRs")
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    );
                    muted(ui, "Used as a hint for Whisper and the AI. Comma-separated works best.");
                });
                ui.add_space(12.0);

                // ---- Keys ----
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        title(ui, "API keys", "Only needed for cloud engines. Bring your own; Utter has no servers.");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.checkbox(&mut self.reveal_keys, "Show");
                        });
                    });
                    let reveal = self.reveal_keys;
                    key_row(ui, "OpenRouter", &mut settings.keys.openrouter, "sk-or-…", "openrouter.ai/keys", reveal);
                    key_row(ui, "OpenAI", &mut settings.keys.openai, "sk-…", "platform.openai.com/api-keys", reveal);
                    key_row(ui, "Groq", &mut settings.keys.groq, "gsk_…", "console.groq.com/keys", reveal);
                    key_row(ui, "Hugging Face", &mut settings.keys.huggingface, "hf_…", "huggingface.co/settings/tokens", reveal);
                    key_row(ui, "Custom server", &mut settings.keys.custom, "optional", "", reveal);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Keys are saved in settings.json in Utter's data folder, readable only by your user account, and sent only to the service they belong to.",
                        )
                        .size(12.0)
                        .color(FAINT),
                    );
                });
                ui.add_space(12.0);

                // ---- Meetings ----
                card(ui, |ui| {
                    title(ui, "Meetings", "");
                    ui.checkbox(&mut settings.meeting_save_audio, "Keep the audio recording (lets you re-transcribe later)");
                    ui.checkbox(&mut settings.meeting_auto_notes, "Write AI notes automatically when a meeting ends");
                    ui.checkbox(&mut settings.meeting_system_audio, "Also record the computer's audio (the other people on the call)");
                    muted(ui, "Labels the transcript “Me” and “Them”. macOS 14.6+ asks for permission the first time. Use headphones so your mic doesn't pick up the call twice.");
                    ui.checkbox(&mut settings.detect_meetings, "Notice when a Zoom call starts and offer to take notes");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Default notes template").color(MUTED));
                        template_combo(ui, "default-template", &mut settings.meeting_template);
                    });
                    if settings.meeting_template == "custom" {
                        ui.add(
                            egui::TextEdit::multiline(&mut settings.custom_template)
                                .hint_text("## Summary\n## What the customer asked for\n## Next steps\n- [ ] task — owner")
                                .desired_rows(5)
                                .desired_width(f32::INFINITY),
                        );
                        muted(ui, "Write the Markdown headings you want, with a hint under each.");
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Live transcript every").color(MUTED));
                        ui.add(egui::Slider::new(&mut settings.meeting_chunk_secs, 10..=60).suffix(" s"));
                    });
                    muted(ui, "Shorter = the live transcript updates sooner. Longer = slightly better accuracy and fewer API calls.");
                });
                ui.add_space(12.0);

                // ---- App ----
                card(ui, |ui| {
                    title(ui, "App", "");
                    ui.checkbox(&mut settings.run_in_background, "Keep running in the menu bar when I close the window");
                    muted(ui, "Your shortcuts keep working with the window closed. Quit from the menu-bar icon.");
                    ui.checkbox(&mut settings.launch_at_login, "Open Utter when I log in");
                });
                ui.add_space(12.0);

                // ---- Data ----
                card(ui, |ui| {
                    title(ui, "Your data", "Everything stays on this computer unless you pick a cloud engine.");
                    ui.horizontal(|ui| {
                        if ghost_button(ui, "Open data folder").clicked() {
                            let _ = open::that(config::data_dir());
                        }
                        ui.label(RichText::new(config::data_dir().display().to_string()).monospace().size(12.0).color(FAINT));
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Utter {}", env!("CARGO_PKG_VERSION"))).size(12.0).color(FAINT));
                });
                ui.add_space(20.0);
            });
    }
}

impl UtterApp {
    fn shortcut_row(&mut self, ui: &mut egui::Ui, settings: &mut Settings, action: Action) {
        let (current, default, what) = match action {
            Action::Dictate => (
                &mut settings.hotkey,
                config::default_hotkey(),
                "Talk, and the text appears where you're typing.",
            ),
            Action::Command => (
                &mut settings.command_hotkey,
                config::default_command_hotkey(),
                "Edit selected text, or ask AI to write something, by voice.",
            ),
            Action::PasteLast => (
                &mut settings.paste_last_hotkey,
                config::default_paste_last_hotkey(),
                "Paste your last dictation again.",
            ),
        };
        let buf = self
            .hotkey_bufs
            .entry(action)
            .or_insert_with(|| current.clone());
        let mut apply = None;
        ui.horizontal(|ui| {
            ui.add_sized(
                vec2(110.0, 24.0),
                egui::Label::new(RichText::new(action.label()).color(TEXT)),
            );
            ui.add(
                egui::TextEdit::singleline(buf)
                    .hint_text(default)
                    .desired_width(180.0),
            );
            if small_button(ui, "Apply").clicked() {
                apply = Some(buf.trim().to_string());
            }
            kbd(ui, &hotkey::pretty(current));
        });
        if let Some(text) = apply {
            match self.hotkeys.apply(action, &text) {
                Ok(()) => {
                    *current = text.clone();
                    let msg = if text.is_empty() {
                        "Turned off.".to_string()
                    } else {
                        format!("Saved. Press {} anywhere.", hotkey::pretty(&text))
                    };
                    self.hotkey_feedback.insert(action, (true, msg));
                }
                Err(e) => {
                    self.hotkey_feedback.insert(action, (false, e));
                }
            }
        }
        let (color, msg) = match self.hotkey_feedback.get(&action) {
            Some((ok, msg)) => (if *ok { GREEN } else { RED }, msg.as_str()),
            None => match self.hotkeys.errors.get(&action) {
                Some(e) => (RED, e.as_str()),
                None => (FAINT, what),
            },
        };
        ui.horizontal(|ui| {
            ui.add_space(116.0);
            ui.label(RichText::new(msg).size(12.5).color(color));
        });
        ui.add_space(4.0);
    }
}

fn style_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, style: &mut WritingStyle) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(style.label())
        .width(130.0)
        .show_ui(ui, |ui| {
            for s in WritingStyle::ALL {
                ui.selectable_value(style, s, s.label())
                    .on_hover_text(s.hint());
            }
        });
}

/// Picks a notes template id ("general", "standup", …, or "custom").
pub(super) fn template_combo(ui: &mut egui::Ui, id: &str, value: &mut String) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(templates::name_for(value))
        .width(200.0)
        .show_ui(ui, |ui| {
            for t in templates::TEMPLATES {
                ui.selectable_value(value, t.id.to_string(), t.name)
                    .on_hover_text(t.description);
            }
            ui.selectable_value(value, "custom".to_string(), "My template")
                .on_hover_text("Your own sections, written in Settings → Meetings.");
        });
}

fn title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(title).size(16.0).strong().color(TEXT));
        if !subtitle.is_empty() {
            ui.label(RichText::new(subtitle).size(12.5).color(MUTED));
        }
    });
    ui.add_space(6.0);
}

fn key_row(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut String,
    hint: &'static str,
    url: &str,
    reveal: bool,
) {
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(110.0, 24.0),
            egui::Label::new(RichText::new(name).color(TEXT)),
        );
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .password(!reveal)
                .desired_width(340.0),
        );
        if value.trim().is_empty() {
            if !url.is_empty() {
                ui.hyperlink_to(
                    RichText::new("Get a key ↗").size(12.5),
                    format!("https://{url}"),
                );
            }
        } else {
            ui.label(RichText::new("✓").color(GREEN));
        }
    });
}
