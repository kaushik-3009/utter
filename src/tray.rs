//! The menu-bar (macOS) / system-tray (Windows) icon, so Utter can keep
//! running in the background after you close its window.
//!
//! It must be created on the main thread once the event loop is running,
//! which is why the UI creates it lazily on its first frame.

use crate::engine::Cmd;
use crossbeam_channel::Sender;
use eframe::egui;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct Tray {
    _icon: TrayIcon,
}

/// Set when "Quit" is chosen, so closing the window really quits.
pub type QuitFlag = Arc<AtomicBool>;

impl Tray {
    pub fn new(ctx: &egui::Context, engine: Sender<Cmd>, quit: QuitFlag) -> Result<Self, String> {
        let menu = Menu::new();
        let open = MenuItem::with_id("open", "Open Utter", true, None);
        let dictate = MenuItem::with_id("dictate", "Start / stop dictation", true, None);
        let meeting = MenuItem::with_id("meeting", "Start / stop meeting notes", true, None);
        let paste = MenuItem::with_id("paste", "Copy last dictation", true, None);
        let quit_item = MenuItem::with_id("quit", "Quit Utter", true, None);
        menu.append_items(&[
            &open,
            &PredefinedMenuItem::separator(),
            &dictate,
            &meeting,
            &paste,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ])
        .map_err(|e| e.to_string())?;

        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Utter");
        // On macOS a "template" icon follows the menu bar's light/dark colour.
        let builder = if cfg!(target_os = "macos") {
            builder.with_icon_as_template(icon()?)
        } else {
            builder.with_icon(icon()?)
        };
        let icon = builder.build().map_err(|e| e.to_string())?;

        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let show = || {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            };
            match event.id.0.as_str() {
                "open" => show(),
                "dictate" => {
                    let _ = engine.send(Cmd::ToggleDictation);
                }
                "meeting" => {
                    let _ = engine.send(Cmd::ToggleMeeting);
                    show();
                }
                "paste" => {
                    let _ = engine.send(Cmd::CopyLast);
                }
                "quit" => {
                    quit.store(true, Ordering::SeqCst);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                _ => {}
            }
            ctx.request_repaint();
        }));

        Ok(Self { _icon: icon })
    }
}

/// Draws the icon in code (a microphone-ish rounded bar with sound waves),
/// so there's no image file to ship.
fn icon() -> Result<Icon, String> {
    const N: u32 = 32;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    let mut put = |x: u32, y: u32, a: u8| {
        let i = ((y * N + x) * 4) as usize;
        let alpha = a.max(rgba[i + 3]);
        rgba[i..i + 4].copy_from_slice(&[0, 0, 0, alpha]);
    };
    // Five vertical bars of different heights: a little level meter.
    let heights = [8u32, 16, 24, 16, 8];
    for (i, h) in heights.iter().enumerate() {
        let x0 = 4 + i as u32 * 5;
        let y0 = (N - h) / 2;
        for x in x0..x0 + 3 {
            for y in y0..y0 + h {
                // Soften the ends.
                let edge = y == y0 || y == y0 + h - 1;
                put(x, y, if edge { 140 } else { 255 });
            }
        }
    }
    Icon::from_rgba(rgba, N, N).map_err(|e| e.to_string())
}
