//! Noctorium Overlay: what is playing, the controls and the queue, over a game.
//!
//! A window of its own -- transparent, always on top, and one clicks go through -- so nothing is injected into the
//! game and no graphics API is hooked: it shows over windowed and borderless games, not exclusive fullscreen ones.
//! Noctorium starts it from Settings › Noctorium Overlay with its player page's address in `NOCTORIUM_ADDRESS` and
//! its settings file in `NOCTORIUM_OVERLAY_SETTINGS` (see settings.rs); the overlay plays nothing itself (see
//! remote.rs) and reaches nothing but this computer, its cover included.

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod layer;
mod remote;
mod settings;
#[cfg(target_os = "linux")]
mod x11;

use eframe::egui::{self, Color32, CornerRadius, RichText, Sense, Stroke, Vec2};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use remote::{News, Remote};
use serde_json::{json, Value};
use settings::{Action, Settings, SettingsFile};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::str::FromStr;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Room round the card for its shadow and glow, inside the window.
const PAD: f32 = 14.0;

/// A song as the overlay shows it: its title and its artists.
fn song(wire: &Value) -> Option<(String, String)> {
    let title = wire["title"].as_str()?.to_string();
    let artist = match wire["artistLine"].as_str() {
        Some(line) => line.to_string(),
        None => wire["artists"].as_array().map(|all| all.iter().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
    };
    Some((title, artist))
}

/// The key Noctorium's likes part names a song by, as the web player's likeKey.
fn like_key(track: &Value) -> Option<String> {
    let id = track["id"].as_str()?;
    let prefix = match track["provider"].as_str()? {
        "YOUTUBE_MUSIC" | "YOUTUBE_VIDEO" => "yt",
        "SOUNDCLOUD" => "sc",
        "SPOTIFY" => "spotify",
        "BANDCAMP" => "bc",
        "APPLE_MUSIC" => "am",
        "DEEZER" => "dz",
        "TIDAL" => "td",
        _ => "local",
    };
    Some(format!("{prefix}:{id}"))
}

/// What Noctorium last said that the overlay shows.
#[derive(Default)]
struct Now {
    track: Value,
    song: Option<(String, String)>,
    /// The song's queue key: a new one is a new song, and a new cover.
    key: Option<String>,
    changed: Option<Instant>,
    playing: bool,
    position_ms: i64,
    duration_ms: i64,
    volume: f32,
    /// When the position was said, so it moves on between messages.
    said: Option<Instant>,
    queue: Vec<(String, String)>,
    current: Option<usize>,
    shuffle: bool,
    repeat: String,
    likes: HashSet<String>,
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
                        // queueKey is empty for a song played straight from a page, so the song's own key stands in.
                        let key = ["queueKey", "key"].iter().find_map(|k| data["track"][k].as_str().filter(|s| !s.is_empty())).map(str::to_string);
                        if key != self.key {
                            self.changed = key.as_ref().map(|_| Instant::now());
                            self.key = key;
                        }
                        self.track = data["track"].clone();
                        self.song = song(&data["track"]);
                        self.playing = data["status"] == "playing";
                        self.position_ms = data["positionMs"].as_i64().unwrap_or(0);
                        self.duration_ms = data["durationMs"].as_i64().unwrap_or(0);
                        self.volume = data["volume"].as_f64().unwrap_or(1.0) as f32;
                        self.said = Some(Instant::now());
                    }
                    "queue" => {
                        self.queue = data["tracks"].as_array().map(|all| all.iter().filter_map(song).collect()).unwrap_or_default();
                        self.current = data["currentIndex"].as_i64().and_then(|i| usize::try_from(i).ok()).filter(|&i| i < self.queue.len());
                        self.shuffle = data["shuffle"].as_bool().unwrap_or(false);
                        self.repeat = data["repeat"].as_str().unwrap_or("OFF").to_string();
                    }
                    "likes" => {
                        self.likes = data["keys"].as_array().map(|all| all.iter().filter_map(|k| k.as_str().map(str::to_string)).collect()).unwrap_or_default();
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

    fn liked(&self) -> bool {
        like_key(&self.track).is_some_and(|key| self.likes.contains(&key))
    }

    fn up_next(&self) -> Option<&(String, String)> {
        self.queue.get(self.current? + 1)
    }
}

fn clock(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The playing song's cover from Noctorium's own server (`/api/cover`), so the overlay reaches nothing else.
fn fetch_cover(address: &str, song: &str) -> Option<egui::ColorImage> {
    let page = url::Url::parse(address).ok()?;
    let key = page.query_pairs().find(|(name, _)| name == "key")?.1.into_owned();
    let mut asked = page.join("/api/cover").ok()?;
    asked.query_pairs_mut().append_pair("key", &key).append_pair("song", song);
    let socket = *page.socket_addrs(|| None).ok()?.first()?;
    let mut stream = std::net::TcpStream::connect_timeout(&socket, Duration::from_secs(3)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok()?;
    let path = format!("{}?{}", asked.path(), asked.query()?);
    write!(stream, "GET {path} HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n").ok()?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).ok()?;
    let split = reply.windows(4).position(|w| w == b"\r\n\r\n")?;
    if !reply.starts_with(b"HTTP/1.1 200") && !reply.starts_with(b"HTTP/1.0 200") {
        return None;
    }
    let image = image::load_from_memory(&reply[split + 4..]).ok()?.thumbnail(256, 256).to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw()))
}

/// A screen, in pixels (left, top, width, height): all of it, and the part panels and taskbars leave free.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// The system's own name for it, such as DP-1 or DISPLAY2.
    pub name: String,
    pub main: bool,
    pub whole: [f32; 4],
    pub work: [f32; 4],
}

/// The screens, the main one first.
#[cfg(windows)]
fn screens() -> Vec<Screen> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> i32 {
        // SAFETY: found is the Vec below, for the length of EnumDisplayMonitors.
        let found = unsafe { &mut *(found as *mut Vec<Screen>) };
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info as *mut _ as *mut _) } != 0 {
            let area = |r: RECT| [r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32];
            let name = String::from_utf16_lossy(&info.szDevice);
            let name = name.trim_end_matches('\0').trim_start_matches(r"\\.\").to_string();
            found.push(Screen { name, main: info.monitorInfo.dwFlags & 1 != 0, whole: area(info.monitorInfo.rcMonitor), work: area(info.monitorInfo.rcWork) });
        }
        1
    }
    let mut found: Vec<Screen> = Vec::new();
    // SAFETY: the callback writes only to `found`, which outlives the call.
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut found as *mut _ as LPARAM) };
    found.sort_by_key(|screen| !screen.main);
    found
}

/// Which of the screens is the overlay's: the one of that name, or without a name the one of that number. The main one
/// stands in for a screen that is not there now.
fn chosen<'a>(screens: &'a [Screen], name: &str, index: usize) -> Option<&'a Screen> {
    let found = if name.is_empty() { screens.get(index) } else { screens.iter().find(|screen| screen.name == name) };
    found.or(screens.first())
}

/// The number of the screen with a point on it, in pixels.
fn screen_at(screens: &[Screen], [x, y]: [f32; 2]) -> Option<usize> {
    screens.iter().position(|screen| {
        let [left, top, width, height] = screen.whole;
        x >= left && x < left + width && y >= top && y < top + height
    })
}
/// System typefaces when there are some: egui's own has no bold.
fn fonts(ctx: &egui::Context) {
    let candidates: &[(&str, &[&str])] = &[
        ("regular", &["C:\\Windows\\Fonts\\segoeui.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/System/Library/Fonts/Supplemental/Arial.ttf"]),
        ("bold", &["C:\\Windows\\Fonts\\segoeuib.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/System/Library/Fonts/Supplemental/Arial Bold.ttf"]),
    ];
    let mut definitions = egui::FontDefinitions::default();
    for (name, paths) in candidates {
        let Some(bytes) = paths.iter().find_map(|p| std::fs::read(p).ok()) else { continue };
        definitions.font_data.insert(name.to_string(), Arc::new(egui::FontData::from_owned(bytes)));
        let family = if *name == "regular" { egui::FontFamily::Proportional } else { egui::FontFamily::Name("bold".into()) };
        // egui's own after it, for the symbols on the buttons.
        let fallback = if *name == "bold" { definitions.families[&egui::FontFamily::Proportional].clone() } else { Vec::new() };
        let list = definitions.families.entry(family).or_default();
        list.insert(0, name.to_string());
        list.extend(fallback);
    }
    definitions.families.entry(egui::FontFamily::Name("bold".into())).or_insert_with(|| vec!["Ubuntu-Light".into()]);
    ctx.set_fonts(definitions);
}

/// A song's cover, or that it could not be had.
type Arrived = (String, Option<egui::ColorImage>);

struct Overlay {
    now: Arc<Mutex<Now>>,
    /// None when not opened by Noctorium: then the overlay says only that.
    remote: Option<Remote>,
    address: Option<String>,
    file: SettingsFile,
    settings: Settings,
    /// The controls and the queue, which take clicks; otherwise only now playing, which clicks go through.
    open: bool,
    pressed: Receiver<u32>,
    manager: Option<GlobalHotKeyManager>,
    hotkeys: Vec<(HotKey, Action)>,
    hotkey_problem: Option<String>,
    cover: Option<(String, egui::TextureHandle)>,
    cover_wanted: Option<String>,
    cover_arrived: Arc<Mutex<Option<Arrived>>>,
    /// What was last asked of the window, so it is asked again only when it changes.
    passthrough: Option<(bool, Vec2)>,
    size: Vec2,
    placed: Option<egui::Pos2>,
    /// The window, on Windows: see [`Overlay::show_layered`].
    hwnd: Option<isize>,
    /// Everything Noctorium said, as noctorium-client reads it, for the full-screen layer's panels.
    full: Arc<Mutex<noctorium_client::State>>,
    layer: layer::Layer,
    /// The card's size when last drawn, to place it inside the window while that covers the screen.
    card_size: Vec2,
    screens: Vec<Screen>,
    /// When the screens were last asked for: one can be plugged in while the overlay runs.
    screens_asked: Option<Instant>,
    #[cfg(target_os = "linux")]
    x11: Option<std::rc::Rc<x11::X11>>,
    /// Where in the window it was taken hold of, in pixels, while it is dragged.
    #[cfg(target_os = "linux")]
    held: Option<[f32; 2]>,
}

/// The window's handle, on Windows.
fn hwnd(cc: &eframe::CreationContext) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// The window's own connection to X11, on Linux.
#[cfg(target_os = "linux")]
fn x11(cc: &eframe::CreationContext) -> Option<std::rc::Rc<x11::X11>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let window = match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return None,
    };
    x11::X11::new(window).map(std::rc::Rc::new)
}

impl Overlay {
    /// The screens asked for again every other second, and said to Noctorium when they are others than before.
    fn look_for_screens(&mut self) {
        if self.screens_asked.is_some_and(|asked| asked.elapsed() < Duration::from_secs(2)) {
            return;
        }
        #[cfg(windows)]
        let found = screens();
        #[cfg(target_os = "linux")]
        let found = self.x11.as_ref().map(|x11| x11.screens()).unwrap_or_default();
        // shortcut: no list of screens on a Mac, so the overlay stays on the screen it opened on; ask Core Graphics there when wanted.
        #[cfg(not(any(windows, target_os = "linux")))]
        let found: Vec<Screen> = Vec::new();
        if self.screens_asked.is_none() || found != self.screens {
            let said: Vec<Value> = found.iter().map(|s| json!({ "name": s.name, "main": s.main, "width": s.whole[2] as i32, "height": s.whole[3] as i32 })).collect();
            self.file.save_screens(&json!(said));
            self.screens = found;
            self.placed = None;
        }
        self.screens_asked = Some(Instant::now());
    }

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
        fonts(ctx);
        let now = Arc::new(Mutex::new(Now::default()));
        let full = Arc::new(Mutex::new(noctorium_client::State::default()));
        let address = remote::address(std::env::var("NOCTORIUM_ADDRESS").ok()).ok();
        let remote = address.as_ref().map(|address| {
            let (now, full, ctx) = (now.clone(), full.clone(), ctx.clone());
            Remote::connect(address, move |news| {
                match &news {
                    News::Part(name, data) => full.lock().unwrap().apply(&noctorium_client::News::Part(name.clone(), data.clone())),
                    News::Lost => full.lock().unwrap().apply(&noctorium_client::News::Lost),
                    News::Notice(..) => false,
                };
                now.lock().unwrap().take(news);
                ctx.request_repaint();
            })
        });
        let (tell, pressed) = channel();
        let wake = ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state == HotKeyState::Pressed {
                let _ = tell.send(event.id);
                wake.request_repaint();
            }
        }));
        let file = SettingsFile::new(std::env::var_os("NOCTORIUM_OVERLAY_SETTINGS").map(Into::into));
        let mut overlay = Overlay {
            now,
            remote,
            address,
            file,
            settings: Settings::default(),
            open: false,
            pressed,
            manager: GlobalHotKeyManager::new().ok(),
            hotkeys: Vec::new(),
            hotkey_problem: None,
            cover: None,
            cover_wanted: None,
            cover_arrived: Arc::new(Mutex::new(None)),
            passthrough: None,
            size: Vec2::ZERO,
            placed: None,
            hwnd: hwnd(cc),
            full,
            layer: layer::Layer::default(),
            card_size: Vec2::ZERO,
            screens: Vec::new(),
            screens_asked: None,
            #[cfg(target_os = "linux")]
            x11: x11(cc),
            #[cfg(target_os = "linux")]
            held: None,
        };
        #[cfg(target_os = "linux")]
        {
            overlay.layer.x11 = overlay.x11.clone();
        }
        overlay.look_for_screens();
        let first = overlay.file.changed().unwrap_or_default();
        overlay.apply(ctx, first);
        overlay
    }

    /// New settings: the hotkeys registered again and the writing sized to the overlay's scale.
    fn apply(&mut self, ctx: &egui::Context, settings: Settings) {
        let keys_changed = self.settings.hotkeys() != settings.hotkeys() || self.hotkeys.is_empty();
        self.settings = settings;
        let scale = self.settings.scale as f32 / 100.0;
        let mut style = egui::Style { visuals: egui::Visuals::dark(), ..Default::default() };
        for font in style.text_styles.values_mut() {
            font.size *= scale;
        }
        style.spacing.item_spacing *= scale;
        style.spacing.button_padding *= scale;
        style.spacing.interact_size *= scale;
        ctx.set_style(style);
        if keys_changed {
            self.register();
        }
        self.placed = None;
    }

    fn register(&mut self) {
        let Some(manager) = &self.manager else {
            self.hotkey_problem = Some("Hotkeys are not available here.".into());
            return;
        };
        let old: Vec<HotKey> = self.hotkeys.drain(..).map(|(key, _)| key).collect();
        let _ = manager.unregister_all(&old);
        let mut problems = Vec::new();
        for (action, name) in self.settings.hotkeys() {
            match HotKey::from_str(name) {
                Ok(key) => match manager.register(key) {
                    Ok(()) => self.hotkeys.push((key, action)),
                    Err(_) => problems.push(format!("{name} is taken")),
                },
                Err(_) => problems.push(format!("{name} is not a key")),
            }
        }
        self.hotkey_problem = (!problems.is_empty()).then(|| problems.join(", "));
    }

    fn command(&self, command: Value) {
        if let Some(remote) = &self.remote {
            remote.command(command);
        }
    }

    fn act(&mut self, action: Action) {
        let (volume, track) = {
            let now = self.now.lock().unwrap();
            (now.volume, now.track.clone())
        };
        match action {
            Action::Controls => self.open = !self.open,
            Action::FullScreen => self.layer.toggle(),
            Action::PlayPause => self.command(json!({ "type": "toggle" })),
            Action::Next => self.command(json!({ "type": "next" })),
            Action::Previous => self.command(json!({ "type": "previous" })),
            Action::Like if !track.is_null() => self.command(json!({ "type": "like", "track": track })),
            Action::Like => {}
            Action::VolumeUp => self.command(json!({ "type": "volume", "value": (volume + 0.05).min(1.0) })),
            Action::VolumeDown => self.command(json!({ "type": "volume", "value": (volume - 0.05).max(0.0) })),
        }
    }

    /// The cover for the playing song: asked for once per song, on a thread, and made a texture when it comes.
    fn cover(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        let key = self.now.lock().unwrap().key.clone();
        if let Some((song, Some(image))) = self.cover_arrived.lock().unwrap().take() {
            self.cover = Some((song.clone(), ctx.load_texture(format!("cover-{song}"), image, egui::TextureOptions::LINEAR)));
        }
        if key != self.cover_wanted {
            self.cover_wanted = key.clone();
            if let (Some(song), Some(address)) = (key.clone(), self.address.clone()) {
                let (arrived, wake) = (self.cover_arrived.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let image = fetch_cover(&address, &song);
                    *arrived.lock().unwrap() = Some((song, image));
                    wake.request_repaint();
                });
            }
        }
        self.cover.as_ref().filter(|(song, _)| Some(song) == key.as_ref()).map(|(_, texture)| texture.id())
    }

    fn card(&mut self, ui: &mut egui::Ui, cover: Option<egui::TextureId>, colours: ([u8; 3], [u8; 3], [u8; 3])) {
        let s = self.settings.clone();
        let scale = s.scale as f32 / 100.0;
        let (_, [tr, tg, tb], [ar, ag, ab]) = colours;
        let text = Color32::from_rgb(tr, tg, tb);
        let faint = Color32::from_rgba_unmultiplied(tr, tg, tb, 170);
        let fainter = Color32::from_rgba_unmultiplied(tr, tg, tb, 110);
        let accent = Color32::from_rgb(ar, ag, ab);
        let size = s.font_size as f32 * scale;
        if self.remote.is_none() {
            ui.label(RichText::new(remote::NOT_FROM_NOCTORIUM).color(text).size(size));
            return;
        }
        let at = Instant::now();
        let now = self.now.lock().unwrap();
        let title_font = if s.bold_title { egui::FontId::new(size, egui::FontFamily::Name("bold".into())) } else { egui::FontId::proportional(size) };
        let (title, artist) = now.song.clone().unwrap_or_else(|| ((if now.lost { "Waiting for Noctorium…" } else { "Nothing playing" }).into(), String::new()));
        let liked = now.liked();
        let pill = s.layout == "pill";
        ui.horizontal(|ui| {
            if s.show_cover {
                let side = s.cover_size as f32 * scale * if pill { 0.5 } else { 1.0 };
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
                let radius = CornerRadius::same((6.0 * scale) as u8);
                match cover {
                    Some(texture) => {
                        egui::Image::new((texture, Vec2::splat(side))).corner_radius(radius).paint_at(ui, rect);
                    }
                    None => {
                        ui.painter().rect_filled(rect, radius, accent.gamma_multiply(0.4));
                    }
                }
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let line = if pill && s.show_artist && !artist.is_empty() { format!("{title} — {artist}") } else { title.clone() };
                    ui.add(egui::Label::new(RichText::new(line).font(title_font.clone()).color(text)).truncate());
                    if s.show_like && liked {
                        ui.label(RichText::new("♥").color(accent).size(size));
                    }
                    if s.show_bars && now.playing {
                        bars(ui, accent, size, at);
                    }
                });
                if !pill && s.show_artist && !artist.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&artist).color(faint).size(size * 0.85)).truncate());
                }
                if !pill && now.duration_ms > 0 {
                    let position = now.position(at);
                    if s.show_progress {
                        progress(ui, position as f32 / now.duration_ms as f32, accent, fainter, scale);
                    }
                    if s.show_times {
                        ui.label(RichText::new(format!("{} / {}", clock(position), clock(now.duration_ms))).color(faint).size(size * 0.7));
                    }
                }
                if s.show_up_next {
                    if let Some((next, by)) = now.up_next() {
                        ui.add(egui::Label::new(RichText::new(format!("Up next: {next} — {by}")).color(faint).size(size * 0.75)).truncate());
                    }
                }
                if s.show_notices {
                    if let Some((said, bad, when)) = &now.notice {
                        if at.saturating_duration_since(*when) < Duration::from_secs(4) {
                            let said = RichText::new(said).size(size * 0.75);
                            ui.label(if *bad { said.color(ui.visuals().error_fg_color) } else { said.color(faint) });
                        }
                    }
                }
                if s.moving {
                    ui.label(RichText::new("Drag me where you want me. Switch “Move it” off in Noctorium when done.").color(accent).size(size * 0.7));
                } else if !self.open && s.show_hint && !pill {
                    let hint = self.hotkey_problem.clone().unwrap_or_else(|| if s.hotkey_controls.is_empty() { String::new() } else { format!("{}: controls", settings::key_name(&s.hotkey_controls)) });
                    if !hint.is_empty() {
                        ui.label(RichText::new(hint).color(fainter).size(size * 0.65));
                    }
                }
            });
        });
        if !self.open {
            return;
        }
        let (playing, duration, position, volume) = (now.playing, now.duration_ms, now.position(at), now.volume);
        let (shuffle, repeat) = (now.shuffle, now.repeat.clone());
        let (queue, current, track) = (now.queue.clone(), now.current, now.track.clone());
        drop(now);
        ui.add_space(6.0 * scale);
        ui.horizontal(|ui| {
            let button = |ui: &mut egui::Ui, label: &str, on: bool, what: &str| {
                let shown = RichText::new(label).size(size * 1.1).color(if on { accent } else { text });
                ui.add(egui::Button::new(shown).frame(false)).on_hover_text(what).clicked()
            };
            if button(ui, "🔀", shuffle, "Shuffle") {
                self.command(json!({ "type": "shuffle" }));
            }
            if button(ui, "⏮", false, "Previous") {
                self.command(json!({ "type": "previous" }));
            }
            if button(ui, if playing { "⏸" } else { "▶" }, false, if playing { "Pause" } else { "Play" }) {
                self.command(json!({ "type": "toggle" }));
            }
            if button(ui, "⏭", false, "Next") {
                self.command(json!({ "type": "next" }));
            }
            if button(ui, if repeat == "ONE" { "🔂" } else { "🔁" }, repeat != "OFF", "Repeat") {
                self.command(json!({ "type": "repeat" }));
            }
            if !track.is_null() && button(ui, if liked { "♥" } else { "♡" }, liked, if liked { "Unlike" } else { "Like" }) {
                self.command(json!({ "type": "like", "track": track }));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, "✕", false, "Turn the overlay off") {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        if duration > 0 {
            let mut at = position as f32 / 1000.0;
            let seek = ui.add(egui::Slider::new(&mut at, 0.0..=duration as f32 / 1000.0).show_value(false).text(RichText::new("Seek").color(faint)));
            if seek.drag_stopped() || (seek.changed() && !seek.dragged()) {
                self.command(json!({ "type": "seek", "positionMs": (at * 1000.0) as i64 }));
            }
        }
        let mut level = volume;
        if ui.add(egui::Slider::new(&mut level, 0.0..=1.0).show_value(false).text(RichText::new("Volume").color(faint))).changed() {
            self.command(json!({ "type": "volume", "value": level }));
            self.now.lock().unwrap().volume = level;
        }
        ui.add_space(4.0 * scale);
        ui.label(RichText::new("Queue").font(egui::FontId::new(size * 0.85, egui::FontFamily::Name("bold".into()))).color(text));
        let row = size * 1.6;
        egui::ScrollArea::vertical().max_height(row * s.queue_rows as f32).show(ui, |ui| {
            if queue.is_empty() {
                ui.label(RichText::new("The queue is empty.").color(faint).size(size * 0.8));
            }
            for (index, (title, artist)) in queue.iter().enumerate() {
                let here = current == Some(index);
                let label = RichText::new(format!("{title} — {artist}")).size(size * 0.8).color(if here { accent } else { text });
                if ui.add(egui::Button::selectable(here, label).truncate()).clicked() {
                    self.command(json!({ "type": "jump", "index": index }));
                }
            }
        });
        if !s.hotkey_controls.is_empty() {
            ui.label(RichText::new(format!("{}: back to the game", s.hotkey_controls)).color(fainter).size(size * 0.65));
        }
    }

    /// The overlay's screen in points (left, top, width, height): its work area, or with `whole` all of it.
    fn screen_area(&self, ctx: &egui::Context, whole: bool) -> [f32; 4] {
        let points = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
        match chosen(&self.screens, &self.settings.screen_name, self.settings.screen) {
            Some(screen) => (if whole { screen.whole } else { screen.work }).map(|pixels| pixels / points),
            None => {
                let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(Vec2::new(1920.0, 1080.0));
                [0.0, 0.0, monitor.x, monitor.y]
            }
        }
    }

    fn whole_screen(&self, ctx: &egui::Context) -> [f32; 4] {
        self.screen_area(ctx, true)
    }

    fn work_area(&self, ctx: &egui::Context) -> [f32; 4] {
        self.screen_area(ctx, false)
    }

    /// Where a card of `size` goes, all in points. One dragged onto a screen that is gone goes to a corner instead.
    fn card_place(&self, ctx: &egui::Context, size: Vec2) -> [f32; 2] {
        let points = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
        let middle = [(self.settings.x as f32 + size.x / 2.0) * points, (self.settings.y as f32 + size.y / 2.0) * points];
        let area = self.work_area(ctx);
        if self.settings.corner == "custom" && !self.screens.is_empty() && screen_at(&self.screens, middle).is_none() {
            return settings::place(&Settings { corner: "topLeft".into(), ..self.settings.clone() }, area, [size.x, size.y]);
        }
        settings::place(&self.settings, area, [size.x, size.y])
    }

    /// Dragged by the window system, or on Linux by the overlay: no window manager looks after its window there.
    fn drag(&mut self, card: &egui::Response) {
        #[cfg(target_os = "linux")]
        if let Some(x11) = &self.x11 {
            let (outer, points) = card.ctx.input(|i| (i.viewport().outer_rect, i.viewport().native_pixels_per_point.unwrap_or(1.0)));
            if card.drag_started() {
                self.held = x11.pointer().zip(outer).map(|([x, y], outer)| [x - outer.min.x * points, y - outer.min.y * points]);
            }
            if card.drag_stopped() {
                self.held = None;
            }
            if let Some(([x, y], [dx, dy])) = x11.pointer().zip(self.held) {
                card.ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2((x - dx) / points, (y - dy) / points)));
                card.ctx.request_repaint();
            }
            return;
        }
        if card.drag_started() {
            card.ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    /// The full-screen layer, or the panels pinned over the game, on the overlay's screen (see layer.rs).
    fn full_screen(&mut self, ctx: &egui::Context, cover: Option<egui::TextureId>, colours: ([u8; 3], [u8; 3], [u8; 3]), screen: [f32; 4]) {
        let state = self.full.lock().unwrap().clone();
        let asks = self.layer.draw(ctx, layer::Frame { state: &state, settings: &self.settings, cover, colours, screen });
        for command in asks.commands {
            self.command(command);
        }
        if let Some(pinned) = asks.pinned {
            self.file.save_pinned(&pinned);
            self.settings.pinned = pinned;
        }
    }
    /// The window fitted to the card and put where the settings say, once the card's size is known.
    fn place(&mut self, ctx: &egui::Context, card: Vec2) {
        let size = card + Vec2::splat(PAD * 2.0);
        if (size - self.size).length() > 1.0 {
            self.size = size;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            self.placed = None;
        }
        let [x, y] = self.card_place(ctx, size);
        let wanted = egui::pos2(x - if self.settings.corner == "custom" { 0.0 } else { PAD }, y - if self.settings.corner == "custom" { 0.0 } else { PAD });
        if self.settings.moving {
            // Dragged by the window system: where it ends up is written back, which makes it the overlay's place.
            if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                let pressed = ctx.input(|i| i.pointer.any_down());
                if !pressed && self.placed.is_some_and(|p| (p - outer.min).length() > 2.0) {
                    let points = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
                    let middle = outer.center() * points;
                    let screen = screen_at(&self.screens, [middle.x, middle.y]).map(|index| (index, self.screens[index].name.as_str()));
                    self.file.save_place(outer.min.x.round() as i32, outer.min.y.round() as i32, screen);
                    self.placed = Some(outer.min);
                }
            }
        }
        if self.placed != Some(wanted) && (!self.settings.moving || self.placed.is_none()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(wanted));
            self.placed = Some(wanted);
        }
    }
}

/// A little equaliser, drawn rather than measured, while music plays.
fn bars(ui: &mut egui::Ui, colour: Color32, size: f32, at: Instant) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(size * 1.2, size), Sense::hover());
    let t = at.elapsed().as_secs_f32() + (std::process::id() % 97) as f32 + ui.ctx().input(|i| i.time) as f32;
    let width = rect.width() / 4.0;
    for bar in 0..4 {
        let height = rect.height() * (0.3 + 0.7 * ((t * (3.0 + bar as f32 * 1.3)).sin() * 0.5 + 0.5));
        let left = rect.left() + bar as f32 * width;
        let shape = egui::Rect::from_min_max(egui::pos2(left + 1.0, rect.bottom() - height), egui::pos2(left + width - 1.0, rect.bottom()));
        ui.painter().rect_filled(shape, CornerRadius::same(1), colour);
    }
    ui.ctx().request_repaint_after(Duration::from_millis(60));
}

fn progress(ui: &mut egui::Ui, fraction: f32, fill: Color32, track: Color32, scale: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0 * scale), Sense::hover());
    let radius = CornerRadius::same((2.0 * scale) as u8);
    ui.painter().rect_filled(rect, radius, track);
    let mut done = rect;
    done.set_width(rect.width() * fraction.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, radius, fill);
}

impl eframe::App for Overlay {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(settings) = self.file.changed() {
            self.apply(ctx, settings);
        }
        while let Ok(id) = self.pressed.try_recv() {
            if let Some(&(_, action)) = self.hotkeys.iter().find(|(key, _)| key.id() == id) {
                self.act(action);
            }
        }
        // The full-screen layer, or panels pinned over the game: the window covers the screen (see layer.rs).
        let full = self.remote.is_some() && self.layer.shown(&self.settings);
        let takes_clicks = if full { self.layer.open } else { self.open || self.settings.moving };
        self.look_for_screens();
        #[cfg(target_os = "linux")]
        if let Some(x11) = &self.x11 {
            x11.raise();
        }
        // X11 is told which part of the window takes clicks, so again whenever the window has another size.
        let sized = if cfg!(target_os = "linux") && takes_clicks { ctx.screen_rect().size() } else { Vec2::ZERO };
        if self.passthrough != Some((!takes_clicks, sized)) {
            self.passthrough = Some((!takes_clicks, sized));
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(!takes_clicks));
        }
        self.show_layered();
        let s = self.settings.clone();
        let (playing, since) = {
            let now = self.now.lock().unwrap();
            (now.playing, now.changed.map(|c| c.elapsed()))
        };
        let shown = settings::shows(&s, playing, self.open, since);
        let fade = if s.motion == 0 { 0.0 } else { 0.25 * 100.0 / s.motion as f32 };
        let alpha = ctx.animate_bool_with_time(egui::Id::new("shown"), shown, fade);
        let cover = self.cover(ctx);
        let colours = s.colours();
        let ([br, bg, bb], _, [ar, ag, ab]) = colours;
        let scale = s.scale as f32 / 100.0;
        let mut card = Vec2::ZERO;
        let screen = self.whole_screen(ctx);
        if full {
            self.full_screen(ctx, cover, colours, screen);
        }
        let draw = |ui: &mut egui::Ui, overlay: &mut Overlay, card: &mut Vec2| {
            if alpha <= 0.0 {
                return;
            }
            ui.multiply_opacity(alpha);
            let accent = Color32::from_rgb(ar, ag, ab);
            let radius = (s.corner_radius as f32 * scale).min(255.0);
            let mut frame = egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(br, bg, bb, (s.opacity.min(100) * 255 / 100) as u8))
                .corner_radius(radius)
                .inner_margin(if s.layout == "pill" { egui::Margin::symmetric((14.0 * scale) as i8, (6.0 * scale) as i8) } else { egui::Margin::same((12.0 * scale) as i8) })
                .outer_margin(PAD);
            if s.border_width > 0 {
                frame = frame.stroke(Stroke::new(s.border_width as f32 * scale, accent));
            }
            if s.glow {
                frame = frame.shadow(egui::Shadow { offset: [0, 0], blur: 14, spread: 1, color: accent.gamma_multiply(0.8) });
            } else if s.shadow {
                frame = frame.shadow(egui::Shadow { offset: [0, 3], blur: 12, spread: 0, color: Color32::from_black_alpha(if s.opacity == 0 { 90 } else { 130 }) });
            }
            let shown = frame.show(ui, |ui| {
                ui.set_width(s.width as f32 * scale);
                overlay.card(ui, cover, colours);
            });
            *card = shown.response.rect.size() - Vec2::splat(PAD * 2.0);
            if s.moving && !full {
                overlay.drag(&shown.response.interact(Sense::drag()));
            }
        };
        if full {
            // The card where it always is, inside the window that now covers its screen.
            let size = self.card_size + Vec2::splat(PAD * 2.0);
            let [x, y] = self.card_place(ctx, size);
            let inset = if s.corner == "custom" { 0.0 } else { PAD };
            let at = egui::pos2(x - inset - screen[0], y - inset - screen[1]);
            // Under the open layer its Now playing panel stands for it.
            if !self.layer.open {
                egui::Area::new(egui::Id::new("card")).fixed_pos(at).order(egui::Order::Foreground).show(ctx, |ui| draw(ui, self, &mut card));
            }
            if card != Vec2::ZERO {
                self.card_size = card;
            }
            // A pixel short of the screen: a GL window that covers it exactly is flipped full screen by the driver,
            // which shows its first frame and no later one.
            let (origin, whole) = (egui::pos2(screen[0], screen[1]), Vec2::new(screen[2], screen[3] - 1.0));
            if self.placed != Some(origin) || (self.size - whole).length() > 1.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(origin));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(whole));
                self.placed = Some(origin);
                self.size = whole;
            }
        } else {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| draw(ui, self, &mut card));
            if card != Vec2::ZERO {
                self.card_size = card;
                self.place(ctx, card);
            }
        }
        // Often enough for the time, the show modes and the settings file to be followed.
        ctx.request_repaint_after(Duration::from_millis(if playing && shown { 250 } else { 500 }));
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Noctorium Overlay")
            .with_position([24.0, 24.0])
            .with_inner_size([380.0, 160.0])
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
        let track = json!({ "title": "Song", "artistLine": "Someone", "artists": [], "queueKey": "q1", "provider": "YOUTUBE_MUSIC", "id": "abc" });
        now.take(part("playback", json!({ "status": "playing", "track": track, "positionMs": 1000, "durationMs": 5000, "volume": 0.5 })));
        now.take(part("queue", json!({ "tracks": [track, { "title": "Other", "artists": [{ "name": "A" }, { "name": "B" }] }], "currentIndex": 0, "shuffle": true, "repeat": "ALL" })));
        assert_eq!(now.song, Some(("Song".into(), "Someone".into())));
        assert!(now.playing);
        assert_eq!(now.volume, 0.5);
        assert_eq!(now.up_next(), Some(&("Other".into(), "A, B".into())));
        assert!(now.shuffle);
        assert!(!now.liked());
        now.take(part("likes", json!({ "keys": ["yt:abc"] })));
        assert!(now.liked());
        now.take(part("queue", json!({ "tracks": [], "currentIndex": 3 })));
        assert_eq!(now.current, None);
    }

    #[test]
    fn a_new_song_is_noticed_once() {
        let mut now = Now::default();
        let playing = |key: &str| part("playback", json!({ "status": "playing", "track": { "title": "T", "queueKey": key } }));
        now.take(playing("a"));
        let first = now.changed.unwrap();
        now.take(playing("a"));
        assert_eq!(now.changed, Some(first));
        now.take(playing("b"));
        assert_ne!(now.changed, Some(first));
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

    #[test]
    fn the_chosen_screen_is_found_and_the_main_one_stands_in() {
        let screen = |name: &str, main, left| Screen { name: name.into(), main, whole: [left, 0.0, 1920.0, 1080.0], work: [left, 0.0, 1920.0, 1040.0] };
        let two = [screen("DP-1", true, 1920.0), screen("HDMI-1", false, 0.0)];
        let name = |name: &str, index| chosen(&two, name, index).map(|s| s.name.as_str());
        assert_eq!(name("", 0), Some("DP-1"));
        assert_eq!(name("", 1), Some("HDMI-1"));
        assert_eq!(name("HDMI-1", 0), Some("HDMI-1"));
        assert_eq!(name("gone", 1), Some("DP-1"));
        assert_eq!(chosen(&[], "DP-1", 0), None);
        assert_eq!((screen_at(&two, [10.0, 10.0]), screen_at(&two, [1920.0, 0.0]), screen_at(&two, [-1.0, 0.0])), (Some(1), Some(0), None));
    }

    #[test]
    fn hotkeys_are_read_as_noctorium_writes_them() {
        assert!(HotKey::from_str("alt+shift+KeyN").is_ok());
        assert!(HotKey::from_str("ctrl+alt+Space").is_ok());
        assert!(HotKey::from_str("nonsense key").is_err());
    }
}
