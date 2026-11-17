//! Utter: voice dictation and meeting notes for your desktop.
//!
//! How the pieces fit:
//!
//! ```text
//!  global shortcut ──┐
//!                    ├─► engine (Cmd channel) ──► audio::Recorder (mic)
//!  UI buttons ───────┤          │
//!                               ├─► transcribe (Whisper on-device / cloud BYOK)
//!  menu-bar icon ────┘          ├─► llm (polish, voice commands, notes, Q&A)
//!                               ├─► output (paste / type / copy)
//!                               └─► audio::Recorder (computer audio, meetings)
//!  UI ◄── engine::Shared (status, history, meetings, downloads, toasts)
//! ```

// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_context;
mod audio;
mod autostart;
mod config;
mod detect;
mod engine;
mod hotkey;
mod llm;
mod models;
mod net;
mod output;
mod storage;
mod templates;
mod textproc;
mod transcribe;
mod tray;
mod ui;

use eframe::egui;

fn main() -> eframe::Result {
    // Started by "Launch at login": open tucked away in the menu bar.
    let background = std::env::args().any(|a| a == "--background");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Utter")
            .with_inner_size([1080.0, 720.0])
            .with_min_inner_size([860.0, 580.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Utter",
        options,
        Box::new(|cc| Ok(Box::new(ui::UtterApp::new(cc, background)))),
    )
}
