//! Utter: voice dictation and meeting notes for your desktop.
//!
//! How the pieces fit:
//!
//! ```text
//!  global shortcut ──┐
//!                    ├─► engine (Cmd channel) ──► audio::Recorder (mic)
//!  UI buttons ───────┤          │
//!                               ├─► transcribe (Whisper on-device / cloud BYOK)
//!  tray icon ────────┘          ├─► llm (polish, voice commands, notes, Q&A)
//!                               ├─► output (paste / type / copy)
//!                               └─► audio::Recorder (computer audio, meetings)
//!  UI (Slint) ◄── engine::Shared (status, history, meetings, downloads, toasts)
//! ```

// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_context;
mod audio;
mod autostart;
mod calendar;
mod config;
mod demo;
mod detect;
mod engine;
mod hotkey;
mod keyhook;
mod live;
mod llm;
mod models;
mod net;
mod output;
mod phonon;
mod player;
mod secrets;
mod speakers;
mod storage;
#[cfg(feature = "streaming")]
mod streaming;
mod templates;
mod textproc;
mod transcribe;
mod ui;

fn main() -> Result<(), slint::PlatformError> {
    // Started by "Launch at login": open tucked away in the tray / menu bar.
    let background = std::env::args().any(|a| a == "--background");
    demo::seed();
    let result = ui::run(background);
    // Free the Whisper model before exiting. On macOS, ggml's Metal backend
    // checks at exit that nothing still uses the GPU, and aborts (a crash
    // report on every Quit) if a model is still loaded.
    transcribe::local::unload();
    result
}
