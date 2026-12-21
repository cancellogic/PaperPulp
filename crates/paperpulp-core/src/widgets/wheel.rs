//! Perceptual OKLCH colour wheel with live `Var<[f32; 3]>` binding and 4-tier folding.

use std::f32::consts::TAU;

use crate::canvas::{Canvas, Vertex};
use crate::geom::{Rect, Vec2};
use crate::oklch::{self, Lch};
use crate::piece::{BoundPiece, Event, Fold, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::TEXT_LARGE;

/// Fixed wheel orientation (65°, matching Tinsel's `SPIN`) so hue muscle memory stays constant.
pub const WHEEL_SPIN: f32 = 65.0 * std::f32::consts::PI / 180.0;
const RIM_STEPS: usize = 64;

pub struct ColorWheel {
    pub title: String,
    pub color: Lch,
    bound: Var<[f32; 3]>,
    rim_cache: Vec<Lch>,
    dragging: bool,
}

impl ColorWheel {
    pub fn new(title: impl Into<String>, initial_rgb: [f32; 3]) -> Self {
        let color = Lch::of(initial_rgb).into_gamut();
        Self {
            title: title.into(),
            color,
            bound: Var::new(color.rgb()),
            rim_cache: oklch::rim(RIM_STEPS),
            dragging: false,
        }
    }

    pub fn bound(title: impl Into<String>, var: Var<[f32; 3]>) -> Self {
        let color = Lch::of(var.get()).into_gamut();
        var.set(color.rgb());
        Self {
            title: title.into(),
            color,
            bound: var,
            rim_cache: oklch::rim(RIM_STEPS),
            dragging: false,
        }
    }

    pub fn var(&self) -> Var<[f32; 3]> {
        self.bound.clone()
    }

    pub fn rgb(&self) -> [f32; 3] {
        self.color.rgb()
    }

    fn sync_from_var(&mut self) {
        let ext = self.bound.get();
        let cur = self.color.rgb();
        if (ext[0] - cur[0]).abs() > 1e-3 || (ext[1] - cur[1]).abs() > 1e-3 || (ext[2] - cur[2]).abs() > 1e-3 {
            self.color = Lch::of(ext).into_gamut();
        }
    }

    fn wheel_geometry(rect: Rect) -> (Vec2, f32) {
        let center = Vec2::new(rect.center().x, rect.y + rect.h * 0.54);
        let r = ((rect.w.min(rect.h - 42.0)) * 0.42).max(16.0);
        (center, r)
    }

    fn pick_wheel(&mut self, p: Vec2, center: Vec2, r: f32) -> bool {
        let v = p.sub(center);
        let dist = (v.len() / r.max(1.0)).min(1.0);
        let hue = (v.y.atan2(v.x) - WHEEL_SPIN).rem_euclid(TAU);
        let cusp = oklch::cusp(hue);
        let next = Lch {
            l: 0.55 + (cusp.l - 0.55) * dist,
            c: cusp.c * dist,
            h: hue,
        }
        .into_gamut();
        let changed = (next.h - self.color.h).abs() > 1e-4 || (next.c - self.color.c).abs() > 1e-4;
        self.color = next;
        self.bound.set(next.rgb());
        changed
    }
}

impl BoundPiece for ColorWheel {
    type Value = [f32; 3];
    fn var(&self) -> Var<[f32; 3]> {
        self.bound.clone()
    }
}

impl Piece for ColorWheel {
    fn wordiness(&self) -> f32 {
        0.2 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(160.0, 170.0),
            Fold::Compact => Vec2::new(100.0, 44.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        self.sync_from_var();
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if fold == Fold::Spine {
                    return Touch::UNFOLD;
                }
                self.dragging = true;
                let changed = if fold == Fold::Open {
                    let (c, r) = Self::wheel_geometry(rect);
                    self.pick_wheel(p, c, r)
                } else {
                    let t = ((p.x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
                    self.color = oklch::cusp(t * TAU);
                    self.bound.set(self.color.rgb());
                    true
                };
                Touch { consumed: true, changed, unfold: false }
            }
            Event::PointerMove(p) if self.dragging => {
                let changed = if fold == Fold::Open {
                    let (c, r) = Self::wheel_geometry(rect);
                    self.pick_wheel(p, c, r)
                } else {
                    let t = ((p.x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
                    self.color = oklch::cusp(t * TAU);
                    self.bound.set(self.color.rgb());
                    true
                };
                Touch { consumed: true, changed, unfold: false }
            }
            Event::PointerUp(_) if self.dragging => {
                self.dragging = false;
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, _dt: f32) {
        self.sync_from_var();
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        self.color.rgba(1.0)
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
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

                let (center, r) = Self::wheel_geometry(rect);
                let mut verts = Vec::with_capacity(RIM_STEPS + 2);
                let mut indices = Vec::with_capacity(RIM_STEPS * 3);
                verts.push(Vertex { pos: [center.x, center.y], color: [0.35, 0.35, 0.35, 1.0] });
                for (i, cusp) in self.rim_cache.iter().enumerate() {
                    let ang = cusp.h + WHEEL_SPIN;
                    verts.push(Vertex {
                        pos: [center.x + ang.cos() * r, center.y + ang.sin() * r],
                        color: cusp.rgba(1.0),
                    });
                    let a = 1 + i as u32;
                    let b = 1 + ((i + 1) % RIM_STEPS) as u32;
                    indices.extend_from_slice(&[0, a, b]);
                }
                c.push_raw_triangles(&verts, &indices);
                c.stroke_circle(center, r, 1.5, theme.rim);

                let cusp = oklch::cusp(self.color.h);
                let frac = if cusp.c > 1e-4 { (self.color.c / cusp.c).clamp(0.0, 1.0) } else { 0.0 };
                let ang = self.color.h + WHEEL_SPIN;
                let pin = center.add(Vec2::new(ang.cos(), ang.sin()).scale(r * frac));
                c.fill_circle(pin, 7.0, self.color.rgba(1.0));
                c.stroke_circle(pin, 7.0, 2.0, theme.ink);
            }
            Fold::Compact => {
                c.fill_rounded_rect(rect, 7.0, theme.sheet);
                c.stroke_rounded_rect(rect, 7.0, 1.0, theme.rim);
                let bar = rect.inset(8.0, 8.0);
                let steps = 24;
                let sw = bar.w / steps as f32;
                for i in 0..steps {
                    let h = (i as f32 + 0.5) / steps as f32 * TAU;
                    let col = oklch::cusp(h).rgba(1.0);
                    c.fill_rect(Rect::new(bar.x + i as f32 * sw, bar.y, sw + 0.5, bar.h), col);
                }
                let px = bar.x + (self.color.h / TAU) * bar.w;
                c.fill_circle(Vec2::new(px, bar.center().y), 6.0, self.color.rgba(1.0));
                c.stroke_circle(Vec2::new(px, bar.center().y), 6.0, 2.0, theme.ink);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                c.fill_circle(rect.center(), (rect.min_dim() * 0.34).max(5.0), self.color.rgba(1.0));
                c.stroke_circle(rect.center(), (rect.min_dim() * 0.34).max(5.0), 1.4, theme.ink);
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), self.color.rgba(1.0));
            }
        }
    }
}
