//! What the overlay asks of X11 itself, on Linux (on Wayland too, through XWayland).
//!
//! Its window is one the window manager leaves alone, as menus and tooltips are: never in the taskbar, exactly where it
//! is put, on whichever screen, and over full-screen games, which cover windows that are only "always on top". What a
//! window manager would have done for it is done here: staying in front, and giving and taking the keyboard.

use crate::Screen;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, InputFocus, StackMode};
use x11rb::rust_connection::RustConnection;

pub struct X11 {
    connection: RustConnection,
    root: u32,
    window: u32,
}

impl X11 {
    /// Before the window is first shown: a window manager looks at a window only then.
    pub fn new(window: u32) -> Option<X11> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots[screen].root;
        connection.change_window_attributes(window, &ChangeWindowAttributesAux::new().override_redirect(1)).ok()?.check().ok()?;
        Some(X11 { connection, root, window })
    }

    /// The screens as the desktop has them set up, the main one first.
    pub fn screens(&self) -> Vec<Screen> {
        self.ask_screens().unwrap_or_default()
    }

    fn ask_screens(&self) -> Option<Vec<Screen>> {
        let monitors = self.connection.randr_get_monitors(self.root, true).ok()?.reply().ok()?.monitors;
        let work = self.work_area();
        let mut found: Vec<Screen> = monitors
            .iter()
            .map(|m| {
                let whole = [m.x as f32, m.y as f32, m.width as f32, m.height as f32];
                let name = self.connection.get_atom_name(m.name).ok().and_then(|asked| asked.reply().ok());
                Screen { name: name.map(|n| String::from_utf8_lossy(&n.name).into_owned()).unwrap_or_default(), main: m.primary, whole, work: work.map_or(whole, |work| within(whole, work)) }
            })
            .collect();
        found.sort_by_key(|screen| !screen.main);
        Some(found)
    }

    /// The desktop without its panels. One rectangle round every screen, so a panel between two screens is not in it.
    fn work_area(&self) -> Option<[f32; 4]> {
        let name = self.connection.intern_atom(true, b"_NET_WORKAREA").ok()?.reply().ok()?.atom;
        let area = self.connection.get_property(false, self.root, name, AtomEnum::CARDINAL, 0, 4).ok()?.reply().ok()?;
        let all: Vec<f32> = area.value32()?.map(|v| v as f32).collect();
        all.try_into().ok()
    }

    /// In front of everything, a game that has just gone full screen included.
    pub fn raise(&self) {
        let _ = self.connection.configure_window(self.window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = self.connection.flush();
    }

    /// The window with the keyboard now.
    pub fn focused(&self) -> Option<u32> {
        // 0 and 1 are "none" and "wherever the pointer is", which are no windows.
        self.connection.get_input_focus().ok()?.reply().ok().map(|reply| reply.focus).filter(|&window| window > 1 && window != self.window)
    }

    pub fn focus(&self, window: Option<u32>) {
        let _ = self.connection.set_input_focus(InputFocus::PARENT, window.unwrap_or(self.window), x11rb::CURRENT_TIME);
        let _ = self.connection.flush();
    }

    /// Where the pointer is, over all the screens.
    pub fn pointer(&self) -> Option<[f32; 2]> {
        let at = self.connection.query_pointer(self.root).ok()?.reply().ok()?;
        Some([at.root_x as f32, at.root_y as f32])
    }
}

/// The part of a screen inside the work area, or all of it when they do not meet.
fn within(screen: [f32; 4], work: [f32; 4]) -> [f32; 4] {
    let (left, top) = (screen[0].max(work[0]), screen[1].max(work[1]));
    let (right, bottom) = ((screen[0] + screen[2]).min(work[0] + work[2]), (screen[1] + screen[3]).min(work[1] + work[3]));
    if right > left && bottom > top { [left, top, right - left, bottom - top] } else { screen }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_is_kept_off_only_on_its_own_side() {
        // Two screens side by side with a 40 pixel panel along the bottom.
        let work = [0.0, 0.0, 3200.0, 1040.0];
        assert_eq!(within([0.0, 0.0, 1920.0, 1080.0], work), [0.0, 0.0, 1920.0, 1040.0]);
        assert_eq!(within([1920.0, 0.0, 1280.0, 720.0], work), [1920.0, 0.0, 1280.0, 720.0]);
        assert_eq!(within([5000.0, 0.0, 100.0, 100.0], work), [5000.0, 0.0, 100.0, 100.0]);
    }
}