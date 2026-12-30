//! The full-screen layer, like a game overlay's: its hotkey (Alt+Shift+O at first) lays a see-through window over the
//! whole screen, the game dimmed behind it, with panels -- Now playing, Queue, Search, Lyrics, Library -- to move,
//! size and pin. It is only a window above the others, never anything inside the game, so it shows over windowed and
//! borderless games and anti-cheat has nothing to see. Closed (Esc or the hotkey), the game gets the keyboard back and
//! the pinned panels stay over it, clicks going through them.

use crate::settings::{Settings, PANELS};
use eframe::egui::{self, Color32, RichText, Vec2};
use noctorium_client::{parts::Track, State};
use serde_json::{json, Value};

const MOODS: [(&str, &str); 7] = [("FOCUS", "Focus"), ("GYM", "Gym"), ("CHILL", "Chill"), ("PARTY", "Party"), ("SLEEP", "Sleep"), ("SAD", "Sad"), ("HAPPY", "Happy")];

pub fn title(panel: &str) -> &'static str {
    match panel {
        "nowPlaying" => "Now playing",
        "queue" => "Queue",
        "search" => "Search",
        "lyrics" => "Lyrics",
        _ => "Library",
    }
}

/// Where a panel starts on a screen of `size`: side by side across it, Now playing on the left.
fn first_place(panel: &str, size: Vec2) -> (egui::Pos2, Vec2) {
    let index = PANELS.iter().position(|p| *p == panel).unwrap_or(0) as f32;
    let width = ((size.x - 48.0) / 5.0 - 12.0).clamp(240.0, 380.0);
    // Below the card, which keeps its corner.
    (egui::pos2(24.0 + index * (width + 12.0), 150.0), Vec2::new(width, (size.y * 0.55).max(320.0)))
}

/// What the layer holds between frames.
#[derive(Default)]
pub struct Layer {
    pub open: bool,
    query: String,
    /// The song lyrics were last asked for.
    lyrics_for: Option<String>,
    /// The window that had the keyboard before the layer took it: the game, given it back on closing.
    game: Option<isize>,
    /// Whether the keyboard was asked for since it opened.
    focused: bool,
    #[cfg(target_os = "linux")]
    pub x11: Option<std::rc::Rc<crate::x11::X11>>,
}

/// Everything a frame of the layer draws with.
pub struct Frame<'a> {
    pub state: &'a State,
    pub settings: &'a Settings,
    pub cover: Option<egui::TextureId>,
    /// Background, writing, accent.
    pub colours: ([u8; 3], [u8; 3], [u8; 3]),
    /// The screen it covers, in points: left, top, width, height.
    pub screen: [f32; 4],
}

/// What a frame asks of the overlay.
#[derive(Default)]
pub struct Asks {
    pub commands: Vec<Value>,
    /// The panels to pin from now on, when a pin was pressed.
    pub pinned: Option<Vec<String>>,
}

impl Layer {
    /// Opens or closes it: the keyboard to the layer, or back to the game.
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.focused = false;
        if self.open {
            self.game = self.foreground();
        } else if let Some(game) = self.game.take() {
            self.give_focus(game);
        }
    }

    /// Whether anything is on the screen: the layer, or pinned panels over the game.
    pub fn shown(&self, settings: &Settings) -> bool {
        self.open || !settings.pinned.is_empty()
    }

    /// Draws the layer into the overlay's own window, which covers the screen while it is shown (see main.rs): a
    /// second window would be opaque, since only the first one egui makes is see-through on Windows.
    pub fn draw(&mut self, ctx: &egui::Context, frame: Frame) -> Asks {
        let mut asks = Asks::default();
        let [_, _, width, height] = frame.screen;
        if self.open && !self.focused {
            self.focused = true;
            #[cfg(target_os = "linux")]
            if let Some(x11) = &self.x11 {
                x11.focus(None);
            }
            #[cfg(not(target_os = "linux"))]
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.toggle();
        }
        {
            let dim = if self.open { (frame.settings.full_dim.min(100) * 255 / 100) as u8 } else { 0 };
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::from_black_alpha(dim))).show(ctx, |ui| {
                if self.open {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        ui.label(RichText::new("Noctorium").size(20.0).strong().color(Color32::WHITE));
                        ui.label(RichText::new(format!("{}  or Esc: back to the game", crate::settings::key_name(&frame.settings.hotkey_full_screen))).color(Color32::from_white_alpha(150)));
                    });
                }
            });
            // Not until the window covers the screen: egui keeps a panel where it first fits, inside the small window.
            if ctx.screen_rect().width() < width * 0.9 || ctx.screen_rect().height() < height * 0.9 {
                ctx.request_repaint();
                return asks;
            }
            for panel in &frame.settings.full_panels {
                let pinned = frame.settings.pinned.contains(panel);
                if !self.open && !pinned {
                    continue;
                }
                let (pos, size) = first_place(panel, Vec2::new(width, height));
                let ([br, bg, bb], _, _) = frame.colours;
                let window = egui::Window::new(title(panel))
                    // A place of its own on each size of screen: one from a wide screen would lie over the others on a narrow one.
                    .id(egui::Id::new(("panel", panel, width as i32, height as i32)))
                    .default_pos(pos)
                    .default_size(size - Vec2::splat(26.0)) // less the frame's margin and line
                    .resizable(self.open)
                    .movable(self.open)
                    .collapsible(false)
                    .frame(egui::Frame::new().fill(Color32::from_rgba_unmultiplied(br, bg, bb, 240)).corner_radius(12).inner_margin(12).stroke(egui::Stroke::new(1.0_f32, Color32::from_white_alpha(40))));
                window.show(ctx, |ui| {
                    if self.open {
                        ui.horizontal(|ui| {
                            let pin = if pinned { "📌 Pinned over the game" } else { "📌 Pin over the game" };
                            if ui.selectable_label(pinned, pin).clicked() {
                                let mut all = frame.settings.pinned.clone();
                                if pinned { all.retain(|p| p != panel) } else { all.push(panel.clone()) }
                                asks.pinned = Some(all);
                            }
                        });
                        ui.separator();
                    }
                    match panel.as_str() {
                        "nowPlaying" => now_playing(ui, &frame, &mut asks.commands),
                        "queue" => queue(ui, &frame, &mut asks.commands),
                        "search" => self.search(ui, &frame, &mut asks.commands),
                        "lyrics" => self.lyrics(ui, &frame, &mut asks.commands),
                        _ => library(ui, &frame, &mut asks.commands),
                    }
                });
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        asks
    }

    /// The window with the keyboard now.
    fn foreground(&self) -> Option<isize> {
        #[cfg(windows)]
        {
            // SAFETY: no arguments; returns a handle or null.
            let window = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            (!window.is_null()).then_some(window as isize)
        }
        #[cfg(target_os = "linux")]
        return self.x11.as_ref()?.focused().map(|window| window as isize);
        #[cfg(not(any(windows, target_os = "linux")))]
        None
    }

    fn give_focus(&self, window: isize) {
        #[cfg(windows)]
        // SAFETY: a window handle taken from GetForegroundWindow; a closed window is refused, not misused.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(window as _);
        }
        #[cfg(target_os = "linux")]
        if let Some(x11) = &self.x11 {
            x11.focus(Some(window as u32));
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = window;
    }

    fn search(&mut self, ui: &mut egui::Ui, frame: &Frame, commands: &mut Vec<Value>) {
        let field = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Songs, artists, playlists…").desired_width(f32::INFINITY));
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.query.trim().is_empty() {
            commands.push(json!({ "type": "search", "query": self.query.trim() }));
        }
        let search = &frame.state.search;
        if search.loading {
            ui.spinner();
        }
        egui::ScrollArea::vertical().id_salt("search").show(ui, |ui| {
            let found = raw_list(frame.state, "search", "tracks");
            for (index, track) in search.tracks.iter().enumerate() {
                if song_row(ui, track, false) {
                    commands.push(json!({ "type": "play", "track": found.get(index), "list": found }));
                }
            }
            if !search.playlists.is_empty() {
                ui.label(RichText::new("Playlists").strong());
                for playlist in &search.playlists {
                    if ui.button(&playlist.title).clicked() {
                        commands.push(json!({ "type": "openPlaylist", "key": playlist.key }));
                    }
                }
            }
        });
    }

    fn lyrics(&mut self, ui: &mut egui::Ui, frame: &Frame, commands: &mut Vec<Value>) {
        let state = frame.state;
        let track = state.playback.track.as_ref();
        // Asked for once a song, while the panel is on the screen.
        if let Some(track) = track {
            if self.lyrics_for.as_deref() != Some(&track.key) && state.lyrics.track_key.as_deref() != Some(&track.key) {
                self.lyrics_for = Some(track.key.clone());
                commands.push(json!({ "type": "lyrics", "track": state.raw.get("playback").map(|p| p["track"].clone()) }));
            }
        }
        let Some(shown) = state.lyrics.shown() else {
            ui.label(if state.lyrics.loading { "Finding the lyrics…" } else if track.is_none() { "Nothing playing." } else { "No lyrics for this song." });
            return;
        };
        let position = state.position_ms();
        let current = shown.lines.iter().rposition(|l| l.start_ms.is_some_and(|s| s <= position));
        let accent = rgb(frame.colours.2);
        egui::ScrollArea::vertical().id_salt("lyrics").show(ui, |ui| {
            for (index, line) in shown.lines.iter().enumerate() {
                let here = Some(index) == current;
                let text = RichText::new(if line.text.is_empty() { "♪" } else { &line.text }).size(if here { 18.0 } else { 15.0 });
                let label = ui.add(egui::Label::new(if here { text.color(accent).strong() } else { text }).sense(egui::Sense::click()));
                if here && shown.synced {
                    label.scroll_to_me(Some(egui::Align::Center));
                }
                if let (true, Some(start)) = (label.clicked(), line.start_ms) {
                    commands.push(json!({ "type": "seek", "positionMs": start }));
                }
            }
            if let Some(by) = &shown.attribution {
                ui.label(RichText::new(by).small().weak());
            }
        });
    }
}

fn now_playing(ui: &mut egui::Ui, frame: &Frame, commands: &mut Vec<Value>) {
    let state = frame.state;
    let accent = rgb(frame.colours.2);
    let Some(track) = state.current() else {
        ui.label(if state.connected { "Nothing playing." } else { "Waiting for Noctorium…" });
        return;
    };
    let side = ui.available_width().min(260.0);
    match frame.cover {
        Some(cover) => {
            ui.add(egui::Image::new((cover, Vec2::splat(side))).corner_radius(8));
        }
        None => {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
            ui.painter().rect_filled(rect, 8, accent.gamma_multiply(0.35));
        }
    }
    ui.add(egui::Label::new(RichText::new(&track.title).size(18.0).strong()).truncate());
    ui.add(egui::Label::new(RichText::new(&track.artist_line).weak()).truncate());
    let duration = state.playback.duration_ms;
    if duration > 0 {
        let mut at = state.position_ms() as f32 / 1000.0;
        let seek = ui.add(egui::Slider::new(&mut at, 0.0..=duration as f32 / 1000.0).show_value(false));
        if seek.drag_stopped() || (seek.changed() && !seek.dragged()) {
            commands.push(json!({ "type": "seek", "positionMs": (at * 1000.0) as u64 }));
        }
        ui.label(RichText::new(format!("{} / {}", clock(state.position_ms()), clock(duration))).small().weak());
    }
    let playing = state.playback.status == "playing";
    let liked = state.is_liked(track);
    let queue = &state.queue;
    ui.horizontal(|ui| {
        let mut button = |label: &str, on: bool, kind: &str, extra: Value| {
            if ui.add(egui::Button::new(RichText::new(label).size(20.0).color(if on { accent } else { Color32::WHITE })).frame(false)).clicked() {
                let mut command = if extra.is_object() { extra } else { json!({}) };
                command["type"] = json!(kind);
                commands.push(command);
            }
        };
        button("🔀", queue.shuffle, "shuffle", Value::Null);
        button("⏮", false, "previous", Value::Null);
        button(if playing { "⏸" } else { "▶" }, false, "toggle", Value::Null);
        button("⏭", false, "next", Value::Null);
        button(if queue.repeat == "ONE" { "🔂" } else { "🔁" }, queue.repeat != "OFF" && !queue.repeat.is_empty(), "repeat", Value::Null);
        button(if liked { "♥" } else { "♡" }, liked, "like", json!({ "track": state.raw.get("playback").map(|p| p["track"].clone()) }));
    });
    let mut volume = state.playback.volume;
    if ui.add(egui::Slider::new(&mut volume, 0.0..=1.0).show_value(false).text("Volume")).changed() {
        commands.push(json!({ "type": "volume", "value": volume }));
    }
}

fn queue(ui: &mut egui::Ui, frame: &Frame, commands: &mut Vec<Value>) {
    let queue = &frame.state.queue;
    if queue.tracks.is_empty() {
        ui.label("The queue is empty.");
        return;
    }
    ui.label(RichText::new("Drag a song to move it.").small().weak());
    egui::ScrollArea::vertical().id_salt("queue").show(ui, |ui| {
        for (index, track) in queue.tracks.iter().enumerate() {
            let here = index as i32 == queue.current_index;
            let row = ui.dnd_drag_source(egui::Id::new(("queue", index)), index, |ui| {
                ui.add(egui::Label::new(RichText::new(format!("{} — {}", track.title, track.artist_line)).color(if here { rgb(frame.colours.2) } else { Color32::WHITE })).truncate().sense(egui::Sense::click()))
            });
            if row.inner.double_clicked() || row.inner.clicked() {
                commands.push(json!({ "type": "jump", "index": index }));
            }
            if let Some(from) = row.response.dnd_release_payload::<usize>() {
                if *from != index {
                    commands.push(json!({ "type": "moveQueue", "from": *from, "to": index }));
                }
            }
        }
    });
}

fn library(ui: &mut egui::Ui, frame: &Frame, commands: &mut Vec<Value>) {
    let state = frame.state;
    let library = &state.library;
    if let Some(open) = &library.open {
        ui.horizontal(|ui| {
            if ui.button("←").on_hover_text("Back to the library").clicked() {
                commands.push(json!({ "type": "closePlaylist" }));
            }
            ui.add(egui::Label::new(RichText::new(&open.title).strong()).truncate());
        });
        ui.horizontal(|ui| {
            if ui.button("▶ Play").clicked() {
                commands.push(json!({ "type": "playPlaylist", "key": open.key }));
            }
            if ui.button("🔀 Shuffle").clicked() {
                commands.push(json!({ "type": "playPlaylist", "key": open.key, "shuffle": true }));
            }
        });
        if library.open_loading {
            ui.spinner();
        }
        egui::ScrollArea::vertical().id_salt("open").show(ui, |ui| {
            for track in open.tracks.iter().flatten() {
                if song_row(ui, track, state.is_liked(track)) {
                    commands.push(json!({ "type": "playPlaylist", "key": open.key, "startAt": track.key }));
                }
            }
        });
        return;
    }
    ui.label(RichText::new("Mood radio").strong());
    ui.horizontal_wrapped(|ui| {
        for (mood, name) in MOODS {
            if ui.button(name).clicked() {
                commands.push(json!({ "type": "moodRadio", "mood": mood }));
            }
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().id_salt("library").show(ui, |ui| {
        for playlist in state.sidebar_playlists() {
            let name = if playlist.liked { format!("♥ {}", playlist.title) } else { playlist.title.clone() };
            if ui.add(egui::Button::new(name).frame(false).truncate()).clicked() {
                commands.push(json!({ "type": "openPlaylist", "key": playlist.key }));
            }
        }
        if library.playlists.is_empty() {
            ui.label(if library.loading { "Loading your library…" } else { "No playlists yet." });
        }
    });
}

/// A song as a row; true when it was clicked to play.
fn song_row(ui: &mut egui::Ui, track: &Track, liked: bool) -> bool {
    let heart = if liked { "♥ " } else { "" };
    ui.add(egui::Button::new(format!("{heart}{} — {}", track.title, track.artist_line)).frame(false).truncate()).clicked()
}

/// The songs of a part as Noctorium sent them, to send back whole in a command.
fn raw_list(state: &State, part: &str, field: &str) -> Vec<Value> {
    state.raw.get(part).and_then(|p| p[field].as_array().cloned()).unwrap_or_default()
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panels_start_side_by_side_on_the_screen() {
        let screen = Vec2::new(1920.0, 1080.0);
        let places: Vec<_> = PANELS.iter().map(|p| first_place(p, screen)).collect();
        for pair in places.windows(2) {
            assert!(pair[0].0.x + pair[0].1.x <= pair[1].0.x, "{pair:?}");
        }
        let (last, size) = places[4];
        assert!(last.x + size.x <= screen.x);
    }

    #[test]
    fn closing_opens_nothing_and_pins_keep_it_shown() {
        let mut layer = Layer::default();
        let mut settings = Settings::default();
        assert!(!layer.shown(&settings));
        layer.toggle();
        assert!(layer.open && layer.shown(&settings));
        layer.toggle();
        settings.pinned = vec!["lyrics".into()];
        assert!(!layer.open && layer.shown(&settings));
    }
}
