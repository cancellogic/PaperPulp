//! Stock vector glyph library (28+ crisp static & animated `Canvas` icons).
//!
//! Every glyph shares the same `GlyphFn` signature receiving `GlyphCtx`:
//! - `state` / `states`: current discrete state (for toggles & multi-state cycle buttons)
//! - `smooth`: interruptible `Spring` gliding toward `state as f32`
//! - `t`: continuous elapsed seconds (for gentle ambient life when active)
//! - `flash`: 1.0 -> 0.0 non-blocking press impulse

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use lyon::math::point;
use lyon::path::Path;
use lyon::tessellation::FillRule;

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::piece::Theme;

/// Context passed into every button/cap glyph drawer.
#[derive(Copy, Clone, Debug)]
pub struct GlyphCtx<'a> {
    pub rect: Rect,
    pub state: usize,
    pub states: usize,
    pub smooth: f32,
    pub t: f32,
    pub flash: f32,
    pub theme: &'a Theme,
    pub accent: [f32; 4],
}

impl<'a> GlyphCtx<'a> {
    #[inline]
    pub fn center(&self) -> Vec2 {
        self.rect.center()
    }

    #[inline]
    pub fn radius(&self) -> f32 {
        (self.rect.min_dim() * 0.44).max(4.0)
    }

    #[inline]
    pub fn stroke_w(&self) -> f32 {
        (self.radius() * 0.16).clamp(1.3, 3.0)
    }

    #[inline]
    pub fn active(&self) -> bool {
        self.states > 1 && self.state > 0
    }

    #[inline]
    pub fn ink(&self) -> [f32; 4] {
        if self.active() || self.flash > 0.25 {
            self.accent
        } else {
            self.theme.ink
        }
    }
}

/// Function pointer type for built-in or user-authored vector glyphs.
pub type GlyphFn = fn(&mut dyn Canvas, &GlyphCtx<'_>);

fn arrow_head(c: &mut dyn Canvas, tip: Vec2, dir_angle: f32, size: f32, w: f32, col: [f32; 4]) {
    let a1 = dir_angle + PI * 0.78;
    let a2 = dir_angle - PI * 0.78;
    c.stroke_line(tip, tip.add(Vec2::new(a1.cos(), a1.sin()).scale(size)), w, col);
    c.stroke_line(tip, tip.add(Vec2::new(a2.cos(), a2.sin()).scale(size)), w, col);
}

pub(crate) fn poly_path(pts: &[Vec2], closed: bool) -> Path {
    let mut b = Path::builder();
    if let Some((first, rest)) = pts.split_first() {
        b.begin(point(first.x, first.y));
        for p in rest {
            b.line_to(point(p.x, p.y));
        }
        b.end(closed);
    }
    b.build()
}

// ---- Actions & confirmations ----

/// Crisp checkmark (OK / confirm).
pub fn ok(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius(), g.stroke_w() * 1.15);
    let col = if g.flash > 0.1 { [0.28, 0.85, 0.42, 1.0] } else { g.ink() };
    let p0 = m.add(Vec2::new(-r * 0.65, r * 0.02));
    let p1 = m.add(Vec2::new(-r * 0.15, r * 0.52));
    let p2 = m.add(Vec2::new(r * 0.72, -r * 0.48));
    c.stroke_line(p0, p1, w, col);
    c.stroke_line(p1, p2, w, col);
}

/// Crisp X (close / dismiss).
pub fn close(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.65, g.stroke_w() * 1.1);
    let col = g.ink();
    c.stroke_line(m.add(Vec2::new(-r, -r)), m.add(Vec2::new(r, r)), w, col);
    c.stroke_line(m.add(Vec2::new(r, -r)), m.add(Vec2::new(-r, r)), w, col);
}

/// Circle with diagonal slash (cancel / prohibit).
pub fn cancel(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.82, g.stroke_w());
    let col = if g.flash > 0.1 { [0.92, 0.28, 0.24, 1.0] } else { g.ink() };
    c.stroke_circle(m, r, w, col);
    let d = r * 0.68;
    c.stroke_line(m.add(Vec2::new(-d, -d)), m.add(Vec2::new(d, d)), w, col);
}

/// Open folder with lifted paper flap.
pub fn open(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius(), g.stroke_w());
    let col = g.ink();
    // Back tab
    let back = Rect::new(m.x - r * 0.82, m.y - r * 0.58, r * 0.72, r * 0.42);
    c.fill_rounded_rect(back, 2.5, g.theme.brass);
    // Main folder pocket
    let body = Rect::new(m.x - r * 0.82, m.y - r * 0.30, r * 1.64, r * 0.96);
    c.stroke_rounded_rect(body, 3.0, w, col);
    // Front lifted leaf (tilts slightly on flash/active)
    let lift = (g.flash * 0.16 + if g.active() { 0.12 } else { 0.0 }) * r;
    let pts = [
        Vec2::new(m.x - r * 0.82, m.y + r * 0.66),
        Vec2::new(m.x - r * 0.62, m.y - r * 0.06 - lift),
        Vec2::new(m.x + r * 0.92, m.y - r * 0.06 - lift),
        Vec2::new(m.x + r * 0.76, m.y + r * 0.66),
    ];
    let p = poly_path(&pts, true);
    let mut fill = col;
    fill[3] = 0.22;
    c.fill_path(&p, FillRule::NonZero, fill);
    c.stroke_path(&p, w * 0.9, col);
}

/// Two sheets, one over the other (copy). State 0: the front sheet carries a few lines (a run); state 1: a full
/// stack of lines (everything).
pub fn copy(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.82, g.stroke_w());
    let col = g.ink();
    let lift = g.flash * r * 0.12;
    let back = Rect::new(m.x - r * 0.78, m.y - r * 0.92, r * 1.2, r * 1.45);
    let front = Rect::new(m.x - r * 0.42 + lift, m.y - r * 0.52 - lift, r * 1.2, r * 1.45);
    c.stroke_rounded_rect(back, 2.0, w * 0.8, col);
    c.fill_rounded_rect(front, 2.0, g.theme.sheet);
    c.stroke_rounded_rect(front, 2.0, w, col);
    let lines = if g.state.is_multiple_of(2) { 2 } else { 4 };
    for k in 0..lines {
        let y = front.y + front.h * (0.25 + 0.17 * k as f32);
        c.stroke_line(Vec2::new(front.x + front.w * 0.2, y), Vec2::new(front.right() - front.w * 0.2, y), w * 0.7, g.accent);
    }
}

/// Tactile floppy disk (save).
pub fn save(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.86, g.stroke_w());
    let col = g.ink();
    let box_r = Rect::new(m.x - r, m.y - r, r * 2.0, r * 2.0);
    c.stroke_rounded_rect(box_r, 3.0, w, col);
    // Metal shutter
    c.fill_rounded_rect(Rect::new(m.x - r * 0.52, m.y - r, r * 0.92, r * 0.68), 1.5, g.theme.brass);
    // Paper label
    c.fill_rounded_rect(Rect::new(m.x - r * 0.58, m.y + r * 0.14, r * 1.16, r * 0.72), 1.5, col);
    if g.flash > 0.05 {
        c.fill_circle(Vec2::new(m.x + r * 0.62, m.y - r * 0.62), r * 0.18, [0.30, 0.90, 0.45, g.flash]);
    }
}

/// Curved counter-clockwise return arrow (undo).
pub fn undo(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.78, g.stroke_w());
    let col = g.ink();
    let mut pts = Vec::with_capacity(14);
    for i in 0..=12 {
        let a = -PI * 0.82 + (PI * 1.28) * (i as f32 / 12.0);
        pts.push(m.add(Vec2::new(a.cos(), a.sin()).scale(r)));
    }
    let path = poly_path(&pts, false);
    c.stroke_path(&path, w, col);
    arrow_head(c, pts[0], -PI * 0.82 - FRAC_PI_2, r * 0.46, w, col);
}

/// Curved clockwise forward arrow (redo).
pub fn redo(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.78, g.stroke_w());
    let col = g.ink();
    let mut pts = Vec::with_capacity(14);
    for i in 0..=12 {
        let a = -PI * 0.18 - (PI * 1.28) * (i as f32 / 12.0);
        pts.push(m.add(Vec2::new(a.cos(), a.sin()).scale(r)));
    }
    let path = poly_path(&pts, false);
    c.stroke_path(&path, w, col);
    arrow_head(c, pts[0], -PI * 0.18 + FRAC_PI_2, r * 0.46, w, col);
}

// ---- Transport: Play / Pause / Stop / Resume ----

/// Play / Resume triangle.
pub fn play(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r) = (g.center(), g.radius() * 0.82);
    let col = g.ink();
    let pts = [
        m.add(Vec2::new(-r * 0.55, -r * 0.78)),
        m.add(Vec2::new(r * 0.82, 0.0)),
        m.add(Vec2::new(-r * 0.55, r * 0.78)),
    ];
    c.fill_path(&poly_path(&pts, true), FillRule::NonZero, col);
}

/// Pause twin bars.
pub fn pause(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r) = (g.center(), g.radius() * 0.8);
    let col = g.ink();
    let bw = r * 0.42;
    let bh = r * 1.48;
    c.fill_rounded_rect(Rect::new(m.x - r * 0.62, m.y - bh * 0.5, bw, bh), 2.5, col);
    c.fill_rounded_rect(Rect::new(m.x + r * 0.20, m.y - bh * 0.5, bw, bh), 2.5, col);
}

/// Stop solid square.
pub fn stop(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r) = (g.center(), g.radius() * 0.68);
    let col = g.ink();
    c.fill_rounded_rect(Rect::new(m.x - r, m.y - r, r * 2.0, r * 2.0), 3.0, col);
}

/// Stateful Play (state 0) / Pause (state 1).
pub fn play_pause(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    if g.state % 2 == 0 { play(c, g) } else { pause(c, g) }
}

/// Stateful Stop (state 0) / Resume (state 1).
pub fn stop_resume(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    if g.state % 2 == 0 { stop(c, g) } else { play(c, g) }
}

// ---- Signal lights (Red / Yellow / Green / Traffic Light) ----

fn signal_lamp(c: &mut dyn Canvas, g: &GlyphCtx<'_>, lit_col: [f32; 4]) {
    let (m, r, w) = (g.center(), g.radius() * 0.76, g.stroke_w());
    let glow = [lit_col[0], lit_col[1], lit_col[2], 0.28 + g.flash * 0.4];
    c.fill_circle(m, r * 1.15, glow);
    c.fill_circle(m, r * 0.76, lit_col);
    c.stroke_circle(m, r * 0.82, w, g.theme.ink);
}

pub fn red_light(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    signal_lamp(c, g, [0.94, 0.24, 0.20, 1.0]);
}

pub fn yellow_light(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    signal_lamp(c, g, [0.98, 0.78, 0.16, 1.0]);
}

pub fn green_light(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    signal_lamp(c, g, [0.22, 0.84, 0.42, 1.0]);
}

/// 3-state traffic light housing: state 0 = Red, 1 = Yellow, 2 = Green!
pub fn traffic_light(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r) = (g.center(), g.radius());
    let w = r * 0.92;
    let h = r * 1.92;
    let box_r = Rect::new(m.x - w * 0.5, m.y - h * 0.5, w, h);
    c.fill_rounded_rect(box_r, 4.0, g.theme.track);
    c.stroke_rounded_rect(box_r, 4.0, g.stroke_w() * 0.85, g.theme.rim);

    let lamps: [(f32, [f32; 4]); 3] = [
        (-h * 0.30, [0.95, 0.24, 0.20, 1.0]),
        (0.0, [0.98, 0.78, 0.16, 1.0]),
        (h * 0.30, [0.22, 0.85, 0.42, 1.0]),
    ];
    let active = g.state % 3;
    let lr = (w * 0.27).max(2.5);
    for (i, (dy, col)) in lamps.iter().enumerate() {
        let p = Vec2::new(m.x, m.y + dy);
        if i == active {
            c.fill_circle(p, lr * 1.45, [col[0], col[1], col[2], 0.32 + g.flash * 0.3]);
            c.fill_circle(p, lr, *col);
        } else {
            c.fill_circle(p, lr * 0.88, [col[0] * 0.22, col[1] * 0.22, col[2] * 0.22, 1.0]);
        }
    }
}

// ---- Time & Date ----

/// Calendar sheet with binding rings, top header band, and date grid dots.
pub fn calendar(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.86, g.stroke_w());
    let col = g.ink();
    let page = Rect::new(m.x - r, m.y - r * 0.78, r * 2.0, r * 1.72);
    c.fill_rounded_rect(Rect::new(page.x, page.y, page.w, r * 0.52), 2.5, g.accent);
    c.stroke_rounded_rect(page, 3.0, w, col);
    // Twin binding rings
    for sx in [-0.46_f32, 0.46] {
        c.stroke_line(
            Vec2::new(m.x + r * sx, m.y - r * 1.02),
            Vec2::new(m.x + r * sx, m.y - r * 0.56),
            w * 1.1,
            col,
        );
    }
    // 3x2 day dots
    for row in 0..2 {
        for col_i in 0..3 {
            let x = m.x + (col_i as f32 - 1.0) * r * 0.48;
            let y = m.y + 0.08 * r + row as f32 * r * 0.44;
            let dot_col = if row == 0 && col_i == (g.state % 3) { g.accent } else { col };
            c.fill_circle(Vec2::new(x, y), (r * 0.11).max(1.5), dot_col);
        }
    }
}

/// Analogue clock face (hands turn smoothly with `smooth` and tick gently with `t`).
pub fn clock(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.88, g.stroke_w());
    let col = g.ink();
    c.fill_circle(m, r, g.theme.track);
    c.stroke_circle(m, r, w, col);
    // 4 cardinal ticks
    for k in 0..4 {
        let a = k as f32 * FRAC_PI_2;
        let d = Vec2::new(a.cos(), a.sin());
        c.stroke_line(m.add(d.scale(r * 0.72)), m.add(d.scale(r * 0.90)), w * 0.75, g.theme.rim);
    }
    let min_a = -FRAC_PI_2 + g.smooth * 1.1 + if g.active() { g.t * 0.8 } else { 0.0 };
    let hr_a = -FRAC_PI_2 + 0.9 + g.smooth * 0.3;
    c.stroke_line(m, m.add(Vec2::new(hr_a.cos(), hr_a.sin()).scale(r * 0.46)), w * 1.1, col);
    c.stroke_line(m, m.add(Vec2::new(min_a.cos(), min_a.sin()).scale(r * 0.68)), w * 0.85, g.accent);
    c.fill_circle(m, w * 0.7, g.theme.brass);
}

// ---- Optics & Gestures (Magnify / Zoom / Pinch / Touch) ----

/// Magnifying glass with handle.
pub fn magnify(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius(), g.stroke_w());
    let col = g.ink();
    let lens = m.add(Vec2::new(-r * 0.18, -r * 0.18));
    let lr = r * 0.56;
    c.stroke_circle(lens, lr, w, col);
    let h0 = lens.add(Vec2::new(lr * 0.72, lr * 0.72));
    let h1 = m.add(Vec2::new(r * 0.86, r * 0.86));
    c.stroke_line(h0, h1, w * 1.35, g.theme.brass);
}

/// Stateful Zoom lens: state 0 = `+` (zoom in), state 1 = `-` (zoom out).
pub fn zoom(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    magnify(c, g);
    let (m, r, w) = (g.center(), g.radius(), g.stroke_w() * 0.85);
    let lens = m.add(Vec2::new(-r * 0.18, -r * 0.18));
    let s = r * 0.28;
    let col = g.accent;
    c.stroke_line(lens.add(Vec2::new(-s, 0.0)), lens.add(Vec2::new(s, 0.0)), w, col);
    if g.state % 2 == 0 {
        c.stroke_line(lens.add(Vec2::new(0.0, -s)), lens.add(Vec2::new(0.0, s)), w, col);
    }
}

/// Opposing pinch-zoom arrows around a centre dot.
pub fn pinch(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.88, g.stroke_w());
    let col = g.ink();
    let inward = g.state % 2 == 1;
    let d = r * (0.28 + g.flash * 0.1);
    let o = r * 0.86;
    let p_tl = m.add(Vec2::new(-o, -o));
    let p_br = m.add(Vec2::new(o, o));
    let i_tl = m.add(Vec2::new(-d, -d));
    let i_br = m.add(Vec2::new(d, d));
    c.stroke_line(p_tl, i_tl, w, col);
    c.stroke_line(p_br, i_br, w, col);
    if inward {
        arrow_head(c, i_tl, PI * 0.25, r * 0.34, w, g.accent);
        arrow_head(c, i_br, -PI * 0.75, r * 0.34, w, g.accent);
    } else {
        arrow_head(c, p_tl, -PI * 0.75, r * 0.34, w, g.accent);
        arrow_head(c, p_br, PI * 0.25, r * 0.34, w, g.accent);
    }
    c.fill_circle(m, (r * 0.16).max(2.0), g.accent);
}

/// Concentric touch target rings that ripple outward on press (`flash`).
pub fn touch(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.88, g.stroke_w());
    let pulse = 1.0 - g.flash;
    let mut ring1 = g.accent;
    ring1[3] = 0.35 + g.flash * 0.55;
    c.stroke_circle(m, r * (0.48 + pulse * 0.42), w * 0.8, ring1);
    c.stroke_circle(m, r * 0.56, w * 0.9, g.ink());
    c.fill_circle(m, r * 0.26, g.accent);
}

// ---- Creative Tools (Pen / Paint Brush) ----

/// Angled fountain/stylus pen.
pub fn pen(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.88, g.stroke_w());
    let col = g.ink();
    let tip = m.add(Vec2::new(-r * 0.76, r * 0.76));
    let mid = m.add(Vec2::new(-r * 0.30, r * 0.30));
    let top = m.add(Vec2::new(r * 0.72, -r * 0.72));
    c.stroke_line(mid, top, w * 2.0, col);
    c.stroke_line(tip, mid, w * 1.1, g.theme.brass);
    c.fill_circle(tip, (w * 0.7).max(1.6), g.accent);
}

/// Tactile wet paint brush (gently swings with `t` when active, inspired by Tinsel's `wet_brush`).
pub fn paint_brush(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.9, g.stroke_w());
    let swing = if g.active() { (g.t * 3.0).sin() * 0.14 } else { g.flash * 0.22 };
    let ang = -PI * 0.25 + swing;
    let dir = Vec2::new(ang.cos(), ang.sin());
    let handle_top = m.add(dir.scale(r * 0.86));
    let ferrule = m.add(dir.scale(-r * 0.18));
    let tip = m.add(dir.scale(-r * 0.82));
    // Wooden handle + brass ferrule + coloured wet bristles
    c.stroke_line(ferrule, handle_top, w * 1.6, g.theme.brass);
    c.stroke_line(ferrule, ferrule.add(dir.scale(r * 0.22)), w * 2.1, g.theme.ink);
    c.stroke_line(tip, ferrule, w * 2.2, g.accent);
    c.fill_circle(tip, (w * 1.05).max(2.2), g.accent);
}

// ---- Tinsel-Inspired Animated Instrument Glyphs ----

/// Guided Tour / multi-state brass compass whose needle glides smoothly to each state stop!
pub fn compass(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.88, g.stroke_w());
    c.fill_circle(m, r, g.theme.track);
    c.stroke_circle(m, r, w, g.theme.brass);
    let n = g.states.max(4) as f32;
    let ang = -FRAC_PI_2 + (g.smooth / n) * TAU + if g.active() { (g.t * 2.0).sin() * 0.06 } else { 0.0 };
    let dir = Vec2::new(ang.cos(), ang.sin());
    c.stroke_line(m.sub(dir.scale(r * 0.55)), m, w, g.theme.ink_muted);
    c.stroke_line(m, m.add(dir.scale(r * 0.72)), w * 1.25, g.accent);
    c.fill_circle(m, w * 0.8, g.theme.ink);
}

/// Bulb with warm filament rays that flicker on press (`flash`).
pub fn bulb(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.86, g.stroke_w());
    let glass = m.add(Vec2::new(0.0, -r * 0.16));
    let gr = r * 0.52;
    if g.active() || g.flash > 0.1 {
        let mut halo = g.accent;
        halo[3] = 0.26 + g.flash * 0.45;
        c.fill_circle(glass, gr * 1.38, halo);
        for k in 0..6 {
            let a = -PI * 0.85 + (PI * 1.7 / 5.0) * k as f32;
            let d = Vec2::new(a.cos(), a.sin());
            c.stroke_line(glass.add(d.scale(gr * 1.18)), glass.add(d.scale(gr * 1.52)), w * 0.75, g.accent);
        }
    }
    c.stroke_circle(glass, gr, w, g.ink());
    c.stroke_line(
        Vec2::new(m.x - r * 0.24, m.y + r * 0.52),
        Vec2::new(m.x + r * 0.24, m.y + r * 0.52),
        w * 1.1,
        g.theme.brass,
    );
    c.stroke_line(
        Vec2::new(m.x - r * 0.18, m.y + r * 0.78),
        Vec2::new(m.x + r * 0.18, m.y + r * 0.78),
        w,
        g.theme.brass,
    );
}

/// Rising thermometer whose mercury level glides smoothly with `smooth`.
pub fn thermometer(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.9, g.stroke_w());
    let bulb_c = Vec2::new(m.x, m.y + r * 0.54);
    let top_y = m.y - r * 0.84;
    let frac = if g.states > 1 {
        (g.smooth / (g.states - 1) as f32).clamp(0.08, 1.0)
    } else {
        0.55
    };
    let merc_y = bulb_c.y - (bulb_c.y - top_y - r * 0.2) * frac;
    c.stroke_line(Vec2::new(m.x, top_y), bulb_c, w * 2.1, g.theme.track);
    c.stroke_line(Vec2::new(m.x, top_y), bulb_c, w * 0.85, g.theme.rim);
    c.stroke_line(Vec2::new(m.x, merc_y), bulb_c, w * 1.25, g.accent);
    c.fill_circle(bulb_c, r * 0.34, g.accent);
    c.stroke_circle(bulb_c, r * 0.34, w * 0.8, g.theme.ink);
}

/// 5-point star (twinkles slightly on press / when active).
pub fn star(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r) = (g.center(), g.radius() * (0.86 + g.flash * 0.12));
    let rot = if g.active() { (g.t * 1.4).sin() * 0.1 } else { 0.0 };
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let a = -FRAC_PI_2 + rot + TAU * i as f32 / 10.0;
        let rad = if i % 2 == 0 { r } else { r * 0.42 };
        pts.push(m.add(Vec2::new(a.cos(), a.sin()).scale(rad)));
    }
    let path = poly_path(&pts, true);
    if g.active() {
        c.fill_path(&path, FillRule::NonZero, g.accent);
    } else {
        c.stroke_path(&path, g.stroke_w(), g.ink());
    }
}

/// Wastebin / delete with tilting lid on press.
pub fn trash(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.84, g.stroke_w());
    let col = g.ink();
    let tilt = g.flash * r * 0.24;
    c.stroke_line(
        Vec2::new(m.x - r * 0.78, m.y - r * 0.48 - tilt),
        Vec2::new(m.x + r * 0.78, m.y - r * 0.48),
        w * 1.1,
        col,
    );
    let pts = [
        Vec2::new(m.x - r * 0.62, m.y - r * 0.36),
        Vec2::new(m.x - r * 0.46, m.y + r * 0.78),
        Vec2::new(m.x + r * 0.46, m.y + r * 0.78),
        Vec2::new(m.x + r * 0.62, m.y - r * 0.36),
    ];
    c.stroke_path(&poly_path(&pts, false), w, col);
    c.stroke_line(Vec2::new(m.x, m.y - r * 0.16), Vec2::new(m.x, m.y + r * 0.56), w * 0.85, g.theme.rim);
}

/// Mechanical gear / settings cog.
pub fn gear(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.84, g.stroke_w());
    let col = g.ink();
    let rot = g.smooth * 0.45 + if g.active() { g.t * 0.5 } else { 0.0 };
    c.stroke_circle(m, r * 0.56, w * 1.2, col);
    for k in 0..8 {
        let a = rot + TAU * k as f32 / 8.0;
        let d = Vec2::new(a.cos(), a.sin());
        c.stroke_line(m.add(d.scale(r * 0.62)), m.add(d.scale(r * 0.94)), w * 1.35, col);
    }
    c.fill_circle(m, r * 0.22, g.theme.track);
}

/// Stateful padlock: state 0 = locked, state 1 = unlocked shackle!
pub fn lock(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.85, g.stroke_w());
    let col = g.ink();
    let open_lift = (g.smooth.clamp(0.0, 1.0)) * r * 0.30;
    let body = Rect::new(m.x - r * 0.68, m.y - r * 0.08, r * 1.36, r * 0.98);
    c.fill_rounded_rect(body, 3.0, g.theme.track);
    c.stroke_rounded_rect(body, 3.0, w, col);
    // Shackle arch
    let mut pts = Vec::with_capacity(11);
    for i in 0..=10 {
        let a = PI + PI * (i as f32 / 10.0);
        let y_off = if i > 7 { open_lift } else { 0.0 };
        pts.push(Vec2::new(
            m.x + a.cos() * r * 0.42,
            m.y - r * 0.16 - open_lift + a.sin() * r * 0.46 - y_off * 0.3,
        ));
    }
    c.stroke_path(&poly_path(&pts, false), w, g.theme.brass);
    c.fill_circle(body.center(), (r * 0.14).max(2.0), g.accent);
}


/// Scissors ("Cut") — snips open/shut on press flash or active state!
pub fn cut(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.90, g.stroke_w());
    let col = g.ink();
    let snip = (0.34 - g.flash * 0.22 - (g.t * 3.0).sin().abs() * if g.active() { 0.14 } else { 0.0 }).max(0.08);
    // Two crossed blades from bottom-left handles toward right tips
    let pivot = m.add(Vec2::new(-r * 0.08, 0.0));
    let tip_top = pivot.add(Vec2::new(r * 0.96 * snip.cos(), -r * 0.96 * snip.sin()));
    let tip_bot = pivot.add(Vec2::new(r * 0.96 * snip.cos(), r * 0.96 * snip.sin()));
    let handle_top = m.add(Vec2::new(-r * 0.60, -r * 0.44));
    let handle_bot = m.add(Vec2::new(-r * 0.60, r * 0.44));
    c.stroke_line(handle_bot, tip_top, w * 1.15, col);
    c.stroke_line(handle_top, tip_bot, w * 1.15, col);
    c.stroke_circle(handle_top, r * 0.25, w, g.accent);
    c.stroke_circle(handle_bot, r * 0.25, w, g.accent);
    c.fill_circle(pivot, (w * 0.9).max(2.0), g.theme.brass);
}

/// Graph / plot ("Graph") — crisp axes + rising plotted curve with glowing data nodes!
pub fn graph(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.90, g.stroke_w());
    let col = g.theme.ink;
    let bl = Vec2::new(m.x - r * 0.82, m.y + r * 0.72);
    let tl = Vec2::new(m.x - r * 0.82, m.y - r * 0.78);
    let br = Vec2::new(m.x + r * 0.86, m.y + r * 0.72);
    // Axes
    c.stroke_line(tl, bl, w, col);
    c.stroke_line(bl, br, w, col);
    // Live undulating wave / trend curve
    let phase = if g.active() { g.t * 2.2 } else { g.flash * 1.8 };
    let pts = [
        Vec2::new(m.x - r * 0.62, m.y + r * 0.34 + (phase).sin() * r * 0.08),
        Vec2::new(m.x - r * 0.20, m.y - r * 0.14 + (phase + 1.0).sin() * r * 0.10),
        Vec2::new(m.x + r * 0.22, m.y + r * 0.12 + (phase + 2.0).sin() * r * 0.08),
        Vec2::new(m.x + r * 0.68, m.y - r * 0.52 + (phase + 3.0).sin() * r * 0.08),
    ];
    c.stroke_path(&poly_path(&pts, false), w * 1.25, g.accent);
    for p in pts {
        c.fill_circle(p, (r * 0.12).max(2.0), g.theme.brass);
    }
}

/// Compute chip ("Compute") — processor die with pins and pulsing calculation core!
pub fn compute(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.88, g.stroke_w());
    let col = g.ink();
    let die = Rect::new(m.x - r * 0.56, m.y - r * 0.56, r * 1.12, r * 1.12);
    // 3 pins on each of the 4 sides
    for i in -1..=1 {
        let off = i as f32 * r * 0.32;
        c.stroke_line(Vec2::new(m.x + off, die.y), Vec2::new(m.x + off, m.y - r * 0.88), w, g.theme.ink_muted);
        c.stroke_line(Vec2::new(m.x + off, die.bottom()), Vec2::new(m.x + off, m.y + r * 0.88), w, g.theme.ink_muted);
        c.stroke_line(Vec2::new(die.x, m.y + off), Vec2::new(m.x - r * 0.88, m.y + off), w, g.theme.ink_muted);
        c.stroke_line(Vec2::new(die.right(), m.y + off), Vec2::new(m.x + r * 0.88, m.y + off), w, g.theme.ink_muted);
    }
    c.fill_rounded_rect(die, 3.0, g.theme.track);
    c.stroke_rounded_rect(die, 3.0, w, col);
    let pulse = 0.24 + (g.flash * 0.12) + if g.active() { (g.t * 4.5).sin().abs() * 0.10 } else { 0.0 };
    let core = Rect::new(m.x - r * pulse, m.y - r * pulse, r * pulse * 2.0, r * pulse * 2.0);
    c.fill_rounded_rect(core, 2.0, g.accent);
    c.stroke_rounded_rect(core, 2.0, 1.0, g.theme.brass);
}


/// Part-folded 3-panel paper map ("Folded Map") — accordion panels with crease ridges & route pin.
/// Opens flatter as `g.smooth` increases (great for fold-out drawers & Plaid Loom launchers!).
pub fn folded_map(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r, w) = (g.center(), g.radius() * 0.92, g.stroke_w());
    let col = g.ink();
    // Accordion crease zigzag height relaxes slightly when active/unfolded
    let open = (g.smooth.clamp(0.0, 1.0)) * 0.45 + g.flash * 0.25;
    let fold_dip = r * (0.24 - open * 0.11);
    let top_y = m.y - r * 0.64;
    let bot_y = m.y + r * 0.64;

    let x0 = m.x - r * 0.86;
    let x1 = m.x - r * 0.28;
    let x2 = m.x + r * 0.28;
    let x3 = m.x + r * 0.86;

    // 3 accordion-folded panels (left tilts down, center shadowed tilts up, right tilts down)
    let p_left = [
        Vec2::new(x0, top_y + fold_dip * 0.5),
        Vec2::new(x1, top_y - fold_dip * 0.5),
        Vec2::new(x1, bot_y - fold_dip * 0.5),
        Vec2::new(x0, bot_y + fold_dip * 0.5),
    ];
    let p_mid = [
        Vec2::new(x1, top_y - fold_dip * 0.5),
        Vec2::new(x2, top_y + fold_dip * 0.6),
        Vec2::new(x2, bot_y + fold_dip * 0.6),
        Vec2::new(x1, bot_y - fold_dip * 0.5),
    ];
    let p_right = [
        Vec2::new(x2, top_y + fold_dip * 0.6),
        Vec2::new(x3, top_y - fold_dip * 0.4),
        Vec2::new(x3, bot_y - fold_dip * 0.4),
        Vec2::new(x2, bot_y + fold_dip * 0.6),
    ];

    let light_panel = g.theme.spine;
    let shade_panel = g.theme.track;
    c.fill_path(&poly_path(&p_left, true), FillRule::NonZero, light_panel);
    c.fill_path(&poly_path(&p_mid, true), FillRule::NonZero, shade_panel);
    c.fill_path(&poly_path(&p_right, true), FillRule::NonZero, light_panel);

    c.stroke_path(&poly_path(&p_left, true), w, col);
    c.stroke_path(&poly_path(&p_mid, true), w, col);
    c.stroke_path(&poly_path(&p_right, true), w, col);

    // Subtle folded route trail across the 3 panels + brass destination pin
    let trail = [
        Vec2::new(x0 + r * 0.22, m.y + r * 0.22),
        Vec2::new(x1, m.y - r * 0.08),
        Vec2::new(x2, m.y + r * 0.16),
        Vec2::new(x3 - r * 0.22, m.y - r * 0.18),
    ];
    c.stroke_path(&poly_path(&trail, false), (w * 0.95).max(1.2), g.accent);
    c.fill_circle(trail[3], (r * 0.13).max(2.0), g.theme.brass);
}


/// Animated letter sliding into an envelope & flap folding shut (`smooth` 0.0 -> 1.0).
pub fn envelope(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let m = g.center();
    let r = g.radius();
    let w = (r * 0.14).max(1.4);
    let col = if g.state > 0 { g.accent } else { g.theme.ink };
    let k = g.smooth.clamp(0.0, 1.0);

    let env = Rect::new(m.x - r * 0.84, m.y - r * 0.34, r * 1.68, r * 1.08);
    let lift = (1.0 - k) * r * 0.56;
    let letter = Rect::new(m.x - r * 0.62, env.y - lift, r * 1.24, r * 0.78);
    if lift > 0.5 {
        c.fill_rounded_rect(letter, 2.0, [0.92, 0.89, 0.82, 0.95]);
        c.stroke_rounded_rect(letter, 2.0, (w * 0.75).max(1.0), g.theme.brass);
        let ly1 = letter.y + letter.h * 0.32;
        let ly2 = letter.y + letter.h * 0.56;
        c.stroke_line(Vec2::new(letter.x + r * 0.16, ly1), Vec2::new(letter.right() - r * 0.16, ly1), 1.0, g.theme.track);
        c.stroke_line(Vec2::new(letter.x + r * 0.16, ly2), Vec2::new(letter.right() - r * 0.36, ly2), 1.0, g.theme.track);
    }

    c.fill_rounded_rect(env, 2.5, g.theme.spine);
    c.stroke_rounded_rect(env, 2.5, w, col);
    c.stroke_line(Vec2::new(env.x, env.bottom()), Vec2::new(m.x, m.y + r * 0.14), (w * 0.75).max(1.0), g.theme.rim);
    c.stroke_line(Vec2::new(env.right(), env.bottom()), Vec2::new(m.x, m.y + r * 0.14), (w * 0.75).max(1.0), g.theme.rim);

    let tip_y = (env.y - r * 0.44) * (1.0 - k) + (env.y + env.h * 0.54) * k;
    let flap = [Vec2::new(env.x, env.y), Vec2::new(env.right(), env.y), Vec2::new(m.x, tip_y)];
    c.fill_path(&poly_path(&flap, true), FillRule::NonZero, g.theme.pocket);
    c.stroke_path(&poly_path(&flap, true), w, if k > 0.6 { g.accent } else { col });
    if k > 0.7 {
        c.fill_circle(Vec2::new(m.x, tip_y), (r * 0.13).max(2.0), g.accent);
    }
}

/// Origami corner-fold paper sheet (`smooth` folds the top-right corner inward).
pub fn paper_fold(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let m = g.center();
    let r = g.radius();
    let w = (r * 0.14).max(1.4);
    let col = if g.state > 0 { g.accent } else { g.theme.ink };
    let k = g.smooth.clamp(0.0, 1.0);
    let fold = r * (0.28 + 0.46 * k);

    let x0 = m.x - r * 0.68;
    let x1 = m.x + r * 0.68;
    let y0 = m.y - r * 0.78;
    let y1 = m.y + r * 0.78;

    let sheet = [
        Vec2::new(x0, y0),
        Vec2::new(x1 - fold, y0),
        Vec2::new(x1, y0 + fold),
        Vec2::new(x1, y1),
        Vec2::new(x0, y1),
    ];
    c.fill_path(&poly_path(&sheet, true), FillRule::NonZero, g.theme.spine);
    c.stroke_path(&poly_path(&sheet, true), w, col);

    let ear = [Vec2::new(x1 - fold, y0), Vec2::new(x1 - fold, y0 + fold), Vec2::new(x1, y0 + fold)];
    c.fill_path(&poly_path(&ear, true), FillRule::NonZero, g.accent);
    c.stroke_path(&poly_path(&ear, true), (w * 0.85).max(1.1), col);
}

/// Notepad page dog-ear curling up to reveal the sheet beneath (`smooth` 0.0 -> 1.0).
pub fn page_turn(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let m = g.center();
    let r = g.radius();
    let w = (r * 0.14).max(1.4);
    let col = if g.state > 0 { g.accent } else { g.theme.ink };
    let k = g.smooth.clamp(0.0, 1.0);

    let back = Rect::new(m.x - r * 0.66, m.y - r * 0.74, r * 1.32, r * 1.48);
    c.fill_rounded_rect(back, 2.0, g.theme.track);
    c.stroke_rounded_rect(back, 2.0, (w * 0.85).max(1.0), g.theme.rim);

    let curl = r * (0.24 + 0.56 * k);
    let front = [
        Vec2::new(back.x, back.y),
        Vec2::new(back.right(), back.y),
        Vec2::new(back.right(), back.bottom() - curl),
        Vec2::new(back.right() - curl, back.bottom()),
        Vec2::new(back.x, back.bottom()),
    ];
    c.fill_path(&poly_path(&front, true), FillRule::NonZero, g.theme.spine);
    c.stroke_path(&poly_path(&front, true), w, col);

    let flap = [
        Vec2::new(back.right(), back.bottom() - curl),
        Vec2::new(back.right() - curl, back.bottom() - curl),
        Vec2::new(back.right() - curl, back.bottom()),
    ];
    c.fill_path(&poly_path(&flap, true), FillRule::NonZero, g.theme.brass);
    c.stroke_path(&poly_path(&flap, true), (w * 0.85).max(1.0), col);
}

/// Folded paper airplane darting forward with a subtle flight trail (`smooth` nudges forward).
pub fn paper_plane(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let m = g.center();
    let r = g.radius();
    let w = (r * 0.14).max(1.4);
    let col = if g.state > 0 { g.accent } else { g.theme.ink };
    let k = g.smooth.clamp(0.0, 1.0);
    let shift = Vec2::new(k * r * 0.16, -k * r * 0.12);

    let nose = Vec2::new(m.x + r * 0.84 + shift.x, m.y - r * 0.58 + shift.y);
    let tail_top = Vec2::new(m.x - r * 0.78 + shift.x, m.y - r * 0.08 + shift.y);
    let fold_mid = Vec2::new(m.x - r * 0.10 + shift.x, m.y + r * 0.16 + shift.y);
    let tail_bot = Vec2::new(m.x + r * 0.18 + shift.x, m.y + r * 0.74 + shift.y);

    let wing_l = [nose, tail_top, fold_mid];
    let wing_r = [nose, fold_mid, tail_bot];
    c.fill_path(&poly_path(&wing_l, true), FillRule::NonZero, g.theme.spine);
    c.fill_path(&poly_path(&wing_r, true), FillRule::NonZero, g.theme.pocket);
    c.stroke_path(&poly_path(&wing_l, true), w, col);
    c.stroke_path(&poly_path(&wing_r, true), w, col);
    c.stroke_line(nose, fold_mid, (w * 0.9).max(1.1), g.accent);
    c.stroke_line(
        Vec2::new(m.x - r * 0.76, m.y + r * 0.54),
        Vec2::new(m.x - r * 0.36, m.y + r * 0.32),
        1.1,
        g.theme.brass,
    );
}

/// Warm illustrated third-of-a-face with ear and animated cupping hand ("say that again?" — language-free).
pub fn hand_to_ear(c: &mut dyn Canvas, g: &GlyphCtx<'_>) {
    let (m, r) = (g.center(), g.radius());
    let w = (r * 0.085).clamp(1.05, 2.4);

    // Warm editorial color palette with crisp dark ink outline so it reads clearly on dark or light surfaces
    let skin = [0.93, 0.74, 0.57, 1.0];
    let skin_shade = [0.80, 0.56, 0.40, 1.0];
    let hand_skin = [0.96, 0.79, 0.63, 1.0];
    let hair = [0.33, 0.20, 0.13, 1.0];
    let hair_hi = [0.48, 0.31, 0.20, 1.0];
    let shirt = [0.27, 0.42, 0.56, 1.0];
    let outline = [0.15, 0.11, 0.09, 1.0];
    let wave_col = if g.active() || g.flash > 0.2 {
        g.accent
    } else {
        [0.95, 0.70, 0.26, 1.0]
    };

    // Normalized coordinate helper (x, y in roughly -1..1)
    let pt = |x: f32, y: f32| -> Vec2 { m.add(Vec2::new(x * r, y * r)) };
    let lpt = |x: f32, y: f32| -> lyon::math::Point { point(m.x + x * r, m.y + y * r) };

    // Gentle cupping gesture animation: rocks the hand smoothly toward the ear
    let motion_wave = if g.t > 0.0 {
        0.5 + 0.5 * (g.t * 3.1).sin()
    } else if g.active() {
        0.65
    } else {
        0.2
    };
    let cup = (motion_wave * 0.7 + g.flash * 0.9).clamp(0.0, 1.35);

    // Transform a point on the cupping hand (pivots slightly forward/left around the wrist)
    let pivot = Vec2::new(0.42, 0.84);
    let ang = -0.115 * cup;
    let (sa, ca) = ang.sin_cos();
    let shift = Vec2::new(-0.042 * cup, -0.022 * cup);
    let hpt = |x: f32, y: f32| -> lyon::math::Point {
        let dx = x - pivot.x;
        let dy = y - pivot.y;
        let rx = pivot.x + dx * ca - dy * sa + shift.x;
        let ry = pivot.y + dx * sa + dy * ca + shift.y;
        point(m.x + rx * r, m.y + ry * r)
    };
    let hvec = |x: f32, y: f32| -> Vec2 {
        let dx = x - pivot.x;
        let dy = y - pivot.y;
        let rx = pivot.x + dx * ca - dy * sa + shift.x;
        let ry = pivot.y + dx * sa + dy * ca + shift.y;
        m.add(Vec2::new(rx * r, ry * r))
    };

    // 1. Subtle shoulder/collar anchor at bottom-left
    let mut collar = Path::builder();
    collar.begin(lpt(-0.56, 0.88));
    collar.cubic_bezier_to(lpt(-0.46, 0.66), lpt(-0.18, 0.62), lpt(0.10, 0.68));
    collar.line_to(lpt(0.14, 0.88));
    collar.end(true);
    let collar_p = collar.build();
    c.fill_path(&collar_p, FillRule::NonZero, shirt);
    c.stroke_path(&collar_p, w * 0.9, outline);

    // 2. Third-of-a-face profile (forehead -> nose -> lips -> chin -> jaw -> neck -> back of head)
    let mut face = Path::builder();
    face.begin(lpt(-0.44, -0.44));
    // Brow & nose bridge
    face.cubic_bezier_to(lpt(-0.52, -0.28), lpt(-0.54, -0.16), lpt(-0.58, -0.08));
    // Distinct gentle nose tip
    face.cubic_bezier_to(lpt(-0.71, 0.02), lpt(-0.69, 0.11), lpt(-0.55, 0.12));
    // Lips & chin
    face.cubic_bezier_to(lpt(-0.60, 0.19), lpt(-0.59, 0.25), lpt(-0.53, 0.28));
    face.cubic_bezier_to(lpt(-0.57, 0.34), lpt(-0.54, 0.45), lpt(-0.44, 0.49));
    // Jawline curving under to neck
    face.cubic_bezier_to(lpt(-0.34, 0.54), lpt(-0.24, 0.54), lpt(-0.18, 0.68));
    face.line_to(lpt(0.06, 0.68));
    // Back of neck up behind ear to crown
    face.cubic_bezier_to(lpt(0.08, 0.40), lpt(0.14, 0.04), lpt(0.12, -0.48));
    face.cubic_bezier_to(lpt(0.04, -0.76), lpt(-0.32, -0.74), lpt(-0.44, -0.44));
    face.end(true);
    let face_p = face.build();
    c.fill_path(&face_p, FillRule::NonZero, skin);
    c.stroke_path(&face_p, w * 1.0, outline);

    // Soft cheek/jaw shadow under the ear
    let mut jaw_sh = Path::builder();
    jaw_sh.begin(lpt(-0.22, 0.50));
    jaw_sh.cubic_bezier_to(lpt(-0.12, 0.46), lpt(-0.04, 0.38), lpt(-0.02, 0.28));
    jaw_sh.line_to(lpt(0.04, 0.64));
    jaw_sh.line_to(lpt(-0.16, 0.64));
    jaw_sh.end(true);
    c.fill_path(&jaw_sh.build(), FillRule::NonZero, [skin_shade[0], skin_shade[1], skin_shade[2], 0.42]);

    // 3. Hair cap with sideburn framing the temple & ear
    let mut hair_b = Path::builder();
    hair_b.begin(lpt(-0.47, -0.40));
    hair_b.cubic_bezier_to(lpt(-0.44, -0.82), lpt(0.04, -0.92), lpt(0.20, -0.58));
    hair_b.cubic_bezier_to(lpt(0.25, -0.40), lpt(0.20, -0.18), lpt(0.08, -0.18));
    hair_b.cubic_bezier_to(lpt(0.06, -0.34), lpt(-0.06, -0.40), lpt(-0.14, -0.22));
    // Neat sideburn tucking in front of the ear
    hair_b.cubic_bezier_to(lpt(-0.16, -0.10), lpt(-0.22, -0.14), lpt(-0.22, -0.30));
    hair_b.cubic_bezier_to(lpt(-0.28, -0.44), lpt(-0.38, -0.44), lpt(-0.47, -0.40));
    hair_b.end(true);
    let hair_p = hair_b.build();
    c.fill_path(&hair_p, FillRule::NonZero, hair);
    c.stroke_path(&hair_p, w * 0.95, outline);

    // Subtle warm hair highlight curve
    let mut hhi = Path::builder();
    hhi.begin(lpt(-0.32, -0.60));
    hhi.cubic_bezier_to(lpt(-0.14, -0.74), lpt(0.04, -0.68), lpt(0.10, -0.50));
    hhi.end(false);
    c.stroke_path(&hhi.build(), (w * 0.9).max(1.0), hair_hi);

    // 4. Expressive attentive eye & raised eyebrow on the left-third of the face
    let eye_c = pt(-0.42, -0.15);
    c.fill_circle(eye_c, (r * 0.065).max(1.2), outline);
    if r >= 12.0 {
        c.fill_circle(pt(-0.44, -0.17), (r * 0.022).max(0.6), [0.98, 0.97, 0.95, 1.0]);
    }
    let mut brow = Path::builder();
    brow.begin(lpt(-0.52, -0.28));
    brow.cubic_bezier_to(lpt(-0.45, -0.34), lpt(-0.36, -0.32), lpt(-0.30, -0.26));
    brow.end(false);
    c.stroke_path(&brow.build(), (w * 0.95).max(1.1), outline);

    // Gentle listening smile / open mouth line
    c.stroke_line(pt(-0.55, 0.25), pt(-0.44, 0.26), (w * 0.72).max(0.9), outline);

    // 5. Ear (center, warmly colored & clearly modeled)
    let mut ear = Path::builder();
    ear.begin(lpt(-0.08, -0.14));
    ear.cubic_bezier_to(lpt(-0.06, -0.34), lpt(0.18, -0.34), lpt(0.18, -0.02));
    ear.cubic_bezier_to(lpt(0.18, 0.24), lpt(0.04, 0.34), lpt(-0.06, 0.26));
    ear.cubic_bezier_to(lpt(-0.12, 0.22), lpt(-0.10, 0.12), lpt(-0.08, -0.14));
    ear.end(true);
    let ear_p = ear.build();
    c.fill_path(&ear_p, FillRule::NonZero, skin);
    c.stroke_path(&ear_p, w * 1.0, outline);

    // Ear inner shadow + concha hook
    let mut ear_in = Path::builder();
    ear_in.begin(lpt(-0.02, -0.10));
    ear_in.cubic_bezier_to(lpt(0.02, -0.22), lpt(0.11, -0.16), lpt(0.09, 0.02));
    ear_in.cubic_bezier_to(lpt(0.08, 0.14), lpt(0.00, 0.16), lpt(-0.02, 0.10));
    ear_in.end(false);
    c.stroke_path(&ear_in.build(), (w * 0.82).max(1.0), skin_shade);

    // 6. Animated cupping hand behind the ear (palm facing left toward the ear, 4 curved fingers + thumb)
    // Forearm cuff at bottom-right
    let mut wrist = Path::builder();
    wrist.begin(hpt(0.28, 0.88));
    wrist.line_to(hpt(0.32, 0.66));
    wrist.line_to(hpt(0.58, 0.66));
    wrist.line_to(hpt(0.62, 0.88));
    wrist.end(true);
    let wrist_p = wrist.build();
    c.fill_path(&wrist_p, FillRule::NonZero, shirt);
    c.stroke_path(&wrist_p, w * 0.9, outline);

    // Cupped hand body (wrist -> thumb -> cupped hollow -> 4 rounded fingertips -> outer palm)
    let mut hand = Path::builder();
    hand.begin(hpt(0.32, 0.68));
    // Thumb arching up-left beneath the ear lobe
    hand.cubic_bezier_to(hpt(0.22, 0.54), hpt(0.12, 0.42), hpt(0.14, 0.28));
    hand.cubic_bezier_to(hpt(0.16, 0.20), hpt(0.26, 0.20), hpt(0.30, 0.30));
    // Inner cupped palm edge sweeping behind the ear up to the index fingertip
    hand.cubic_bezier_to(hpt(0.34, 0.12), hpt(0.30, -0.22), hpt(0.18, -0.44));
    // Curled fingertips arching around the upper-right
    hand.cubic_bezier_to(hpt(0.18, -0.56), hpt(0.34, -0.58), hpt(0.42, -0.48));
    hand.cubic_bezier_to(hpt(0.54, -0.50), hpt(0.64, -0.40), hpt(0.66, -0.28));
    hand.cubic_bezier_to(hpt(0.78, -0.24), hpt(0.84, -0.06), hpt(0.80, 0.14));
    // Outer palm heel curving cleanly back down to wrist
    hand.cubic_bezier_to(hpt(0.76, 0.42), hpt(0.66, 0.58), hpt(0.56, 0.68));
    hand.end(true);
    let hand_p = hand.build();
    c.fill_path(&hand_p, FillRule::NonZero, hand_skin);
    c.stroke_path(&hand_p, w * 1.0, outline);

    // Subtle cupped palm interior shading so the cup reads 3D
    let mut cup_sh = Path::builder();
    cup_sh.begin(hpt(0.30, 0.34));
    cup_sh.cubic_bezier_to(hpt(0.40, 0.18), hpt(0.42, -0.12), hpt(0.30, -0.34));
    cup_sh.cubic_bezier_to(hpt(0.46, -0.18), hpt(0.52, 0.16), hpt(0.38, 0.42));
    cup_sh.end(true);
    c.fill_path(&cup_sh.build(), FillRule::NonZero, [skin_shade[0], skin_shade[1], skin_shade[2], 0.36]);

    // Three crisp finger-separation curves so the curled fingers are unmistakable
    let fw = (w * 0.72).max(0.9);
    for (p0, p1, p2) in [
        ((0.40, -0.46), (0.48, -0.28), (0.48, -0.10)),
        ((0.62, -0.32), (0.64, -0.14), (0.60, 0.04)),
        ((0.76, -0.12), (0.74, 0.06), (0.68, 0.22)),
    ] {
        let mut f_line = Path::builder();
        f_line.begin(hpt(p0.0, p0.1));
        f_line.quadratic_bezier_to(hpt(p1.0, p1.1), hpt(p2.0, p2.1));
        f_line.end(false);
        c.stroke_path(&f_line.build(), fw, outline);
    }

    // Subtle tiny motion arc behind the hand when moving/active
    if cup > 0.35 && r >= 13.0 {
        let mut mv = Path::builder();
        mv.begin(hpt(0.86, -0.30));
        mv.quadratic_bezier_to(hpt(0.95, -0.12), hpt(0.90, 0.08));
        mv.end(false);
        c.stroke_path(
            &mv.build(),
            (w * 0.75).max(0.95),
            [wave_col[0], wave_col[1], wave_col[2], 0.72],
        );
    }
    let _ = hvec(0.0, 0.0);

    // 7. Incoming warm sound-wave arcs approaching from the left toward the face/ear
    let arc_pts = |cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32, steps: usize| -> Vec<Vec2> {
        (0..=steps)
            .map(|i| {
                let f = i as f32 / steps as f32;
                let a = a0 + (a1 - a0) * f;
                m.add(Vec2::new((cx + rx * a.cos()) * r, (cy + ry * a.sin()) * r))
            })
            .collect()
    };
    let w1 = arc_pts(-0.58, -0.24, 0.16, 0.22, PI * 0.72, PI * 1.28, 7);
    c.stroke_polyline(&w1, (w * 0.92).max(1.1), wave_col);
    let w2_alpha = (0.55 + 0.45 * motion_wave).clamp(0.45, 1.0);
    let w2 = arc_pts(-0.68, -0.24, 0.24, 0.34, PI * 0.74, PI * 1.26, 9);
    c.stroke_polyline(&w2, (w * 0.82).max(1.0), [wave_col[0], wave_col[1], wave_col[2], w2_alpha]);
}

/// All 40 stock glyphs as `(name, GlyphFn)` — handy for showcases, palettes, and fuzz tests.
pub const ALL: &[(&str, GlyphFn)] = &[
    ("ok", ok),
    ("close", close),
    ("cancel", cancel),
    ("open", open),
    ("save", save),
    ("undo", undo),
    ("redo", redo),
    ("play", play),
    ("pause", pause),
    ("stop", stop),
    ("play_pause", play_pause),
    ("stop_resume", stop_resume),
    ("red_light", red_light),
    ("yellow_light", yellow_light),
    ("green_light", green_light),
    ("traffic_light", traffic_light),
    ("calendar", calendar),
    ("clock", clock),
    ("magnify", magnify),
    ("zoom", zoom),
    ("pinch", pinch),
    ("touch", touch),
    ("pen", pen),
    ("paint_brush", paint_brush),
    ("compass", compass),
    ("bulb", bulb),
    ("thermometer", thermometer),
    ("star", star),
    ("trash", trash),
    ("gear", gear),
    ("lock", lock),
    ("cut", cut),
    ("graph", graph),
    ("compute", compute),
    ("folded_map", folded_map),
    ("envelope", envelope),
    ("paper_fold", paper_fold),
    ("page_turn", page_turn),
    ("paper_plane", paper_plane),
    ("hand_to_ear", hand_to_ear),
];
