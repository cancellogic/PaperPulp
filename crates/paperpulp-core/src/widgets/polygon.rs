//! Unified N-gon studio frame: live rounded regular polygon with attached
//! **horizontal Sides slider** (bottom, drag left/right) and **vertical Roundness slider**
//! (right edge, drag up/down) sharing live `Var<f32>` & `Var<[f32; 3]>` handles.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use lyon::algorithms::rounded_polygon;
use lyon::math::point;
use lyon::path::{Path, Polygon};
use lyon::tessellation::FillRule;

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::Spring;
use crate::piece::{Event, Fold, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum PolyDrag {
    SidesHorizontal,
    RoundnessVertical,
}

/// Live rounded regular N-gon (3..=12 sides) paired inside one frame with:
/// - a **horizontal slider** along the bottom for `Sides` (left <-> right)
/// - a **vertical slider** along the right edge for `Roundness` (bottom <-> top)
pub struct PolygonGlyph {
    pub title: String,
    pub sides_norm: Var<f32>,
    pub roundness: Var<f32>,
    pub color: Var<[f32; 3]>,
    pub min_sides: usize,
    pub max_sides: usize,
    sides_vis: Spring,
    round_vis: Spring,
    spin: Spring,
    drag: Option<PolyDrag>,
}

impl PolygonGlyph {
    pub fn new(title: impl Into<String>, sides_norm: Var<f32>, color: Var<[f32; 3]>) -> Self {
        let s0 = sides_norm.get().clamp(0.0, 1.0);
        let r0 = 0.32;
        Self {
            title: title.into(),
            sides_norm,
            roundness: Var::new(r0),
            color,
            min_sides: 3,
            max_sides: 12,
            sides_vis: Spring::snappy(s0),
            round_vis: Spring::snappy(r0),
            spin: Spring::tactile(0.0),
            drag: None,
        }
    }

    pub fn with_roundness(mut self, roundness: Var<f32>) -> Self {
        let r0 = roundness.get().clamp(0.0, 1.0);
        self.roundness = roundness;
        self.round_vis = Spring::snappy(r0);
        self
    }

    pub fn sides_var(&self) -> Var<f32> {
        self.sides_norm.clone()
    }

    pub fn roundness_var(&self) -> Var<f32> {
        self.roundness.clone()
    }

    pub fn side_count(&self) -> usize {
        let t = self.sides_norm.get().clamp(0.0, 1.0);
        let span = (self.max_sides - self.min_sides) as f32;
        self.min_sides + (t * span).round() as usize
    }

    /// Layout inside `Open`/`Compact`:
    /// Returns `(poly_stage, horiz_hit, (ha, hb), vert_hit, (va, vb))`
    /// where `(ha, hb)` is left->right (0..1 Sides) and `(va, vb)` is bottom->top (0..1 Roundness).
    fn studio_layout(rect: Rect) -> (Rect, Rect, (Vec2, Vec2), Rect, (Vec2, Vec2)) {
        let header_h = 30.0;
        let horiz_h = 34.0;
        let vert_w = 34.0;

        let stage = Rect::new(
            rect.x + 10.0,
            rect.y + header_h,
            (rect.w - vert_w - 18.0).max(28.0),
            (rect.h - header_h - horiz_h - 8.0).max(28.0),
        );

        let horiz_hit = Rect::new(
            rect.x + 8.0,
            rect.bottom() - horiz_h - 4.0,
            (rect.w - vert_w - 12.0).max(24.0),
            horiz_h,
        );
        let hy = horiz_hit.y + horiz_hit.h * 0.62;
        let ha = Vec2::new(horiz_hit.x + 10.0, hy);
        let hb = Vec2::new((horiz_hit.right() - 10.0).max(ha.x + 1.0), hy);

        let vert_hit = Rect::new(
            rect.right() - vert_w - 6.0,
            rect.y + header_h,
            vert_w,
            (rect.h - header_h - horiz_h - 8.0).max(28.0),
        );
        let vx = vert_hit.center().x;
        let va = Vec2::new(vx, (vert_hit.bottom() - 10.0).max(vert_hit.y + 18.0));
        let vb = Vec2::new(vx, vert_hit.y + 16.0);

        (stage, horiz_hit, (ha, hb), vert_hit, (va, vb))
    }

    fn project_t(p: Vec2, a: Vec2, b: Vec2) -> f32 {
        let ab = b.sub(a);
        let len_sq = ab.x * ab.x + ab.y * ab.y;
        if len_sq <= 1e-4 {
            return 0.0;
        }
        let ap = p.sub(a);
        ((ap.x * ab.x + ap.y * ab.y) / len_sq).clamp(0.0, 1.0)
    }

    fn build_polygon(
        center: Vec2,
        radius: f32,
        sides: usize,
        roundness: f32,
        rot: f32,
    ) -> (Path, Vec<Vec2>) {
        let pts: Vec<Vec2> = (0..sides)
            .map(|i| {
                let a = -FRAC_PI_2 + rot + TAU * i as f32 / sides as f32;
                Vec2::new(center.x + a.cos() * radius, center.y + a.sin() * radius)
            })
            .collect();
        let lyon_pts: Vec<_> = pts.iter().map(|p| point(p.x, p.y)).collect();
        let mut b = Path::builder();
        let side_len = 2.0 * radius * (PI / sides as f32).sin();
        let corner_r = (side_len * 0.48 * roundness.clamp(0.0, 1.0)).max(0.0);
        if corner_r <= 0.5 {
            if let Some(&first) = lyon_pts.first() {
                b.begin(first);
                for &p in &lyon_pts[1..] {
                    b.line_to(p);
                }
                b.end(true);
            }
        } else {
            rounded_polygon::add_rounded_polygon(
                &mut b,
                Polygon { points: &lyon_pts, closed: true },
                corner_r,
                lyon::path::NO_ATTRIBUTES,
            );
        }
        (b.build(), pts)
    }
}

impl Piece for PolygonGlyph {
    fn wordiness(&self) -> f32 {
        0.2 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(220.0, 210.0),
            Fold::Compact => Vec2::new(148.0, 148.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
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

        let show_sliders = rect.w >= 112.0 && rect.h >= 110.0;
        let (stage, horiz_hit, (ha, hb), vert_hit, (va, vb)) = Self::studio_layout(rect);

        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if show_sliders && horiz_hit.contains(p) {
                    let t = Self::project_t(p, ha, hb);
                    self.sides_norm.set(t);
                    self.sides_vis.snap(t);
                    self.drag = Some(PolyDrag::SidesHorizontal);
                    return Touch::CHANGED;
                }
                if show_sliders && vert_hit.contains(p) {
                    let t = Self::project_t(p, va, vb);
                    self.roundness.set(t);
                    self.round_vis.snap(t);
                    self.drag = Some(PolyDrag::RoundnessVertical);
                    return Touch::CHANGED;
                }
                if stage.contains(p) || !show_sliders {
                    self.spin.set_target(self.spin.target + FRAC_PI_2);
                    return Touch::CONSUMED;
                }
                Touch::CONSUMED
            }
            Event::PointerMove(p) => match self.drag {
                Some(PolyDrag::SidesHorizontal) => {
                    let t = Self::project_t(p, ha, hb);
                    self.sides_norm.set(t);
                    self.sides_vis.snap(t);
                    Touch::CHANGED
                }
                Some(PolyDrag::RoundnessVertical) => {
                    let t = Self::project_t(p, va, vb);
                    self.roundness.set(t);
                    self.round_vis.snap(t);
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
        if !self.sides_vis.is_settled() || !self.round_vis.is_settled() || !self.spin.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.sides_vis.set_target(self.sides_norm.get().clamp(0.0, 1.0));
        self.round_vis.set_target(self.roundness.get().clamp(0.0, 1.0));
        self.sides_vis.step(dt);
        self.round_vis.step(dt);
        self.spin.step(dt);
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        let [r, g, b] = self.color.get();
        [r, g, b, 1.0]
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let sides = self.side_count();
        let round = self.roundness.get().clamp(0.0, 1.0);
        let [r, g, b] = self.color.get();
        let stroke_col = [r, g, b, 1.0];
        let fill_col = [r, g, b, 0.30];
        let caption = format!("{sides}-gon");

        match fold {
            Fold::Open | Fold::Compact => {
                let rad = if fold == Fold::Open { theme.radius } else { 7.0 };
                c.fill_rounded_rect(rect, rad, theme.sheet);
                c.stroke_rounded_rect(rect, rad, 1.25, theme.rim);

                let show_sliders = rect.w >= 112.0 && rect.h >= 110.0;
                if show_sliders {
                    // Header (hide left title on narrow cards so it never collides with readout)
                    if rect.w >= 195.0 {
                        c.text(
                            FontRole::Ui,
                            &self.title,
                            Vec2::new(rect.x + 12.0, rect.y + 16.0),
                            TEXT_LARGE,
                            stroke_col,
                            Align::Left,
                        );
                        c.text(
                            FontRole::Mono,
                            &format!("{sides}-gon · R{:>2.0}%", round * 100.0),
                            Vec2::new(rect.right() - 12.0, rect.y + 16.0),
                            TEXT_NORMAL,
                            theme.ink,
                            Align::Right,
                        );
                    } else {
                        c.text(
                            FontRole::Mono,
                            &format!("{sides}-gon · R{:>2.0}%", round * 100.0),
                            Vec2::new(rect.center().x, rect.y + 16.0),
                            TEXT_NORMAL,
                            stroke_col,
                            Align::Center,
                        );
                    }

                    let (stage, horiz_hit, (ha, hb), vert_hit, (va, vb)) = Self::studio_layout(rect);

                    // 1. Live rounded N-gon polygon
                    let poly_r = (stage.min_dim() * 0.42).max(16.0);
                    let (path, pts) = Self::build_polygon(
                        stage.center(),
                        poly_r,
                        sides,
                        round,
                        self.spin.value,
                    );
                    c.fill_path(&path, FillRule::NonZero, fill_col);
                    c.stroke_path(&path, 2.8, stroke_col);
                    if round < 0.72 {
                        for pt in pts {
                            c.fill_circle(pt, 2.6, theme.ink);
                        }
                    }

                    // 2. Attached Horizontal Slider (Sides — drags left <-> right)
                    c.text(
                        FontRole::Ui,
                        &format!("Sides ({sides})"),
                        Vec2::new(horiz_hit.x + 10.0, horiz_hit.y + 8.0),
                        TEXT_NORMAL,
                        theme.ink_muted,
                        Align::Left,
                    );
                    let hknob = ha.lerp(hb, self.sides_vis.value);
                    c.stroke_line(ha, hb, 5.0, theme.track);
                    c.stroke_line(ha, hknob, 5.0, stroke_col);
                    c.fill_circle(hknob, 7.5, theme.ink);
                    c.stroke_circle(
                        hknob,
                        7.5,
                        1.6,
                        if self.drag == Some(PolyDrag::SidesHorizontal) {
                            theme.accent
                        } else {
                            theme.desk
                        },
                    );

                    // 3. Attached Vertical Slider (Roundness — drags down <-> up)
                    c.text(
                        FontRole::Mono,
                        "R",
                        Vec2::new(vert_hit.center().x, vert_hit.y + 4.0),
                        TEXT_NORMAL,
                        theme.brass,
                        Align::Center,
                    );
                    let vknob = va.lerp(vb, self.round_vis.value);
                    c.stroke_line(va, vb, 5.0, theme.track);
                    c.stroke_line(va, vknob, 5.0, theme.brass);
                    c.fill_circle(vknob, 7.5, theme.ink);
                    c.stroke_circle(
                        vknob,
                        7.5,
                        1.6,
                        if self.drag == Some(PolyDrag::RoundnessVertical) {
                            theme.accent
                        } else {
                            theme.desk
                        },
                    );
                } else {
                    let center = Vec2::new(rect.center().x, rect.y + rect.h * 0.44);
                    let poly_r = (rect.min_dim() * 0.32).max(10.0);
                    let (path, _) =
                        Self::build_polygon(center, poly_r, sides, round, self.spin.value);
                    c.fill_path(&path, FillRule::NonZero, fill_col);
                    c.stroke_path(&path, 2.2, stroke_col);
                    c.text(
                        FontRole::Mono,
                        &caption,
                        Vec2::new(rect.center().x, rect.bottom() - 12.0),
                        TEXT_NORMAL,
                        stroke_col,
                        Align::Center,
                    );
                }
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                let (path, _) = Self::build_polygon(
                    rect.center(),
                    (rect.min_dim() * 0.34).max(5.0),
                    sides,
                    round,
                    self.spin.value,
                );
                c.fill_path(&path, FillRule::NonZero, fill_col);
                c.stroke_path(&path, 1.8, stroke_col);
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), stroke_col);
            }
        }
    }
}
