//! Tactile physical-position keycap deck (generalized from `tinsel::pulp::keybox`).
//! Supports press flash, toggle lit state, refused shake impulse, and 4-tier paper folding.

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::Impulse;
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

#[derive(Clone, Debug)]
pub struct KeyCap {
    pub id: &'static str,
    pub legend: String,
    pub key: Option<char>,
    pub toggle: bool,
    pub lit: bool,
    pub flash: Impulse,
    pub shake: Impulse,
    pressed_this_frame: bool,
}

impl KeyCap {
    pub fn action(id: &'static str, legend: impl Into<String>, key: Option<char>) -> Self {
        Self {
            id,
            legend: legend.into(),
            key,
            toggle: false,
            lit: false,
            flash: Impulse::new(7.5),
            shake: Impulse::new(10.0),
            pressed_this_frame: false,
        }
    }

    pub fn toggle(id: &'static str, legend: impl Into<String>, key: Option<char>, lit: bool) -> Self {
        let mut c = Self::action(id, legend, key);
        c.toggle = true;
        c.lit = lit;
        c
    }

    pub fn refuse(&mut self) {
        self.shake.trigger();
    }
}

/// A grid of tactile hardware-style keycaps with unified pointer + keyboard activation.
pub struct KeyDeck {
    pub title: String,
    pub cols: usize,
    pub caps: Vec<KeyCap>,
    last_pressed: Option<usize>,
}

impl KeyDeck {
    pub fn new(title: impl Into<String>, cols: usize, caps: Vec<KeyCap>) -> Self {
        Self { title: title.into(), cols: cols.max(1), caps, last_pressed: None }
    }

    /// Returns the index of the cap pressed on the most recent frame (if any).
    pub fn take_pressed(&mut self) -> Option<usize> {
        let out = self.last_pressed.take();
        for c in &mut self.caps {
            c.pressed_this_frame = false;
        }
        out
    }

    fn cap_rects(&self, rect: Rect, fold: Fold) -> Vec<Rect> {
        let n = self.caps.len();
        if n == 0 {
            return Vec::new();
        }
        let inner = match fold {
            Fold::Open => Rect::new(rect.x + 10.0, rect.y + 26.0, (rect.w - 20.0).max(1.0), (rect.h - 36.0).max(1.0)),
            _ => rect.inset(5.0, 5.0),
        };
        let cols = self.cols.min(n).max(1);
        let rows = n.div_ceil(cols).max(1);
        let gap = if fold == Fold::Open { 6.0 } else { 3.0 };
        let cw = ((inner.w - gap * (cols - 1) as f32) / cols as f32).max(4.0);
        let ch = ((inner.h - gap * (rows - 1) as f32) / rows as f32).max(4.0);

        (0..n)
            .map(|i| {
                let col = i % cols;
                let row = i / cols;
                Rect::new(
                    inner.x + col as f32 * (cw + gap),
                    inner.y + row as f32 * (ch + gap),
                    cw,
                    ch,
                )
            })
            .collect()
    }

    fn trigger_cap(&mut self, i: usize) -> Touch {
        let cap = &mut self.caps[i];
        cap.flash.trigger();
        if cap.toggle {
            cap.lit = !cap.lit;
        }
        cap.pressed_this_frame = true;
        self.last_pressed = Some(i);
        Touch::CHANGED
    }
}

impl Piece for KeyDeck {
    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(190.0, 120.0),
            Fold::Compact => Vec2::new(110.0, 56.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if fold == Fold::Spine {
                    return Touch::UNFOLD;
                }
                let rects = self.cap_rects(rect, fold);
                for (i, r) in rects.into_iter().enumerate() {
                    if r.contains(p) {
                        return self.trigger_cap(i);
                    }
                }
                Touch::CONSUMED
            }
            Event::Key(Key::Char(ch)) => {
                let low = ch.to_ascii_lowercase();
                if let Some(i) = self.caps.iter().position(|c| c.key.map(|k| k.to_ascii_lowercase()) == Some(low)) {
                    return self.trigger_cap(i);
                }
                Touch::NONE
            }
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        if self.caps.iter().any(|c| !c.flash.is_settled() || !c.shake.is_settled()) { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        for cap in &mut self.caps {
            cap.flash.step(dt);
            cap.shake.step(dt);
        }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        match fold {
            Fold::Open | Fold::Compact => {
                let r = if fold == Fold::Open { theme.radius } else { 7.0 };
                c.fill_rounded_rect(rect, r, theme.sheet);
                c.stroke_rounded_rect(rect, r, 1.2, theme.rim);

                if fold == Fold::Open {
                    c.text(
                        FontRole::Ui,
                        &self.title,
                        Vec2::new(rect.x + 12.0, rect.y + 14.0),
                        TEXT_LARGE,
                        theme.ink_muted,
                        Align::Left,
                    );
                }

                let rects = self.cap_rects(rect, fold);
                for (cap, cr) in self.caps.iter().zip(rects) {
                    let shake_x = if cap.shake.level > 0.01 {
                        (cap.shake.level * 28.0).sin() * cap.shake.level * 5.0
                    } else {
                        0.0
                    };
                    let cr = Rect::new(cr.x + shake_x, cr.y, cr.w, cr.h);

                    let mut bg = theme.spine;
                    if cap.flash.level > 0.0 {
                        let k = cap.flash.level * 0.5;
                        for ch in 0..3 {
                            bg[ch] = bg[ch] + (theme.accent[ch] - bg[ch]) * k;
                        }
                    }
                    let border = if cap.shake.level > 0.05 {
                        [0.92, 0.25, 0.22, 1.0]
                    } else if cap.lit {
                        theme.accent
                    } else {
                        theme.rim
                    };

                    c.fill_rounded_rect(cr, 6.0, bg);
                    c.stroke_rounded_rect(cr, 6.0, if cap.lit { 2.0 } else { 1.1 }, border);

                    if cr.w >= 24.0 && cr.h >= 18.0 {
                        c.text(
                            FontRole::Mono,
                            &cap.legend,
                            cr.center(),
                            TEXT_NORMAL,
                            if cap.lit { theme.accent } else { theme.ink },
                            Align::Center,
                        );
                    }
                }
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                // Show tiny live grid of lit/unlit cap dots on the folded spine.
                let lit_count = self.caps.iter().filter(|c| c.lit).count();
                let col = if lit_count > 0 { theme.accent } else { theme.ink_muted };
                c.fill_circle(rect.center(), (rect.min_dim() * 0.28).max(4.0), col);
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), theme.ink_muted);
            }
        }
    }
}
