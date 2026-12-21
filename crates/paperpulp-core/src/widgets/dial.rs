//! Analogue stepped rotary dial with magnetic detents, live `Var<usize>` binding, and 4-tier folding.

use std::f32::consts::{FRAC_PI_2, PI};

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::Detent;
use crate::piece::{BoundPiece, Event, Fold, Nudge, Piece, Theme, Touch, ValueKeys};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

/// Tactile stepped rotary dial spanning a 270-degree analogue arc.
pub struct Dial {
    pub title: String,
    pub detent: Detent,
    bound: Var<usize>,
    dragging: bool,
    drag_start_y: f32,
    drag_start_norm: f32,
    keys: ValueKeys,
}

impl Dial {
    pub fn new(title: impl Into<String>, steps: usize, initial: usize) -> Self {
        let detent = Detent::new(steps, initial);
        let bound = Var::new(detent.index);
        Self {
            title: title.into(),
            detent,
            bound,
            dragging: false,
            drag_start_y: 0.0,
            drag_start_norm: 0.0,
            keys: ValueKeys::default(),
        }
    }

    pub fn bound(title: impl Into<String>, steps: usize, var: Var<usize>) -> Self {
        let detent = Detent::new(steps, var.get());
        var.set(detent.index);
        Self {
            title: title.into(),
            detent,
            bound: var,
            dragging: false,
            drag_start_y: 0.0,
            drag_start_norm: 0.0,
            keys: ValueKeys::default(),
        }
    }

    pub fn var(&self) -> Var<usize> {
        self.bound.clone()
    }

    #[inline]
    pub fn index(&self) -> usize {
        self.detent.index
    }

    #[inline]
    pub fn norm(&self) -> f32 {
        self.detent.norm()
    }

    fn sync_from_var(&mut self) {
        let ext = self.bound.get().min(self.detent.steps - 1);
        if ext != self.detent.index {
            self.detent.set_index(ext);
        }
    }

    fn angle_of(norm: f32) -> f32 {
        let start = FRAC_PI_2 + PI * 0.25;
        let sweep = PI * 1.5;
        start + norm.clamp(0.0, 1.0) * sweep
    }

    // roadmap: a step is one detent, a page ten (clamped to the ends); the detent animates the turn.
    fn nudge(&mut self, n: Nudge) -> bool {
        let last = self.detent.steps.saturating_sub(1) as i64;
        let next = match n {
            Nudge::By(k) => (self.detent.index as i64 + k as i64).clamp(0, last),
            Nudge::ToMin => 0,
            Nudge::ToMax => last,
        } as usize;
        let changed = self.detent.set_index(next);
        self.bound.set(self.detent.index);
        changed
    }
}

impl BoundPiece for Dial {
    type Value = usize;
    fn var(&self) -> Var<usize> {
        self.bound.clone()
    }
}

impl Piece for Dial {
    fn wordiness(&self) -> f32 {
        0.4 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        let i = self.bound.get();
        let last = self.detent.steps.saturating_sub(1);
        crate::describe::Description::new(crate::describe::Role::Slider, self.title.clone())
            .value(format!("position {} of {}", i + 1, last + 1))
            .numeric(i as f64, 0.0, last as f64, 1.0)
            .steppable()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(140.0, 148.0),
            Fold::Compact => Vec2::new(96.0, 56.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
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
        let touch = match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if fold == Fold::Spine {
                    self.dragging = true;
                    self.drag_start_y = p.y;
                    self.drag_start_norm = self.detent.norm();
                    return Touch { consumed: true, changed: false, unfold: true };
                }
                self.dragging = true;
                self.drag_start_y = p.y;
                self.drag_start_norm = self.detent.norm();
                if fold == Fold::Open {
                    let c = Vec2::new(rect.center().x, rect.y + rect.h * 0.52);
                    let v = p.sub(c);
                    if v.len() > 8.0 {
                        let a = v.y.atan2(v.x).rem_euclid(std::f32::consts::TAU);
                        let rel = (a - (FRAC_PI_2 + PI * 0.25)).rem_euclid(std::f32::consts::TAU);
                        if rel <= PI * 1.55 {
                            let t = (rel / (PI * 1.5)).clamp(0.0, 1.0);
                            let changed = self.detent.drag_norm(t);
                            self.drag_start_norm = t;
                            self.bound.set(self.detent.index);
                            return Touch { consumed: true, changed, unfold: false };
                        }
                    }
                }
                Touch::CONSUMED
            }
            Event::PointerMove(p) if self.dragging => {
                let delta = (self.drag_start_y - p.y) / 110.0;
                let changed = self.detent.drag_norm(self.drag_start_norm + delta);
                Touch { consumed: true, changed, unfold: false }
            }
            Event::PointerUp(_) if self.dragging => {
                self.dragging = false;
                self.detent.visual.set_target(self.detent.norm());
                Touch::CONSUMED
            }
            Event::Scroll(p, dy) if rect.contains(p) => {
                let cur = self.detent.index as isize;
                let next = (cur + if dy > 0.0 { 1 } else { -1 })
                    .clamp(0, (self.detent.steps - 1) as isize) as usize;
                let changed = self.detent.set_index(next);
                Touch { consumed: true, changed, unfold: false }
            }
            _ => Touch::NONE,
        };
        if touch.changed {
            self.bound.set(self.detent.index);
        }
        touch
    }

    fn next_frame_in(&self) -> f32 {
        if !self.detent.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.sync_from_var();
        self.detent.step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let readout = format!("{}/{}", self.detent.index + 1, self.detent.steps);
        match fold {
            Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.25, theme.rim);

                c.text(
                    FontRole::Ui,
                    &self.title,
                    Vec2::new(rect.center().x, rect.y + 15.0),
                    TEXT_LARGE,
                    theme.ink_muted,
                    Align::Center,
                );

                let center = Vec2::new(rect.center().x, rect.y + rect.h * 0.54);
                let r = (rect.w.min(rect.h - 46.0) * 0.38).max(16.0);

                c.fill_circle(center, r + 5.0, theme.track);
                c.stroke_circle(center, r + 5.0, 1.5, theme.brass);

                for i in 0..self.detent.steps {
                    let t = i as f32 / (self.detent.steps - 1) as f32;
                    let ang = Self::angle_of(t);
                    let dir = Vec2::new(ang.cos(), ang.sin());
                    let inner = center.add(dir.scale(r + 7.5));
                    let outer = center.add(dir.scale(r + 12.5));
                    let col = if i == self.detent.index { theme.accent } else { theme.rim };
                    c.stroke_line(inner, outer, if i == self.detent.index { 2.4 } else { 1.3 }, col);
                }

                c.fill_circle(center, r, theme.spine);
                c.stroke_circle(center, r, 1.5, if self.dragging { theme.accent } else { theme.rim });

                if self.detent.click.level > 0.01 {
                    let mut halo = theme.accent;
                    halo[3] = self.detent.click.level * 0.65;
                    c.stroke_circle(center, r + 3.0 + (1.0 - self.detent.click.level) * 5.0, 2.0, halo);
                }

                let ang = Self::angle_of(self.detent.visual.value);
                let tip = center.add(Vec2::new(ang.cos(), ang.sin()).scale(r * 0.78));
                c.stroke_line(center, tip, 2.8, theme.accent);
                c.fill_circle(center, 3.2, theme.brass);

                c.text(
                    FontRole::Mono,
                    &readout,
                    Vec2::new(rect.center().x, rect.bottom() - 13.0),
                    TEXT_NORMAL,
                    theme.ink,
                    Align::Center,
                );
            }
            Fold::Compact => {
                c.fill_rounded_rect(rect, 7.0, theme.sheet);
                c.stroke_rounded_rect(rect, 7.0, 1.0, theme.rim);
                let r = (rect.h * 0.34).clamp(10.0, 18.0);
                let center = Vec2::new(rect.x + r + 10.0, rect.center().y);
                c.fill_circle(center, r, theme.track);
                c.stroke_circle(center, r, 1.25, theme.brass);
                let ang = Self::angle_of(self.detent.visual.value);
                let tip = center.add(Vec2::new(ang.cos(), ang.sin()).scale(r * 0.78));
                c.stroke_line(center, tip, 2.2, theme.accent);
                c.text(
                    FontRole::Ui,
                    &self.title,
                    Vec2::new(center.x + r + 8.0, rect.center().y - 7.0),
                    TEXT_LARGE,
                    theme.ink_muted,
                    Align::Left,
                );
                c.text(
                    FontRole::Mono,
                    &readout,
                    Vec2::new(center.x + r + 8.0, rect.center().y + 8.0),
                    TEXT_NORMAL,
                    theme.ink,
                    Align::Left,
                );
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                let r = (rect.min_dim() * 0.34).max(5.0);
                let center = rect.center();
                c.stroke_circle(center, r, 1.4, theme.brass);
                let ang = Self::angle_of(self.detent.visual.value);
                let tip = center.add(Vec2::new(ang.cos(), ang.sin()).scale(r * 0.85));
                c.stroke_line(center, tip, 2.0, theme.accent);
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), theme.brass);
            }
        }
        if matches!(fold, Fold::Open | Fold::Compact) {
            self.keys.draw(c, rect, theme);
        }
    }
}
