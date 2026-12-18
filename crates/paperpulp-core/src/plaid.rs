//! Tinsel-inspired tartan & plaid weave engine.
//!
//! Supports:
//! - Classic woven setts (`Royal`, `Watch`, `Holly`, `Candy`, `Windowpane`, `Gingham`) + `Solid`
//! - Arbitrary bias rotation (`angle` in radians) OR square `angle = 0.0` ruled-notebook plaid
//! - Exact convex-polygon clipping (Sutherland–Hodgman) so rotated plaids wrap cleanly onto
//!   shaped garments like the vector T-shirt (torso + diagonal sleeves) with zero extra shaders.

use crate::canvas::{Canvas, Vertex};
use crate::geom::{Rect, Vec2};
use crate::piece::Theme;

/// Named weave setts (tartan band geometry inherited from Tinsel's `fabric.rs`, plus `Solid`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Sett {
    Royal,
    Watch,
    Holly,
    Candy,
    Windowpane,
    Gingham,
    Solid,
}

impl Sett {
    pub const ALL: [Sett; 7] = [
        Sett::Royal,
        Sett::Watch,
        Sett::Holly,
        Sett::Candy,
        Sett::Windowpane,
        Sett::Gingham,
        Sett::Solid,
    ];

    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx % Self::ALL.len()]
    }

    pub fn name(self) -> &'static str {
        match self {
            Sett::Royal => "Royal",
            Sett::Watch => "Watch",
            Sett::Holly => "Holly",
            Sett::Candy => "Candy",
            Sett::Windowpane => "Windowpane",
            Sett::Gingham => "Gingham",
            Sett::Solid => "Solid",
        }
    }

    /// Band geometry as `(width_fraction, offset_fraction)` of one repeat period.
    pub fn bands(self) -> &'static [(f32, f32)] {
        match self {
            Sett::Royal => &[(0.22, 0.20), (0.10, 0.45), (0.03, 0.62), (0.03, 0.85)],
            Sett::Watch => &[(0.34, 0.30), (0.14, 0.75), (0.035, 0.05)],
            Sett::Holly => &[(0.22, 0.30), (0.035, 0.62), (0.12, 0.85)],
            Sett::Candy => &[(0.28, 0.30), (0.08, 0.70), (0.04, 0.90)],
            Sett::Windowpane => &[(0.045, 0.25), (0.045, 0.75)],
            Sett::Gingham => &[(0.48, 0.25)],
            Sett::Solid => &[],
        }
    }
}

/// Configurable plaid weave rendered purely via `Canvas` triangles.
#[derive(Clone, Debug)]
pub struct Plaid {
    pub sett: Sett,
    pub base: [f32; 3],
    pub bands: Vec<[f32; 3]>,
    /// Bias rotation in radians (`0.0` = square grid aligned with text, `0.34` ~ 19.5° bias).
    pub angle: f32,
    /// One full sett repeat in logical pixels.
    pub period: f32,
    /// Band opacity (`0.18..=0.28` for subtle paper backgrounds, `0.56` for cloth swatches).
    pub opacity: f32,
    /// Optional origin anchor (when `None`, centers on the target `Rect`).
    pub origin: Option<Vec2>,
}

impl Plaid {
    /// Subtle bias-rotated plaid tailored for compact input bars.
    pub fn subtle_paper(accent: [f32; 3], theme: &Theme) -> Self {
        let base = [theme.track[0], theme.track[1], theme.track[2]];
        let brass = [theme.brass[0], theme.brass[1], theme.brass[2]];
        let cool = [
            (theme.rim[0] * 0.7 + 0.14).min(1.0),
            (theme.rim[1] * 0.7 + 0.22).min(1.0),
            (theme.rim[2] * 0.8 + 0.30).min(1.0),
        ];
        Self {
            sett: Sett::Royal,
            base,
            bands: vec![cool, accent, brass, [theme.ink[0], theme.ink[1], theme.ink[2]]],
            angle: 0.31,
            period: 54.0,
            opacity: 0.20,
            origin: None,
        }
    }

    /// Square (`angle = 0.0`) tartan notebook weave whose horizontal rules lock onto `line_height`!
    /// Pass `origin = Vec2::new(text_left_x, first_baseline_y)` so the ruled lines track the writing.
    pub fn ruled_notebook(accent: [f32; 3], theme: &Theme, line_height: f32, origin: Vec2) -> Self {
        let base = [theme.sheet[0], theme.sheet[1], theme.sheet[2]];
        let brass = [theme.brass[0], theme.brass[1], theme.brass[2]];
        let cool = [
            (theme.rim[0] * 0.75 + 0.15).min(1.0),
            (theme.rim[1] * 0.75 + 0.22).min(1.0),
            (theme.rim[2] * 0.85 + 0.30).min(1.0),
        ];
        Self {
            sett: Sett::Windowpane,
            base,
            bands: vec![cool, accent, brass],
            angle: 0.0,
            period: (line_height * 2.0).max(20.0),
            opacity: 0.22,
            origin: Some(origin),
        }
    }

    /// Rich tartan (or solid!) fabric built live from a 3-colour palette (Body, Collar, Stripe).
    pub fn from_palette(
        sett: Sett,
        base: [f32; 3],
        band_a: [f32; 3],
        band_b: [f32; 3],
    ) -> Self {
        let dark = [base[0] * 0.42, base[1] * 0.42, base[2] * 0.48];
        Self {
            sett,
            base,
            bands: vec![band_b, dark, band_a, band_b],
            angle: 0.34,
            period: 52.0,
            opacity: 0.56,
            origin: None,
        }
    }

    pub fn with_sett(mut self, sett: Sett) -> Self {
        self.sett = sett;
        self
    }

    pub fn with_angle(mut self, radians: f32) -> Self {
        self.angle = radians;
        self
    }

    pub fn with_period(mut self, period: f32) -> Self {
        self.period = period.max(12.0);
        self
    }

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    pub fn with_origin(mut self, origin: Vec2) -> Self {
        self.origin = Some(origin);
        self
    }

    /// Draw the base rounded sheet + rotated clipped warp/weft plaid bands.
    pub fn draw(&self, c: &mut dyn Canvas, rect: Rect, radius: f32) {
        if rect.w <= 1.0 || rect.h <= 1.0 {
            return;
        }
        c.fill_rounded_rect(rect, radius, [self.base[0], self.base[1], self.base[2], 1.0]);
        self.draw_overlay(c, rect);
    }

    /// Draw only the warp/weft plaid overlay clipped to `rect` (preserves caller's base fill).
    pub fn draw_overlay(&self, c: &mut dyn Canvas, rect: Rect) {
        let geom = self.sett.bands();
        if rect.w <= 1.0
            || rect.h <= 1.0
            || self.opacity <= 0.001
            || self.bands.is_empty()
            || geom.is_empty()
        {
            return;
        }
        let period = self.period.max(12.0);
        let anchor = self.origin.unwrap_or_else(|| rect.center());
        let (sin_a, cos_a) = self.angle.sin_cos();
        let axis_u = Vec2::new(cos_a, sin_a);
        let axis_v = Vec2::new(-sin_a, cos_a);

        // Bounding range in rotated `(u, v)` coordinates relative to `anchor`
        let corners = [
            Vec2::new(rect.x, rect.y),
            Vec2::new(rect.right(), rect.y),
            Vec2::new(rect.right(), rect.bottom()),
            Vec2::new(rect.x, rect.bottom()),
        ];
        let mut u_min = f32::INFINITY;
        let mut u_max = f32::NEG_INFINITY;
        let mut v_min = f32::INFINITY;
        let mut v_max = f32::NEG_INFINITY;
        for pt in corners {
            let d = pt.sub(anchor);
            let u = d.x * axis_u.x + d.y * axis_u.y;
            let v = d.x * axis_v.x + d.y * axis_v.y;
            u_min = u_min.min(u);
            u_max = u_max.max(u);
            v_min = v_min.min(v);
            v_max = v_max.max(v);
        }

        let mut verts: Vec<Vertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();

        let mut push_strip = |across: Vec2, along: Vec2, s0: f32, s1: f32, t0: f32, t1: f32, color: [f32; 4]| {
            let base_idx = verts.len() as u32;
            let p0 = anchor.add(across.scale(s0)).add(along.scale(t0));
            let p1 = anchor.add(across.scale(s1)).add(along.scale(t0));
            let p2 = anchor.add(across.scale(s1)).add(along.scale(t1));
            let p3 = anchor.add(across.scale(s0)).add(along.scale(t1));
            verts.push(Vertex { pos: [p0.x, p0.y], color });
            verts.push(Vertex { pos: [p1.x, p1.y], color });
            verts.push(Vertex { pos: [p2.x, p2.y], color });
            verts.push(Vertex { pos: [p3.x, p3.y], color });
            indices.extend_from_slice(&[
                base_idx,
                base_idx + 1,
                base_idx + 2,
                base_idx,
                base_idx + 2,
                base_idx + 3,
            ]);
        };

        let band_alpha = (self.opacity * 0.62).clamp(0.02, 0.85);
        for &(across, along, s_lo, s_hi, t_lo, t_hi) in &[
            (axis_u, axis_v, u_min, u_max, v_min - 2.0, v_max + 2.0),
            (axis_v, axis_u, v_min, v_max, u_min - 2.0, u_max + 2.0),
        ] {
            let n_min = (s_lo / period).floor() as i32 - 1;
            let n_max = (s_hi / period).ceil() as i32 + 1;
            for (bi, &(w_frac, off_frac)) in geom.iter().enumerate() {
                let rgb = self.bands[bi % self.bands.len()];
                let col = [rgb[0], rgb[1], rgb[2], band_alpha];
                let half_w = (w_frac * period * 0.5).max(0.8);
                for rep in n_min..=n_max {
                    let s_mid = (rep as f32 + off_frac) * period;
                    push_strip(across, along, s_mid - half_w, s_mid + half_w, t_lo, t_hi, col);
                }
            }
        }

        c.push_clip(rect);
        c.push_raw_triangles(&verts, &indices);
        c.pop_clip();
    }

    /// Draw a crisp square tartan-ruled notebook overlay locked to text rows (`line_h`):
    /// - Crisp horizontal baseline rules at `first_rule_y + k * line_h`
    /// - Soft subtle tartan cross-bands aligned squarely with the writing (`angle = 0.0`)
    pub fn draw_ruled_notebook_overlay(
        &self,
        c: &mut dyn Canvas,
        rect: Rect,
        first_rule_y: f32,
        line_h: f32,
        margin_x: f32,
        rule_color: [f32; 4],
        margin_color: [f32; 4],
    ) {
        if rect.w <= 2.0 || rect.h <= 2.0 || line_h <= 4.0 {
            return;
        }
        // Subtle squared-up tartan bands synced to `2 * line_h`
        let mut sq = self.clone();
        sq.angle = 0.0;
        sq.period = (line_h * 2.0).max(20.0);
        sq.origin = Some(Vec2::new(margin_x, first_rule_y));
        sq.draw_overlay(c, rect);

        // Crisp horizontal ruled baselines + subtle left tartan notebook margin rule
        c.push_clip(rect);
        let mut y = first_rule_y;
        while y > rect.y + 2.0 {
            y -= line_h;
        }
        while y < rect.bottom() - 1.0 {
            if y >= rect.y + 2.0 {
                c.stroke_line(
                    Vec2::new(rect.x + 2.0, y),
                    Vec2::new(rect.right() - 2.0, y),
                    1.0,
                    rule_color,
                );
            }
            y += line_h;
        }
        if margin_x > rect.x + 4.0 && margin_x < rect.right() - 4.0 {
            c.stroke_line(
                Vec2::new(margin_x, rect.y + 2.0),
                Vec2::new(margin_x, rect.bottom() - 2.0),
                1.0,
                margin_color,
            );
        }
        c.pop_clip();
    }

    /// Draw this plaid (or solid base!) clipped **exactly** to a set of CW-wound convex polygons
    /// (e.g. T-shirt torso + left sleeve + right sleeve), so rotated weaves wrap cleanly onto garments!
    pub fn draw_in_convex_polygons(&self, c: &mut dyn Canvas, polys: &[&[Vec2]], anchor: Vec2) {
        let geom = self.sett.bands();
        if polys.is_empty() || self.opacity <= 0.001 || self.bands.is_empty() || geom.is_empty() {
            return;
        }
        let period = self.period.max(12.0);
        let (sin_a, cos_a) = self.angle.sin_cos();
        let axis_u = Vec2::new(cos_a, sin_a);
        let axis_v = Vec2::new(-sin_a, cos_a);

        // Bounding range across all convex sub-polygons
        let mut u_min = f32::INFINITY;
        let mut u_max = f32::NEG_INFINITY;
        let mut v_min = f32::INFINITY;
        let mut v_max = f32::NEG_INFINITY;
        for poly in polys {
            for &pt in *poly {
                let d = pt.sub(anchor);
                let u = d.x * axis_u.x + d.y * axis_u.y;
                let v = d.x * axis_v.x + d.y * axis_v.y;
                u_min = u_min.min(u);
                u_max = u_max.max(u);
                v_min = v_min.min(v);
                v_max = v_max.max(v);
            }
        }
        if !u_min.is_finite() {
            return;
        }

        let mut verts: Vec<Vertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let band_alpha = (self.opacity * 0.64).clamp(0.02, 0.85);

        for &(across, along, s_lo, s_hi, t_lo, t_hi) in &[
            (axis_u, axis_v, u_min, u_max, v_min - 2.0, v_max + 2.0),
            (axis_v, axis_u, v_min, v_max, u_min - 2.0, u_max + 2.0),
        ] {
            let n_min = (s_lo / period).floor() as i32 - 1;
            let n_max = (s_hi / period).ceil() as i32 + 1;
            for (bi, &(w_frac, off_frac)) in geom.iter().enumerate() {
                let rgb = self.bands[bi % self.bands.len()];
                let col = [rgb[0], rgb[1], rgb[2], band_alpha];
                let half_w = (w_frac * period * 0.5).max(0.9);
                for rep in n_min..=n_max {
                    let s_mid = (rep as f32 + off_frac) * period;
                    let quad = [
                        anchor.add(across.scale(s_mid - half_w)).add(along.scale(t_lo)),
                        anchor.add(across.scale(s_mid + half_w)).add(along.scale(t_lo)),
                        anchor.add(across.scale(s_mid + half_w)).add(along.scale(t_hi)),
                        anchor.add(across.scale(s_mid - half_w)).add(along.scale(t_hi)),
                    ];
                    for &clip_poly in polys {
                        let clipped = clip_polygon_to_convex(&quad, clip_poly);
                        if clipped.len() >= 3 {
                            let base_idx = verts.len() as u32;
                            for p in &clipped {
                                verts.push(Vertex { pos: [p.x, p.y], color: col });
                            }
                            for k in 1..(clipped.len() as u32 - 1) {
                                indices.extend_from_slice(&[base_idx, base_idx + k, base_idx + k + 1]);
                            }
                        }
                    }
                }
            }
        }

        if !indices.is_empty() {
            c.push_raw_triangles(&verts, &indices);
        }
    }
}

/// Exact 2D Sutherland–Hodgman clipping of `subject` against a convex polygon `clip`
/// (in screen space y-down, works regardless of CW/CCW winding by detecting clip signed area).
fn clip_polygon_to_convex(subject: &[Vec2], clip: &[Vec2]) -> Vec<Vec2> {
    if clip.len() < 3 || subject.len() < 3 {
        return Vec::new();
    }
    let mut area2 = 0.0_f32;
    for i in 0..clip.len() {
        let a = clip[i];
        let b = clip[(i + 1) % clip.len()];
        area2 += a.x * b.y - b.x * a.y;
    }
    let sign = if area2 >= 0.0 { 1.0 } else { -1.0 };

    let mut output = subject.to_vec();
    for i in 0..clip.len() {
        if output.is_empty() {
            break;
        }
        let a = clip[i];
        let b = clip[(i + 1) % clip.len()];
        let edge = b.sub(a);
        let inside = |p: Vec2| -> bool {
            let d = p.sub(a);
            (edge.x * d.y - edge.y * d.x) * sign >= -1e-4
        };
        let intersect = |p1: Vec2, p2: Vec2| -> Vec2 {
            let d1 = p1.sub(a);
            let d2 = p2.sub(a);
            let c1 = (edge.x * d1.y - edge.y * d1.x) * sign;
            let c2 = (edge.x * d2.y - edge.y * d2.x) * sign;
            let denom = c1 - c2;
            if denom.abs() < 1e-6 {
                p1
            } else {
                p1.lerp(p2, (c1 / denom).clamp(0.0, 1.0))
            }
        };

        let input = std::mem::take(&mut output);
        let mut s = *input.last().unwrap();
        let mut s_in = inside(s);
        for &e in &input {
            let e_in = inside(e);
            if e_in {
                if !s_in {
                    output.push(intersect(s, e));
                }
                output.push(e);
            } else if s_in {
                output.push(intersect(s, e));
            }
            s = e;
            s_in = e_in;
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::MeshCanvas;
    use crate::text::TextEngine;

    #[test]
    fn all_plaid_setts_render_clipped_finite_geometry() {
        let mut text = TextEngine::new();
        for sett in Sett::ALL {
            let mut canvas = MeshCanvas::new(Vec2::new(200.0, 120.0), &mut text);
            let plaid = Plaid::from_palette(
                sett,
                [0.85, 0.42, 0.16],
                [0.92, 0.88, 0.76],
                [0.22, 0.62, 0.70],
            );
            plaid.draw(&mut canvas, Rect::new(10.0, 10.0, 180.0, 100.0), 8.0);
            let list = canvas.finish();
            assert!(!list.vertices.is_empty(), "sett {:?} empty", sett);
            if sett != Sett::Solid {
                assert!(list.batches.iter().any(|b| b.clip.is_some()), "plaid must clip");
            }
            for v in &list.vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
            }
        }
    }

    #[test]
    fn convex_polygon_plaid_clip_stays_strictly_inside_bounds() {
        let mut text = TextEngine::new();
        let mut canvas = MeshCanvas::new(Vec2::new(200.0, 200.0), &mut text);
        let tri = [
            Vec2::new(100.0, 20.0),
            Vec2::new(180.0, 170.0),
            Vec2::new(20.0, 170.0),
        ];
        let plaid = Plaid::from_palette(
            Sett::Royal,
            [0.85, 0.42, 0.16],
            [0.92, 0.88, 0.76],
            [0.22, 0.62, 0.70],
        );
        plaid.draw_in_convex_polygons(&mut canvas, &[&tri], Vec2::new(100.0, 110.0));
        let list = canvas.finish();
        assert!(!list.vertices.is_empty());
        for v in &list.vertices {
            assert!(v.pos[0] >= 19.5 && v.pos[0] <= 180.5, "x out of bounds: {}", v.pos[0]);
            assert!(v.pos[1] >= 19.5 && v.pos[1] <= 170.5, "y out of bounds: {}", v.pos[1]);
        }
    }
}
