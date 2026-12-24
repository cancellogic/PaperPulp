//! PaperPulp: a GUI of paper and triangles.
//!
//! This crate is the front door: everything in [`paperpulp_core`] at its root (the desk, pieces, bubbles, the
//! stage, colour, text), plus the desktop host from `paperpulp-desktop` (`DesktopApp`, `show`, the system voice).
//! Most apps need only:
//!
//! ```no_run
//! use paperpulp::prelude::*;
//!
//! let mut desk = Desk::new();
//! desk.add(ToggleSwitch::new("Power", true));
//! paperpulp::show("Hello", desk);
//! ```
//!
//! Embedding PaperPulp in a renderer of your own instead? Depend on `paperpulp-core` (and `paperpulp-wgpu` for the
//! ready-made wgpu renderer) directly; this crate brings winit and the desktop host with it.

pub use paperpulp_core::*;
pub use paperpulp_desktop::{add_system_fallback_fonts, show, voice, DesktopApp, HostEvent, SYSTEM_FALLBACK_FONTS};

/// Everyday imports in one line: the core's prelude plus `DesktopApp` and `show`.
pub mod prelude {
    pub use paperpulp_desktop::prelude::*;
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_front_door_reaches_both_halves() {
        use crate::prelude::*;
        let mut desk = Desk::new();
        desk.add(ToggleSwitch::new("Power", true));
        let _ = desk.frame(Vec2::new(320.0, 200.0), 1.0 / 60.0, &[]);
        // The desktop host is here too (not run: no window in tests).
        let _app: fn(&str, Desk) -> crate::DesktopApp = |t, d| DesktopApp::new(t, d);
        let _stage = crate::Stage::new("Stage");
    }
}
