//! Noctorium Overlay: what is playing, the controls and the queue, over a game.
//!
//! A window of its own -- transparent, always on top, and one clicks go through -- so nothing is injected into the
//! game and no graphics API is hooked: it shows over windowed and borderless games, not exclusive fullscreen ones.
//! Noctorium opens it from Settings › Front end with its player page's address in `NOCTORIUM_ADDRESS`; the overlay
//! plays nothing itself (see remote.rs). Alt+Shift+N brings up the controls and the queue, and takes them away.

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod remote;

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use remote::{News, Remote};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HOTKEY_NAME: &str = "Alt+Shift+N";

/// A song as the overlay shows it: its title and its artists.
fn song(wire: &Value) -> Option<(String, String)> {
    let title = wire["title"].as_str()?.to_string();
    let artist = match wire["artistLine"].as_str() {
        Some(line) => line.to_string(),
        None => wire["artists"].as_array().map(|all| all.iter().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
    };
    Some((title, artist))
}

/// What Noctorium last said that the overlay shows.
#[derive(Default)]
struct Now {
    song: Option<(String, String)>,
    playing: bool,
    position_ms: i64,
    duration_ms: i64,
    /// When the position was said, so it moves on between messages.
    said: Option<Instant>,
    queue: Vec<(String, String)>,
    current: Option<usize>,
    lost: bool,
    notice: Option<(String, bool, Instant)>,
}

impl Now {
    fn take(&mut self, news: News) {
        match news {
            News::Part(name, data) => {
                self.lost = false;
                match name.as_str() {
                    "playback" => {
                        self.song = song(&data["track"]);
                        self.playing = data["status"] == "playing";
                        self.position_ms = data["positionMs"].as_i64().unwrap_or(0);
                        self.duration_ms = data["durationMs"].as_i64().unwrap_or(0);
                        self.said = Some(Instant::now());
                    }
                    "queue" => {
                        self.queue = data["tracks"].as_array().map(|all| all.iter().filter_map(song).collect()).unwrap_or_default();
                        self.current = data["currentIndex"].as_i64().and_then(|i| usize::try_from(i).ok()).filter(|&i| i < self.queue.len());
                    }
                    _ => {}
                }
            }
            News::Notice(text, bad) => self.notice = Some((text, bad, Instant::now())),
            News::Lost => self.lost = true,
        }
    }

    /// How far into the song, `at` a moment after it was said.
    fn position(&self, at: Instant) -> i64 {
        let moved = match (self.playing, self.said) {
            (true, Some(said)) => at.saturating_duration_since(said).as_millis() as i64,
            _ => 0,
        };
        let position = self.position_ms + moved;
        if self.duration_ms > 0 { position.min(self.duration_ms) } else { position }
    }
}

fn clock(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

struct Overlay {
    now: Arc<Mutex<Now>>,
    /// None when not opened by Noctorium: then the overlay says only that.
    remote: Option<Remote>,
    /// The controls and the queue, which take clicks; otherwise only now playing, which clicks go through.
    open: bool,
    pressed: Receiver<()>,
    /// Kept for as long as the hotkey should work.
    _hotkeys: Option<GlobalHotKeyManager>,
    hotkey_problem: Option<String>,
    /// The window, on Windows: see [`Overlay::show_layered`].
    hwnd: Option<isize>,
}

/// The window's handle, on Windows.
fn hwnd(cc: &eframe::CreationContext) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

impl Overlay {
    /// Clicks going through make the window layered (winit adds WS_EX_LAYERED each time), and Windows never draws a
    /// layered window until it is given an opacity: so it is given one, fully opaque, after every change. The
    /// window's own per-pixel transparency still applies.
    fn show_layered(&self) {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA};
            // SAFETY: the window is this program's own and lives as long as the app.
            unsafe { SetLayeredWindowAttributes(hwnd as _, 0, 255, LWA_ALPHA) };
        }
    }

    fn new(cc: &eframe::CreationContext) -> Overlay {
        let ctx = &cc.egui_ctx;
        ctx.set_visuals(egui::Visuals::dark());
        let now = Arc::new(Mutex::new(Now::default()));
        let remote = remote::address(std::env::var("NOCTORIUM_ADDRESS").ok()).ok().map(|address| {
            let (now, ctx) = (now.clone(), ctx.clone());
            Remote::connect(&address, move |news| {
                now.lock().unwrap().take(news);
                ctx.request_repaint();
            })
        });
        let (tell, pressed) = channel();
        let hotkey = HotKey::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyN);
        let wake = ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.id == hotkey.id() && event.state == HotKeyState::Pressed {
                let _ = tell.send(());
                wake.request_repaint();
            }
        }));
        let (hotkeys, hotkey_problem) = match GlobalHotKeyManager::new().and_then(|m| m.register(hotkey).map(|_| m)) {
            Ok(m) => (Some(m), None),
            Err(e) => (None, Some(format!("{HOTKEY_NAME} is not free ({e}).")))
        };
        Overlay { now, remote, open: false, pressed, _hotkeys: hotkeys, hotkey_problem, hwnd: hwnd(cc) }
    }

    fn command(&self, kind: &str) {
        if let Some(remote) = &self.remote {
            remote.command(json!({ "type": kind }));
        }
    }

    fn card(&mut self, ui: &mut egui::Ui) {
        let Some(_) = &self.remote else {
            ui.label(remote::NOT_FROM_NOCTORIUM);
            return;
        };
        let at = Instant::now();
        let now = self.now.lock().unwrap();
        if now.lost {
            ui.label(egui::RichText::new("Waiting for Noctorium…").weak());
        }
        match &now.song {
            Some((title, artist)) => {
                ui.label(egui::RichText::new(title).strong().size(15.0));
                ui.label(egui::RichText::new(artist).weak());
                if now.duration_ms > 0 {
                    let position = now.position(at);
                    ui.add(egui::ProgressBar::new(position as f32 / now.duration_ms as f32).desired_height(4.0));
                    ui.label(egui::RichText::new(format!("{} / {}", clock(position), clock(now.duration_ms))).small().weak());
                }
            }
            None => {
                ui.label(egui::RichText::new("Nothing playing").weak());
            }
        }
        if let Some((text, bad, when)) = &now.notice {
            if at.saturating_duration_since(*when) < Duration::from_secs(4) {
                let text = egui::RichText::new(text).small();
                ui.label(if *bad { text.color(ui.visuals().error_fg_color) } else { text });
            }
        }
        if !self.open {
            let hint = self.hotkey_problem.clone().unwrap_or_else(|| format!("{HOTKEY_NAME}: controls and queue"));
            ui.label(egui::RichText::new(hint).small().weak());
            return;
        }
        let playing = now.playing;
        let (queue, current) = (now.queue.clone(), now.current);
        drop(now);
        ui.horizontal(|ui| {
            if ui.button("⏮").on_hover_text("Previous").clicked() {
                self.command("previous");
            }
            if ui.button(if playing { "⏸" } else { "▶" }).on_hover_text(if playing { "Pause" } else { "Play" }).clicked() {
                self.command("toggle");
            }
            if ui.button("⏭").on_hover_text("Next").clicked() {
                self.command("next");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").on_hover_text("Close the overlay").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        ui.separator();
        ui.label(egui::RichText::new("Queue").strong());
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            if queue.is_empty() {
                ui.label(egui::RichText::new("The queue is empty.").weak());
            }
            for (index, (title, artist)) in queue.iter().enumerate() {
                if ui.selectable_label(current == Some(index), format!("{title} — {artist}")).clicked() {
                    if let Some(remote) = &self.remote {
                        remote.command(json!({ "type": "jump", "index": index }));
                    }
                }
            }
        });
        ui.label(egui::RichText::new(format!("{HOTKEY_NAME}: back to the game")).small().weak());
    }
}

impl eframe::App for Overlay {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while self.pressed.try_recv().is_ok() {
            self.open = !self.open;
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(!self.open));
            // The command is carried out after this frame: the next one sets the opacity again.
            ctx.request_repaint();
        }
        self.show_layered();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(14, 14, 22, 225))
                .corner_radius(12.0)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.card(ui);
                });
        });
        if self.now.lock().unwrap().playing {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Noctorium Overlay")
            .with_position([24.0, 24.0])
            .with_inner_size([340.0, 440.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_mouse_passthrough(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_active(false),
        ..Default::default()
    };
    eframe::run_native("Noctorium Overlay", options, Box::new(|cc| Ok(Box::new(Overlay::new(cc)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, data: Value) -> News {
        News::Part(name.into(), data)
    }

    #[test]
    fn playback_and_queue_are_read() {
        let mut now = Now::default();
        let track = json!({ "title": "Song", "artistLine": "Someone", "artists": [] });
        now.take(part("playback", json!({ "status": "playing", "track": track, "positionMs": 1000, "durationMs": 5000 })));
        now.take(part("queue", json!({ "tracks": [track, { "title": "Other", "artists": [{ "name": "A" }, { "name": "B" }] }], "currentIndex": 1 })));
        assert_eq!(now.song, Some(("Song".into(), "Someone".into())));
        assert!(now.playing);
        assert_eq!(now.queue[1], ("Other".into(), "A, B".into()));
        assert_eq!(now.current, Some(1));
        now.take(part("queue", json!({ "tracks": [], "currentIndex": 3 })));
        assert_eq!(now.current, None);
    }

    #[test]
    fn the_position_moves_on_only_while_playing_and_stops_at_the_end() {
        let mut now = Now::default();
        now.take(part("playback", json!({ "status": "playing", "positionMs": 1000, "durationMs": 3000 })));
        let said = now.said.unwrap();
        assert_eq!(now.position(said + Duration::from_millis(500)), 1500);
        assert_eq!(now.position(said + Duration::from_secs(10)), 3000);
        now.take(part("playback", json!({ "status": "paused", "positionMs": 1000, "durationMs": 3000 })));
        assert_eq!(now.position(now.said.unwrap() + Duration::from_secs(1)), 1000);
    }

    #[test]
    fn a_lost_connection_shows_until_noctorium_speaks_again() {
        let mut now = Now::default();
        now.take(News::Lost);
        assert!(now.lost);
        now.take(part("likes", json!({})));
        assert!(!now.lost);
        assert_eq!(clock(61_000), "1:01");
    }
}
