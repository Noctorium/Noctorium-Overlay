//! overlay.json: how the overlay looks and behaves, written by Noctorium's Settings › Noctorium Overlay and read again
//! whenever it changes. The overlay writes back only where it was dragged to. The names are Noctorium's own
//! (OverlaySettings in Noctorium-Desktop's OverlayControl.kt); a field missing from the file takes its default.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub layout: String,
    pub show: String,
    pub show_seconds: u64,
    pub corner: String,
    pub offset_x: i32,
    pub offset_y: i32,
    pub x: i32,
    pub y: i32,
    pub moving: bool,
    pub screen: usize,
    /// The screen by its name, from the list the overlay writes (see [`SettingsFile::save_screens`]); blank is `screen`.
    pub screen_name: String,
    pub scale: u32,
    pub width: u32,
    pub queue_rows: usize,
    pub follow_theme: bool,
    pub background: String,
    pub text: String,
    pub accent: String,
    pub theme_background: String,
    pub theme_text: String,
    pub theme_accent: String,
    pub opacity: u32,
    pub corner_radius: u32,
    pub border_width: u32,
    pub glow: bool,
    pub shadow: bool,
    pub font_size: u32,
    pub bold_title: bool,
    pub cover_size: u32,
    pub show_cover: bool,
    pub show_artist: bool,
    pub show_progress: bool,
    pub show_times: bool,
    pub show_up_next: bool,
    pub show_like: bool,
    pub show_notices: bool,
    pub show_bars: bool,
    pub show_hint: bool,
    pub motion: u32,
    pub hotkey_controls: String,
    pub hotkey_play_pause: String,
    pub hotkey_next: String,
    pub hotkey_previous: String,
    pub hotkey_like: String,
    pub hotkey_volume_up: String,
    pub hotkey_volume_down: String,
    /// The full-screen layer (see layer.rs): its hotkey, how dark the game goes behind it (0-100), its panels, and the
    /// panels pinned to stay over the game once it closes. Panels: nowPlaying, queue, search, lyrics, library.
    pub hotkey_full_screen: String,
    pub full_dim: u32,
    pub full_panels: Vec<String>,
    pub pinned: Vec<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            layout: "card".into(),
            show: "always".into(),
            show_seconds: 6,
            corner: "topLeft".into(),
            offset_x: 24,
            offset_y: 24,
            x: 24,
            y: 24,
            moving: false,
            screen: 0,
            screen_name: String::new(),
            scale: 100,
            width: 340,
            queue_rows: 8,
            follow_theme: true,
            background: "#0E0E16".into(),
            text: "#FFFFFF".into(),
            accent: "#8B5CF6".into(),
            theme_background: "#0E0E16".into(),
            theme_text: "#FFFFFF".into(),
            theme_accent: "#8B5CF6".into(),
            opacity: 88,
            corner_radius: 12,
            border_width: 0,
            glow: false,
            shadow: true,
            font_size: 14,
            bold_title: true,
            cover_size: 56,
            show_cover: true,
            show_artist: true,
            show_progress: true,
            show_times: true,
            show_up_next: false,
            show_like: true,
            show_notices: true,
            show_bars: false,
            show_hint: true,
            motion: 100,
            hotkey_controls: "alt+shift+KeyN".into(),
            hotkey_play_pause: String::new(),
            hotkey_next: String::new(),
            hotkey_previous: String::new(),
            hotkey_like: String::new(),
            hotkey_volume_up: String::new(),
            hotkey_volume_down: String::new(),
            hotkey_full_screen: "alt+shift+KeyO".into(),
            full_dim: 55,
            full_panels: PANELS.iter().map(|p| p.to_string()).collect(),
            pinned: Vec::new(),
        }
    }
}

/// What a hotkey does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Controls,
    PlayPause,
    Next,
    Previous,
    Like,
    VolumeUp,
    VolumeDown,
    FullScreen,
}

/// The full-screen layer's panels, in the order they are laid out at first.
pub const PANELS: [&str; 5] = ["nowPlaying", "queue", "search", "lyrics", "library"];

impl Settings {
    pub fn hotkeys(&self) -> Vec<(Action, &str)> {
        [
            (Action::Controls, &self.hotkey_controls),
            (Action::PlayPause, &self.hotkey_play_pause),
            (Action::Next, &self.hotkey_next),
            (Action::Previous, &self.hotkey_previous),
            (Action::Like, &self.hotkey_like),
            (Action::VolumeUp, &self.hotkey_volume_up),
            (Action::VolumeDown, &self.hotkey_volume_down),
            (Action::FullScreen, &self.hotkey_full_screen),
        ]
        .into_iter()
        .map(|(action, key)| (action, key.trim()))
        .filter(|(_, key)| !key.is_empty())
        .collect()
    }

    /// The background, writing and accent as RGB, from the theme or the overlay's own.
    pub fn colours(&self) -> ([u8; 3], [u8; 3], [u8; 3]) {
        let (b, t, a) = if self.follow_theme {
            (&self.theme_background, &self.theme_text, &self.theme_accent)
        } else {
            (&self.background, &self.text, &self.accent)
        };
        let background = hex(b).unwrap_or([14, 14, 22]);
        let accent = hex(a).unwrap_or([139, 92, 246]);
        let text = readable(hex(t).unwrap_or([255, 255, 255]), background, self.opacity);
        (background, text, accent)
    }
}

/// `#RRGGBB` (or `#AARRGGBB`, its alpha dropped) as RGB.
pub fn hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().trim_start_matches('#');
    let rgb = match digits.len() {
        6 => digits,
        8 => &digits[2..],
        _ => return None,
    };
    let value = u32::from_str_radix(rgb, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

fn luminance([r, g, b]: [u8; 3]) -> f32 {
    let channel = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The writing as chosen, unless it would be hard to read on its background: then white or black, whichever reads.
/// A faint background shows the game through it, so the writing is kept light there.
pub fn readable(text: [u8; 3], background: [u8; 3], opacity: u32) -> [u8; 3] {
    let behind = if opacity < 40 { [20, 20, 20] } else { background };
    if contrast(text, behind) >= 3.0 {
        text
    } else if contrast([255; 3], behind) >= contrast([0; 3], behind) {
        [255; 3]
    } else {
        [0; 3]
    }
}

/// Where the overlay's top-left goes on a screen (`area`: left, top, width, height) for a window of `size`.
pub fn place(settings: &Settings, area: [f32; 4], size: [f32; 2]) -> [f32; 2] {
    let [left, top, width, height] = area;
    let (dx, dy) = (settings.offset_x as f32, settings.offset_y as f32);
    let centre = left + (width - size[0]) / 2.0;
    let right = left + width - size[0] - dx;
    let bottom = top + height - size[1] - dy;
    match settings.corner.as_str() {
        "custom" => [settings.x as f32, settings.y as f32],
        "topCenter" => [centre, top + dy],
        "topRight" => [right, top + dy],
        "bottomLeft" => [left + dx, bottom],
        "bottomCenter" => [centre, bottom],
        "bottomRight" => [right, bottom],
        _ => [left + dx, top + dy],
    }
}

/// Whether the overlay shows now, by its show mode.
pub fn shows(settings: &Settings, playing: bool, controls_open: bool, since_song_changed: Option<std::time::Duration>) -> bool {
    if controls_open || settings.moving {
        return true;
    }
    match settings.show.as_str() {
        "playing" => playing,
        "change" => since_song_changed.is_some_and(|d| d.as_secs() < settings.show_seconds),
        "hotkey" => false,
        _ => true,
    }
}

/// The settings file, read again when it has changed.
pub struct SettingsFile {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
}

impl SettingsFile {
    pub fn new(path: Option<PathBuf>) -> SettingsFile {
        SettingsFile { path, modified: None }
    }

    /// New settings, when the file has changed since it was last read (and the first time).
    pub fn changed(&mut self) -> Option<Settings> {
        let path = self.path.as_ref()?;
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if modified.is_some() && modified == self.modified {
            return None;
        }
        self.modified = modified;
        Some(read(path))
    }

    /// The panels pinned over the game, kept in the file with everything else as it is.
    pub fn save_pinned(&mut self, pinned: &[String]) {
        self.write(|all| all["pinned"] = serde_json::json!(pinned));
    }

    fn write(&mut self, change: impl FnOnce(&mut serde_json::Value)) {
        let Some(path) = &self.path else { return };
        let mut all: serde_json::Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}));
        change(&mut all);
        if let Ok(text) = serde_json::to_string_pretty(&all) {
            let _ = std::fs::write(path, text);
        }
    }

    /// Where the overlay was dragged to, and onto which screen, kept in the file with everything else as it is.
    pub fn save_place(&mut self, x: i32, y: i32, screen: Option<(usize, &str)>) {
        self.write(|all| {
            all["x"] = x.into();
            all["y"] = y.into();
            all["corner"] = "custom".into();
            if let Some((index, name)) = screen {
                all["screen"] = index.into();
                all["screenName"] = name.into();
            }
        });
    }

    /// The screens there are, for Noctorium to offer: overlay-screens.json, beside the settings.
    pub fn save_screens(&self, screens: &serde_json::Value) {
        if let Some(path) = &self.path {
            let _ = std::fs::write(path.with_file_name("overlay-screens.json"), screens.to_string());
        }
    }
}

fn read(path: &Path) -> Settings {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// A hotkey as people write it: "alt+shift+KeyN" is "Alt+Shift+N".
pub fn key_name(hotkey: &str) -> String {
    hotkey
        .split('+')
        .map(|part| {
            let part = part.trim();
            let part = part.strip_prefix("Key").or_else(|| part.strip_prefix("Digit")).unwrap_or(part);
            let mut letters = part.chars();
            letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
        })
        .collect::<Vec<String>>()
        .join("+")
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_read_as_people_write_them() {
        assert_eq!(key_name("alt+shift+KeyN"), "Alt+Shift+N");
        assert_eq!(key_name("ctrl+Digit5"), "Ctrl+5");
    }
    use std::time::Duration;

    #[test]
    fn missing_fields_take_their_defaults_and_unknown_ones_are_ignored() {
        let settings: Settings = serde_json::from_str(r#"{"corner":"bottomRight","scale":150,"later":true}"#).unwrap();
        assert_eq!(settings.corner, "bottomRight");
        assert_eq!(settings.scale, 150);
        assert_eq!(settings.width, 340);
        assert_eq!(settings.hotkeys(), vec![(Action::Controls, "alt+shift+KeyN"), (Action::FullScreen, "alt+shift+KeyO")]);
        assert_eq!(settings.full_panels.len(), 5);
    }

    #[test]
    fn each_corner_is_its_own_place() {
        let mut settings = Settings { offset_x: 10, offset_y: 20, ..Settings::default() };
        let area = [0.0, 0.0, 1000.0, 800.0];
        let size = [300.0, 100.0];
        let at = |s: &Settings| place(s, area, size);
        assert_eq!(at(&settings), [10.0, 20.0]);
        settings.corner = "bottomRight".into();
        assert_eq!(at(&settings), [690.0, 680.0]);
        settings.corner = "topCenter".into();
        assert_eq!(at(&settings), [350.0, 20.0]);
        settings.corner = "custom".into();
        settings.x = 5;
        settings.y = 6;
        assert_eq!(at(&settings), [5.0, 6.0]);
    }

    #[test]
    fn show_modes() {
        let mut settings = Settings::default();
        assert!(shows(&settings, false, false, None));
        settings.show = "playing".into();
        assert!(!shows(&settings, false, false, None));
        assert!(shows(&settings, true, false, None));
        settings.show = "change".into();
        assert!(shows(&settings, true, false, Some(Duration::from_secs(2))));
        assert!(!shows(&settings, true, false, Some(Duration::from_secs(7))));
        settings.show = "hotkey".into();
        assert!(!shows(&settings, true, false, None));
        assert!(shows(&settings, true, true, None));
    }

    #[test]
    fn writing_that_would_not_read_is_made_to() {
        assert_eq!(readable([20, 20, 20], [10, 10, 10], 90), [255; 3]);
        assert_eq!(readable([20, 20, 20], [250, 250, 250], 90), [20, 20, 20]);
        assert_eq!(readable([0, 0, 0], [250, 250, 250], 0), [255; 3]);
        assert_eq!(hex("#FF8000"), Some([255, 128, 0]));
        assert_eq!(hex("#80FF8000"), Some([255, 128, 0]));
        assert_eq!(hex("nope"), None);
    }
}
