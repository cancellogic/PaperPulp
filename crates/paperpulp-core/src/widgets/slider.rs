//! Tactile linear slider (`Horizontal` or `Vertical`) with spring-settled thumb,
//! live `Var<f32>` binding, and guaranteed same-axis drag & draw projection.

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::Spring;
use crate::piece::{BoundPiece, Event, Fold, Nudge, Piece, Theme, Touch, ValueKeys};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Orientation {
    /// Drag left (0%) -> right (100%) along a horizontal track.
    Horizontal,
    /// Drag bottom (0%) -> top (100%) along a vertical track.
    Vertical,
}

pub struct Slider {
    pub title: String,
    pub value: f32,
    pub visual: Spring,
    pub orientation: Orientation,
    bound: Var<f32>,
    accent: Option<Var<[f32; 3]>>,
    dragging: bool,
    keys: ValueKeys,
}

impl Slider {
    /// Default horizontal slider (drags strictly left/right along its horizontal track).
    pub fn new(title: impl Into<String>, initial: f32) -> Self {
        Self::horizontal(title, initial)
    }

    pub fn horizontal(title: impl Into<String>, initial: f32) -> Self {
        let v = initial.clamp(0.0, 1.0);
        Self {
            title: title.into(),
            value: v,
            visual: Spring::snappy(v),
            orientation: Orientation::Horizontal,
            bound: Var::new(v),
            accent: None,
            dragging: false,
            keys: ValueKeys::default(),
        }
    }

    /// Vertical slider (drags strictly down/up along its vertical track).
    pub fn vertical(title: impl Into<String>, initial: f32) -> Self {
        let mut s = Self::horizontal(title, initial);
        s.orientation = Orientation::Vertical;
        s
    }

    pub fn bound(title: impl Into<String>, var: Var<f32>) -> Self {
        let v = var.get().clamp(0.0, 1.0);
        var.set(v);
        Self {
            title: title.into(),
            value: v,
            visual: Spring::snappy(v),
            orientation: Orientation::Horizontal,
            bound: var,
            accent: None,
            dragging: false,
            keys: ValueKeys::default(),
        }
    }

    pub fn with_orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Optionally tint this slider's track fill & title from a live color `Var<[f32; 3]>`.
    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.accent = Some(color);
        self
    }

    pub fn var(&self) -> Var<f32> {
        self.bound.clone()
    }

    fn sync_from_var(&mut self) {
        let ext = self.bound.get().clamp(0.0, 1.0);
        if (ext - self.value).abs() > 1e-4 {
            self.value = ext;
            self.visual.set_target(ext);
        }
    }

    /// Single source of truth for track start (0.0) and end (1.0) used by BOTH `draw()` and `input()`.
    fn track_endpoints(&self, rect: Rect, fold: Fold) -> (Vec2, Vec2) {
        match self.orientation {
            Orientation::Horizontal => {
                let pad = match fold {
                    Fold::Open => 16.0_f32.min(rect.w * 0.16),
                    _ => 10.0_f32.min(rect.w * 0.14),
                };
                let y = match fold {
                    Fold::Open => rect.y + rect.h * 0.62,
                    _ => rect.bottom() - 14.0_f32.min(rect.h * 0.25),
                };
                (
                    Vec2::new(rect.x + pad, y),
                    Vec2::new((rect.right() - pad).max(rect.x + pad + 1.0), y),
                )
            }
            Orientation::Vertical => {
                let top_pad = match fold {
                    Fold::Open => 34.0_f32.min(rect.h * 0.24),
                    _ => 24.0_f32.min(rect.h * 0.20),
                };
                let bot_pad = match fold {
                    Fold::Open => 28.0_f32.min(rect.h * 0.20),
                    _ => 18.0_f32.min(rect.h * 0.16),
                };
                let cx = rect.center().x;
                let y_bot = (rect.bottom() - bot_pad).max(rect.y + top_pad + 1.0);
                let y_top = rect.y + top_pad;
                (Vec2::new(cx, y_bot), Vec2::new(cx, y_top))
            }
        }
    }

    fn set_from_point(&mut self, p: Vec2, rect: Rect, fold: Fold) -> bool {
        let (a, b) = self.track_endpoints(rect, fold);
        let ab = b.sub(a);
        let len_sq = ab.x * ab.x + ab.y * ab.y;
        let t = if len_sq > 1e-4 {
            let ap = p.sub(a);
            ((ap.x * ab.x + ap.y * ab.y) / len_sq).clamp(0.0, 1.0)
        } else {
            self.value
        };
        let changed = (t - self.value).abs() > 1e-4;
        self.value = t;
        self.bound.set(t);
        self.visual.snap(t);
        changed
    }

    fn active_accent(&self, theme: &Theme) -> [f32; 4] {
        self.accent
            .as_ref()
            .map(|c| {
                let [r, g, b] = c.get();
                [r, g, b, 1.0]
            })
            .unwrap_or(theme.accent)
    }

    // roadmap: a step is a hundredth of the track, a page a tenth; the thumb springs to the new place.
    fn nudge(&mut self, n: Nudge) -> bool {
        let next = match n {
            Nudge::By(k) => self.value + k as f32 * 0.01,
            Nudge::ToMin => 0.0,
            Nudge::ToMax => 1.0,
        }
        .clamp(0.0, 1.0);
        let changed = (next - self.value).abs() > 1e-5;
        self.value = next;
        self.bound.set(next);
        self.visual.set_target(next);
        changed
    }
}

impl BoundPiece for Slider {
    type Value = f32;
    fn var(&self) -> Var<f32> {
        self.bound.clone()
    }
}

impl Piece for Slider {
    fn describe(&self) -> crate::describe::Description {
        let v = self.bound.get();
        crate::describe::Description::new(crate::describe::Role::Slider, self.title.clone())
            .value(format!("{:.0} percent", v * 100.0))
            .numeric(v as f64, 0.0, 1.0, 0.01)
            .steppable()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match (self.orientation, fold) {
            (Orientation::Horizontal, Fold::Open) => Vec2::new(150.0, 74.0),
            (Orientation::Horizontal, Fold::Compact) => Vec2::new(96.0, 44.0),
            (Orientation::Vertical, Fold::Open) => Vec2::new(72.0, 160.0),
            (Orientation::Vertical, Fold::Compact) => Vec2::new(48.0, 110.0),
            (_, Fold::Spine) => Vec2::new(30.0, 30.0),
            (_, Fold::Pip) => Vec2::new(10.0, 10.0),
        }
    }

fn wants_keyboard(&self) -> bool {
        self.keys.engaged
    }

    fn key(&mut self, key: crate::piece::Key, _rect: Rect, fold: Fold) -> Touch {
        if !matches!(fold, Fold::Open | Fold::Compact) {
            return if matches!(key, crate::piece::Key::Enter | crate::piece::Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        self.sync_from_var();
        match self.keys.focus_key(key) {
            Ok(n) => {
                self.nudge(n);
                Touch::CHANGED
            }
            Err(t) => t,
        }
    }

        fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if self.keys.engaged {
            self.sync_from_var();
            match self.keys.engaged_event(ev, rect) {
                Ok(n) => return if self.nudge(n) { Touch::CHANGED } else { Touch::CONSUMED },
                Err(t) if t.consumed => return t,
                Err(_) => {}
            }
        }
        self.sync_from_var();
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                self.dragging = true;
                if fold == Fold::Spine {
                    return Touch::UNFOLD;
                }
                let changed = self.set_from_point(p, rect, fold);
                Touch { consumed: true, changed, unfold: false }
            }
            Event::PointerMove(p) if self.dragging => {
                let changed = self.set_from_point(p, rect, fold);
                Touch { consumed: true, changed, unfold: false }
            }
            Event::PointerUp(_) if self.dragging => {
                self.dragging = false;
                Touch::CONSUMED
            }
            Event::Scroll(p, dy) if rect.contains(p) => {
                let next = (self.value + dy * 0.05).clamp(0.0, 1.0);
                let changed = (next - self.value).abs() > 1e-4;
                self.value = next;
                self.bound.set(next);
                self.visual.set_target(next);
                Touch { consumed: true, changed, unfold: false }
            }
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        if !self.visual.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.sync_from_var();
        self.visual.step(dt);
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        self.active_accent(theme)
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let pct = format!("{:>3.0}%", self.value * 100.0);
        let accent = self.active_accent(theme);

        match fold {
            Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.25, theme.rim);
                match self.orientation {
                    Orientation::Horizontal => {
                        c.text(
                            FontRole::Ui,
                            &self.title,
                            Vec2::new(rect.x + 14.0, rect.y + 18.0),
                            TEXT_LARGE,
                            if self.accent.is_some() { accent } else { theme.ink_muted },
                            Align::Left,
                        );
                        c.text(
                            FontRole::Mono,
                            &pct,
                            Vec2::new(rect.right() - 14.0, rect.y + 18.0),
                            TEXT_NORMAL,
                            accent,
                            Align::Right,
                        );
                    }
                    Orientation::Vertical => {
                        c.text(
                            FontRole::Ui,
                            &self.title,
                            Vec2::new(rect.center().x, rect.y + 16.0),
                            TEXT_LARGE,
                            if self.accent.is_some() { accent } else { theme.ink_muted },
                            Align::Center,
                        );
                        c.text(
                            FontRole::Mono,
                            &pct,
                            Vec2::new(rect.center().x, rect.bottom() - 12.0),
                            TEXT_NORMAL,
                            accent,
                            Align::Center,
                        );
                    }
                }
                let (a, b) = self.track_endpoints(rect, fold);
                let knob = a.lerp(b, self.visual.value);
                c.stroke_line(a, b, 5.0, theme.track);
                c.stroke_line(a, knob, 5.0, accent);
                c.fill_circle(knob, 8.5, theme.ink);
                c.stroke_circle(knob, 8.5, 1.6, theme.desk);
            }
            Fold::Compact => {
                c.fill_rounded_rect(rect, 7.0, theme.sheet);
                c.stroke_rounded_rect(rect, 7.0, 1.0, theme.rim);
                c.text(
                    FontRole::Mono,
                    &pct,
                    Vec2::new(rect.center().x, rect.y + 14.0),
                    TEXT_NORMAL,
                    accent,
                    Align::Center,
                );
                let (a, b) = self.track_endpoints(rect, fold);
                let knob = a.lerp(b, self.visual.value);
                c.stroke_line(a, b, 4.5, theme.track);
                c.stroke_line(a, knob, 4.5, accent);
                c.fill_circle(knob, 6.5, theme.ink);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                let bar = rect.inset(6.0, 6.0);
                if self.orientation == Orientation::Vertical || bar.h >= bar.w {
                    let fill_h = bar.h * self.visual.value;
                    c.fill_rounded_rect(
                        Rect::new(bar.x, bar.bottom() - fill_h, bar.w, fill_h),
                        3.0,
                        accent,
                    );
                } else {
                    let fill_w = bar.w * self.visual.value;
                    c.fill_rounded_rect(Rect::new(bar.x, bar.y, fill_w, bar.h), 3.0, accent);
                }
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), accent);
            }
        }
        if matches!(fold, Fold::Open | Fold::Compact) {
            self.keys.draw(c, rect, theme);
        }
    }
}
