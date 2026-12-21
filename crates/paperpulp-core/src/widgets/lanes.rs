//! Multi-swatch OKLCH lightness lanes (ported from `tinsel::pulp::palette::Lanes`) with 4-tier folding.

use crate::canvas::{Canvas, Vertex};
use crate::geom::{Rect, Vec2};
use crate::oklch::Lch;
use crate::piece::{Event, Fold, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

const BANDS: usize = 24;

/// Vertical lightness tracks for one or more OKLCH colours: each strip shows the hue's
/// true in-gamut lightness ramp from dark to bright with a draggable pin.
pub struct LightnessLanes {
    pub title: String,
    pub colors: Vec<Lch>,
    pub active: usize,
    dragging: Option<usize>,
}

impl LightnessLanes {
    pub fn new(title: impl Into<String>, initial_rgb: &[[f32; 3]]) -> Self {
        let colors: Vec<Lch> = if initial_rgb.is_empty() {
            vec![Lch::of([0.75, 0.35, 0.20]).into_gamut()]
        } else {
            initial_rgb.iter().map(|&c| Lch::of(c).into_gamut()).collect()
        };
        Self { title: title.into(), colors, active: 0, dragging: None }
    }

    fn lane_area(rect: Rect, fold: Fold) -> Rect {
        match fold {
            Fold::Open => Rect::new(rect.x + 12.0, rect.y + 28.0, (rect.w - 24.0).max(1.0), (rect.h - 46.0).max(1.0)),
            _ => rect.inset(6.0, 6.0),
        }
    }

    fn lane_at(&self, p: Vec2, area: Rect) -> Option<usize> {
        if !area.contains(p) || self.colors.is_empty() {
            return None;
        }
        let w = area.w / self.colors.len() as f32;
        let idx = ((p.x - area.x) / w.max(1.0)).floor() as usize;
        (idx < self.colors.len()).then_some(idx)
    }

    fn set_lightness(&mut self, lane: usize, p: Vec2, area: Rect) -> bool {
        if lane >= self.colors.len() || area.h <= 1.0 {
            return false;
        }
        // Top of lane = bright (1.0), bottom = dark (0.0).
        let l = (1.0 - (p.y - area.y) / area.h).clamp(0.02, 0.98);
        let cur = self.colors[lane];
        let next = Lch { l, ..cur }.into_gamut();
        let changed = (next.l - cur.l).abs() > 1e-4;
        self.colors[lane] = next;
        self.active = lane;
        changed
    }
}

impl Piece for LightnessLanes {
    fn wordiness(&self) -> f32 {
        0.3 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(130.0, 150.0),
            Fold::Compact => Vec2::new(78.0, 64.0),
            Fold::Spine => Vec2::new(30.0, 30.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        let area = Self::lane_area(rect, fold);
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if fold == Fold::Spine {
                    return Touch::UNFOLD;
                }
                if let Some(lane) = self.lane_at(p, area) {
                    self.dragging = Some(lane);
                    let changed = self.set_lightness(lane, p, area);
                    return Touch { consumed: true, changed, unfold: false };
                }
                Touch::CONSUMED
            }
            Event::PointerMove(p) => {
                if let Some(lane) = self.dragging {
                    let changed = self.set_lightness(lane, p, area);
                    return Touch { consumed: true, changed, unfold: false };
                }
                Touch::NONE
            }
            Event::PointerUp(_) if self.dragging.is_some() => {
                self.dragging = None;
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, _dt: f32) {}

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        self.colors.get(self.active).map(|c| c.rgba(1.0)).unwrap_or([0.5, 0.5, 0.5, 1.0])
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
                        Vec2::new(rect.center().x, rect.y + 15.0),
                        TEXT_LARGE,
                        theme.ink_muted,
                        Align::Center,
                    );
                }

                let area = Self::lane_area(rect, fold);
                let n = self.colors.len().max(1);
                let gap = 6.0_f32.min(area.w * 0.12);
                let lane_w = ((area.w - gap * (n.saturating_sub(1) as f32)) / n as f32).max(4.0);

                for (k, &col) in self.colors.iter().enumerate() {
                    let lx = area.x + k as f32 * (lane_w + gap);
                    let mut verts = Vec::with_capacity((BANDS + 1) * 2);
                    let mut indices = Vec::with_capacity(BANDS * 6);
                    for b in 0..=BANDS {
                        let t = b as f32 / BANDS as f32;
                        let l = 1.0 - t;
                        let y = area.y + t * area.h;
                        let rgba = Lch { l, ..col }.into_gamut().rgba(1.0);
                        verts.push(Vertex { pos: [lx, y], color: rgba });
                        verts.push(Vertex { pos: [lx + lane_w, y], color: rgba });
                        if b < BANDS {
                            let base = (b * 2) as u32;
                            indices.extend_from_slice(&[base, base + 1, base + 3, base, base + 3, base + 2]);
                        }
                    }
                    c.push_raw_triangles(&verts, &indices);
                    c.stroke_rounded_rect(
                        Rect::new(lx, area.y, lane_w, area.h),
                        2.0,
                        1.0,
                        if k == self.active { theme.ink } else { theme.rim },
                    );

                    // Current lightness pin marker
                    let py = area.y + (1.0 - col.l.clamp(0.0, 1.0)) * area.h;
                    c.stroke_line(Vec2::new(lx - 2.0, py), Vec2::new(lx + lane_w + 2.0, py), 2.5, theme.ink);
                    c.fill_circle(Vec2::new(lx + lane_w * 0.5, py), 4.5, col.rgba(1.0));
                    c.stroke_circle(Vec2::new(lx + lane_w * 0.5, py), 4.5, 1.6, theme.ink);
                }

                if fold == Fold::Open {
                    if let Some(cur) = self.colors.get(self.active) {
                        let readout = format!("L {:.2}", cur.l);
                        c.text(
                            FontRole::Mono,
                            &readout,
                            Vec2::new(rect.center().x, rect.bottom() - 10.0),
                            TEXT_NORMAL,
                            theme.ink,
                            Align::Center,
                        );
                    }
                }
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                let inner = rect.inset(5.0, 5.0);
                let n = self.colors.len().max(1);
                let step = inner.h / n as f32;
                for (i, col) in self.colors.iter().enumerate() {
                    c.fill_rect(Rect::new(inner.x, inner.y + i as f32 * step, inner.w, (step - 1.0).max(1.0)), col.rgba(1.0));
                }
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), self.indicator_color(theme));
            }
        }
    }
}
