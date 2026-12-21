//! Fold-out **Plaid Loom** colour picker & tartan weave editor.
//!
//! Shares live `Var<[f32; 3]>` handles (`body`, `collar`, `stripe`) and `active_part: Var<usize>`
//! with `TShirtPalette`, letting users weave all three T-shirt colours into live rotated
//! Tinsel-style tartans while tuning each swatch's OKLCH hue, chroma, lightness, sett, and bias angle.

use std::f32::consts::{FRAC_PI_4, TAU};

use crate::canvas::{Canvas, Vertex};
use crate::geom::{Rect, Vec2};
use crate::motion::Impulse;
use crate::oklch::{self, Lch};
use crate::piece::{Event, Fold, Piece, Theme, Touch};
use crate::plaid::{Plaid, Sett};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::widgets::wheel::WHEEL_SPIN;
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

const RIM_STEPS: usize = 56;
const PART_NAMES: [&str; 3] = ["Body", "Collar", "Stripe"];

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum DragZone {
    Wheel,
    Lightness,
    Angle,
}

/// Interactive Plaid Loom colour picker & tartan weave editor.
pub struct PlaidLoom {
    pub title: String,
    pub body: Var<[f32; 3]>,
    pub collar: Var<[f32; 3]>,
    pub stripe: Var<[f32; 3]>,
    pub active_part: Var<usize>,
    pub sett: Var<usize>,
    pub angle: Var<f32>,
    drag: Option<DragZone>,
    sett_flash: Impulse,
    rim_cache: Vec<Lch>,
}

impl PlaidLoom {
    pub fn new(
        title: impl Into<String>,
        body: Var<[f32; 3]>,
        collar: Var<[f32; 3]>,
        stripe: Var<[f32; 3]>,
        active_part: Var<usize>,
    ) -> Self {
        Self {
            title: title.into(),
            body,
            collar,
            stripe,
            active_part,
            sett: Var::new(0),
            angle: Var::new(0.34), // ~19.5 deg woven bias
            drag: None,
            sett_flash: Impulse::new(7.0),
            rim_cache: oklch::rim(RIM_STEPS),
        }
    }

    pub fn with_sett(mut self, sett: Var<usize>) -> Self {
        self.sett = sett;
        self
    }

    pub fn with_angle(mut self, angle: Var<f32>) -> Self {
        self.angle = angle;
        self
    }

    pub fn sett_var(&self) -> Var<usize> {
        self.sett.clone()
    }

    pub fn angle_var(&self) -> Var<f32> {
        self.angle.clone()
    }

    pub fn current_plaid(&self) -> Plaid {
        Plaid::from_palette(
            Sett::from_index(self.sett.get()),
            self.body.get(),
            self.collar.get(),
            self.stripe.get(),
        )
        .with_angle(self.angle.get())
    }

    fn active_idx(&self) -> usize {
        self.active_part.get().min(2)
    }

    fn active_var(&self) -> &Var<[f32; 3]> {
        match self.active_idx() {
            0 => &self.body,
            1 => &self.collar,
            _ => &self.stripe,
        }
    }

    fn active_lch(&self) -> Lch {
        Lch::of(self.active_var().get()).into_gamut()
    }

    /// Split card into `(swatch, tabs_row, wheel_box, light_bar, angle_bar)`.
    fn layout(rect: Rect) -> (Rect, Rect, Rect, Rect, Rect) {
        let inner = Rect::new(
            rect.x + 10.0,
            rect.y + 24.0,
            (rect.w - 20.0).max(16.0),
            (rect.h - 32.0).max(40.0),
        );
        let swatch_h = (inner.h * 0.24).clamp(42.0, 92.0);
        let tabs_h = 26.0;
        let bar_h = 20.0;
        let gap = 7.0;

        let swatch = Rect::new(inner.x, inner.y, inner.w, swatch_h);
        let tabs = Rect::new(inner.x, swatch.bottom() + gap, inner.w, tabs_h);
        let angle_bar = Rect::new(inner.x, inner.bottom() - bar_h, inner.w, bar_h);
        let light_bar = Rect::new(inner.x, angle_bar.y - gap - bar_h, inner.w, bar_h);
        let wheel_top = tabs.bottom() + gap;
        let wheel_h = (light_bar.y - gap - wheel_top).max(32.0);
        let wheel_box = Rect::new(inner.x, wheel_top, inner.w, wheel_h);
        (swatch, tabs, wheel_box, light_bar, angle_bar)
    }

    fn apply_wheel(&self, p: Vec2, wheel_box: Rect) {
        let c = wheel_box.center();
        let r = (wheel_box.min_dim() * 0.44).max(14.0);
        let d = p.sub(c);
        let dist = d.len().min(r);
        let ang = d.y.atan2(d.x) - WHEEL_SPIN;
        let hue = ang.rem_euclid(TAU);
        let frac = (dist / r).clamp(0.0, 1.0);
        let cur = self.active_lch();
        let cusp = oklch::cusp(hue);
        let l = cur.l.clamp(0.18, 0.92);
        let max_c = oklch::max_chroma(l, hue).max(cusp.c * 0.35);
        let next = Lch { l, c: frac * max_c, h: hue }.into_gamut();
        self.active_var().set(next.rgb());
    }

    fn apply_lightness(&self, p: Vec2, bar: Rect) {
        let frac = ((p.x - bar.x) / bar.w.max(1.0)).clamp(0.0, 1.0);
        let cur = self.active_lch();
        let next = Lch { l: 0.10 + frac * 0.85, c: cur.c, h: cur.h }.into_gamut();
        self.active_var().set(next.rgb());
    }

    fn apply_angle(&self, p: Vec2, bar: Rect) {
        let frac = ((p.x - bar.x) / bar.w.max(1.0)).clamp(0.0, 1.0);
        self.angle.set(frac * FRAC_PI_4);
    }
}

impl Piece for PlaidLoom {
    fn wordiness(&self) -> f32 {
        0.3 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(230.0, 290.0),
            Fold::Compact => Vec2::new(150.0, 180.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(12.0, 12.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            if let Event::PointerDown(p) = *ev {
                if rect.contains(p) {
                    return Touch::UNFOLD;
                }
            }
            return Touch::NONE;
        }
        let (swatch, tabs, wheel_box, light_bar, angle_bar) = Self::layout(rect);
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if swatch.contains(p) {
                    let next = (self.sett.get() + 1) % Sett::ALL.len();
                    self.sett.set(next);
                    self.sett_flash.trigger();
                    return Touch::CHANGED;
                }
                if tabs.contains(p) {
                    let tab_w = tabs.w / 3.0;
                    let idx = (((p.x - tabs.x) / tab_w.max(1.0)).floor() as usize).min(2);
                    self.active_part.set(idx);
                    return Touch::CHANGED;
                }
                if light_bar.contains(p) {
                    self.drag = Some(DragZone::Lightness);
                    self.apply_lightness(p, light_bar);
                    return Touch::CHANGED;
                }
                if angle_bar.contains(p) {
                    self.drag = Some(DragZone::Angle);
                    self.apply_angle(p, angle_bar);
                    return Touch::CHANGED;
                }
                if wheel_box.contains(p) {
                    self.drag = Some(DragZone::Wheel);
                    self.apply_wheel(p, wheel_box);
                    return Touch::CHANGED;
                }
                Touch::CONSUMED
            }
            Event::PointerMove(p) => match self.drag {
                Some(DragZone::Wheel) => {
                    self.apply_wheel(p, wheel_box);
                    Touch::CHANGED
                }
                Some(DragZone::Lightness) => {
                    self.apply_lightness(p, light_bar);
                    Touch::CHANGED
                }
                Some(DragZone::Angle) => {
                    self.apply_angle(p, angle_bar);
                    Touch::CHANGED
                }
                None => Touch::NONE,
            },
            Event::PointerUp(_) if self.drag.is_some() => {
                self.drag = None;
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        if !self.sett_flash.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.sett_flash.step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let plaid = self.current_plaid();
        let active = self.active_idx();
        let parts = [self.body.get(), self.collar.get(), self.stripe.get()];
        let active_rgb = parts[active];
        let active_rgba = [active_rgb[0], active_rgb[1], active_rgb[2], 1.0];

        match fold {
            Fold::Open | Fold::Compact => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.25, theme.rim);

                // Header
                c.text(
                    FontRole::Ui,
                    &self.title,
                    Vec2::new(rect.x + 12.0, rect.y + 13.0),
                    TEXT_LARGE,
                    theme.ink,
                    Align::Left,
                );
                c.text(
                    FontRole::Mono,
                    Sett::from_index(self.sett.get()).name(),
                    Vec2::new(rect.right() - 12.0, rect.y + 13.0),
                    TEXT_NORMAL,
                    theme.brass,
                    Align::Right,
                );

                let (swatch, tabs, wheel_box, light_bar, angle_bar) = Self::layout(rect);

                // 1. Live woven tartan swatch (click to cycle Sett)
                plaid.draw(c, swatch, 7.0);
                let rim = if self.sett_flash.level > 0.15 {
                    theme.accent
                } else {
                    theme.rim
                };
                c.stroke_rounded_rect(swatch, 7.0, 1.4, rim);

                // 2. Three T-shirt swatch tabs (Body / Collar / Stripe)
                let gap = 4.0;
                let tab_w = ((tabs.w - gap * 2.0) / 3.0).max(16.0);
                for (i, rgb) in parts.iter().enumerate() {
                    let tr = Rect::new(tabs.x + i as f32 * (tab_w + gap), tabs.y, tab_w, tabs.h);
                    let sel = i == active;
                    c.fill_rounded_rect(tr, 5.0, if sel { theme.spine } else { theme.track });
                    c.stroke_rounded_rect(
                        tr,
                        5.0,
                        if sel { 1.5 } else { 1.0 },
                        if sel { theme.accent } else { theme.rim },
                    );
                    let dot_r = 5.0;
                    c.fill_circle(
                        Vec2::new(tr.x + 10.0, tr.center().y),
                        dot_r,
                        [rgb[0], rgb[1], rgb[2], 1.0],
                    );
                    c.stroke_circle(Vec2::new(tr.x + 10.0, tr.center().y), dot_r, 1.0, theme.ink);
                    if tr.w >= 46.0 {
                        c.text(
                            FontRole::Ui,
                            PART_NAMES[i],
                            Vec2::new(tr.x + 19.0, tr.center().y),
                            TEXT_NORMAL,
                            if sel { theme.ink } else { theme.ink_muted },
                            Align::Left,
                        );
                    }
                }

                // 3. OKLCH colour wheel for the selected T-shirt colour circle
                let wheel_c = wheel_box.center();
                let wheel_r = (wheel_box.min_dim() * 0.44).max(14.0);
                let mut verts = Vec::with_capacity(RIM_STEPS + 2);
                let mut indices = Vec::with_capacity(RIM_STEPS * 3);
                verts.push(Vertex { pos: [wheel_c.x, wheel_c.y], color: [0.35, 0.35, 0.35, 1.0] });
                for (i, cusp) in self.rim_cache.iter().enumerate() {
                    let ang = cusp.h + WHEEL_SPIN;
                    verts.push(Vertex {
                        pos: [wheel_c.x + ang.cos() * wheel_r, wheel_c.y + ang.sin() * wheel_r],
                        color: cusp.rgba(1.0),
                    });
                    let a = 1 + i as u32;
                    let b = 1 + ((i + 1) % RIM_STEPS) as u32;
                    indices.extend_from_slice(&[0, a, b]);
                }
                c.push_raw_triangles(&verts, &indices);
                c.stroke_circle(wheel_c, wheel_r, 1.3, theme.rim);

                // Active pin dot on wheel
                let lch = self.active_lch();
                let cusp = oklch::cusp(lch.h);
                let frac = (lch.c / cusp.c.max(0.01)).clamp(0.0, 1.0);
                let ang = lch.h + WHEEL_SPIN;
                let pin = Vec2::new(
                    wheel_c.x + ang.cos() * frac * wheel_r,
                    wheel_c.y + ang.sin() * frac * wheel_r,
                );
                c.fill_circle(pin, 7.0, active_rgba);
                c.stroke_circle(pin, 7.0, 2.0, theme.ink);

                // 4. Perceptual Lightness bar
                c.fill_rounded_rect(light_bar, 5.0, theme.track);
                let l_frac = ((lch.l - 0.10) / 0.85).clamp(0.0, 1.0);
                let l_fill = Rect::new(
                    light_bar.x,
                    light_bar.y,
                    (light_bar.w * l_frac).max(6.0),
                    light_bar.h,
                );
                c.fill_rounded_rect(l_fill, 5.0, [active_rgb[0], active_rgb[1], active_rgb[2], 0.45]);
                c.stroke_rounded_rect(light_bar, 5.0, 1.0, theme.rim);
                let lx = light_bar.x + light_bar.w * l_frac;
                c.fill_circle(Vec2::new(lx, light_bar.center().y), 5.0, theme.ink);
                c.text(
                    FontRole::Mono,
                    "L",
                    Vec2::new(light_bar.x + 8.0, light_bar.center().y),
                    TEXT_NORMAL,
                    theme.ink,
                    Align::Left,
                );

                // 5. Plaid bias rotation bar (0..45 deg)
                c.fill_rounded_rect(angle_bar, 5.0, theme.track);
                let a_frac = (self.angle.get() / FRAC_PI_4).clamp(0.0, 1.0);
                let a_fill = Rect::new(
                    angle_bar.x,
                    angle_bar.y,
                    (angle_bar.w * a_frac).max(6.0),
                    angle_bar.h,
                );
                c.fill_rounded_rect(a_fill, 5.0, [theme.brass[0], theme.brass[1], theme.brass[2], 0.42]);
                c.stroke_rounded_rect(angle_bar, 5.0, 1.0, theme.rim);
                let ax = angle_bar.x + angle_bar.w * a_frac;
                c.fill_circle(Vec2::new(ax, angle_bar.center().y), 5.0, theme.brass);
                let deg = self.angle.get().to_degrees().round() as i32;
                c.text(
                    FontRole::Mono,
                    &format!("Bias {deg}°"),
                    Vec2::new(angle_bar.x + 8.0, angle_bar.center().y),
                    TEXT_NORMAL,
                    theme.ink,
                    Align::Left,
                );
            }
            Fold::Spine => {
                plaid.draw(c, rect, 5.0);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), active_rgba);
            }
        }
    }
}
