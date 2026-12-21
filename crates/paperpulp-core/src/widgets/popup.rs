//! Non-overlapping-first paper popup notice (`Popup::text("welcome to pulp...")`).

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::Spring;
use crate::piece::{Event, Key, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::TEXT_NORMAL;

pub struct Popup {
    pub message: String,
    pub ok_label: String,
    pub dismissed: bool,
    pub slide: Spring,
    closed: Var<bool>,
}

/// The app's end of a popup notice: retire it when its request has been met, or check whether the user closed it.
#[derive(Clone)]
pub struct PopupHandle {
    closed: Var<bool>,
}

impl PopupHandle {
    /// Take the notice down (it's gone from the next frame on).
    pub fn dismiss(&self) {
        self.closed.set(true);
    }

    /// Closed by the user (OK, Enter, Esc) or by `dismiss`.
    pub fn is_dismissed(&self) -> bool {
        self.closed.get()
    }
}

impl Popup {
    pub fn text(message: impl Into<String>) -> Self {
        let mut slide = Spring::snappy(0.0);
        slide.set_target(1.0);
        Self {
            message: message.into(),
            ok_label: "OK".to_string(),
            dismissed: false,
            slide,
            closed: Var::new(false),
        }
    }

    /// The app's handle to this notice (`Desk::popup` returns one too).
    pub fn handle(&self) -> PopupHandle {
        PopupHandle { closed: self.closed.clone() }
    }

    pub fn ok_rect(card: Rect) -> Rect {
        let w = (card.h * 1.45).clamp(48.0, 110.0).min(card.w * 0.35).max(28.0);
        let h = (card.h - 12.0).clamp(16.0, 56.0);
        Rect::new(card.right() - w - 10.0, card.center().y - h * 0.5, w, h)
    }

    pub fn input(&mut self, ev: &Event, card: Rect) -> Touch {
        if self.dismissed {
            return Touch::NONE;
        }
        match *ev {
            Event::PointerDown(p) if card.contains(p) => {
                // Clicking OK (or anywhere on a compact banner) closes immediately next frame.
                if Self::ok_rect(card).contains(p) || card.h <= 44.0 {
                    self.dismissed = true;
                }
                Touch::CHANGED
            }
            Event::Key(Key::Enter | Key::Escape | Key::Space) => {
                self.dismissed = true;
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    pub fn step(&mut self, dt: f32) {
        self.slide.step(dt);
    }

    pub fn draw(&self, c: &mut dyn Canvas, card: Rect, theme: &Theme) {
        if self.dismissed || card.w < 12.0 || card.h < 10.0 {
            return;
        }
        let offset_y = (1.0 - self.slide.value) * -14.0;
        let r = Rect::new(card.x, card.y + offset_y, card.w, card.h);

        c.fill_rounded_rect(r, 8.0, theme.pocket);
        c.stroke_rounded_rect(r, 8.0, 1.5, theme.accent);

        if r.h < 22.0 {
            // Extreme scrunch fallback: accent notification bar.
            c.fill_circle(Vec2::new(r.x + 8.0, r.center().y), (r.h * 0.35).max(2.0), theme.accent);
            return;
        }

        let ok = Self::ok_rect(r);
        let text_area = Rect::new(r.x + 12.0, r.y, (ok.x - r.x - 18.0).max(0.0), r.h);

        c.push_clip(text_area);
        c.text(
            FontRole::Ui,
            &self.message,
            Vec2::new(text_area.x, text_area.center().y),
            TEXT_NORMAL,
            theme.ink,
            Align::Left,
        );
        c.pop_clip();

        c.fill_rounded_rect(ok, 6.0, theme.accent);
        c.text(FontRole::Ui, &self.ok_label, ok.center(), TEXT_NORMAL, theme.desk, Align::Center);
    }
}
