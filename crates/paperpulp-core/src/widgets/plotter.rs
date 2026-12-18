//! Scientific & studio plotting instruments:
//! - `XyPlotter` (graph-paper 2D curve plotter with hover crosshair readout)
//! - `Oscilloscope` (rolling waveform trace on graticule grid)

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::piece::{Event, Fold, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::var::{note_change, Var};
use crate::wake::Waker;

/// Shared live series of 2D `(x, y)` points for `XyPlotter`.
/// Thread-safe; on the UI thread a change wakes the desk by itself, from other threads give it the desk's waker.
#[derive(Clone, Default)]
pub struct PlotVar {
    points: Arc<Mutex<Vec<(f32, f32)>>>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl PlotVar {
    pub fn new(points: Vec<(f32, f32)>) -> Self {
        Self { points: Arc::new(Mutex::new(points)), waker: Arc::default() }
    }

    /// Wake the desk (pass `desk.waker()`) when another thread changes the points.
    pub fn with_waker(self, waker: Waker) -> Self {
        if let Ok(mut w) = self.waker.lock() {
            *w = Some(waker);
        }
        self
    }

    fn changed(&self) {
        note_change();
        if let Ok(w) = self.waker.lock() {
            if let Some(w) = w.as_ref() {
                w.wake();
            }
        }
    }

    pub fn set(&self, points: Vec<(f32, f32)>) {
        if let Ok(mut g) = self.points.lock() {
            *g = points;
        }
        self.changed();
    }

    pub fn push(&self, x: f32, y: f32, max_len: usize) {
        if let Ok(mut g) = self.points.lock() {
            g.push((x, y));
            if max_len > 0 && g.len() > max_len {
                let drop = g.len() - max_len;
                g.drain(0..drop);
            }
        }
        self.changed();
    }

    pub fn snapshot(&self) -> Vec<(f32, f32)> {
        self.points.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// Shared rolling scalar sample buffer for `Oscilloscope` (last-N samples, no clock).
/// `RotaryChart` uses the time-driven `ChartVar` instead.
#[derive(Clone)]
pub struct ScopeVar {
    inner: Arc<Mutex<ScopeInner>>,
}

struct ScopeInner {
    samples: VecDeque<f32>,
    capacity: usize,
    total_pushed: u64,
    waker: Option<Waker>,
}

impl ScopeVar {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(8);
        Self {
            inner: Arc::new(Mutex::new(ScopeInner {
                samples: VecDeque::with_capacity(cap),
                capacity: cap,
                total_pushed: 0,
                waker: None,
            })),
        }
    }

    /// Wake the desk (pass `desk.waker()`) when another thread pushes samples. On the UI thread a push wakes the
    /// desk by itself.
    pub fn with_waker(self, waker: Waker) -> Self {
        if let Ok(mut g) = self.inner.lock() {
            g.waker = Some(waker);
        }
        self
    }

    pub fn push(&self, sample: f32) {
        if let Ok(mut g) = self.inner.lock() {
            if g.samples.len() >= g.capacity {
                g.samples.pop_front();
            }
            g.samples.push_back(sample);
            g.total_pushed = g.total_pushed.wrapping_add(1);
            if let Some(w) = &g.waker {
                w.wake();
            }
        }
        note_change();
    }

    pub fn set_samples(&self, data: &[f32]) {
        if let Ok(mut g) = self.inner.lock() {
            g.samples.clear();
            let start = data.len().saturating_sub(g.capacity);
            for &v in &data[start..] {
                g.samples.push_back(v);
            }
            g.total_pushed = g.total_pushed.wrapping_add(1);
            if let Some(w) = &g.waker {
                w.wake();
            }
        }
        note_change();
    }

    pub fn snapshot(&self) -> (Vec<f32>, usize, u64) {
        self.inner
            .lock()
            .map(|g| (g.samples.iter().copied().collect(), g.capacity, g.total_pushed))
            .unwrap_or_else(|_| (Vec::new(), 64, 0))
    }
}

/// Graph-paper 2D XY curve plotter with optional fixed ranges, hover crosshair, and sparkline fold.
pub struct XyPlotter {
    title: String,
    data: PlotVar,
    x_bounds: Option<(f32, f32)>,
    y_bounds: Option<(f32, f32)>,
    color: Option<Var<[f32; 3]>>,
    hover: Option<Vec2>,
}

impl XyPlotter {
    pub fn new(title: impl Into<String>, data: PlotVar) -> Self {
        Self {
            title: title.into(),
            data,
            x_bounds: None,
            y_bounds: None,
            color: None,
            hover: None,
        }
    }

    pub fn with_bounds(mut self, x: (f32, f32), y: (f32, f32)) -> Self {
        self.x_bounds = Some(x);
        self.y_bounds = Some(y);
        self
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }

    pub fn plot_var(&self) -> PlotVar {
        self.data.clone()
    }

    fn accent(&self, theme: &Theme) -> [f32; 4] {
        self.color
            .as_ref()
            .map(|c| {
                let rgb = c.get();
                [rgb[0], rgb[1], rgb[2], 1.0]
            })
            .unwrap_or(theme.accent)
    }

    fn compute_ranges(&self, pts: &[(f32, f32)]) -> ((f32, f32), (f32, f32)) {
        if let (Some(xb), Some(yb)) = (self.x_bounds, self.y_bounds) {
            return (xb, yb);
        }
        if pts.is_empty() {
            return ((-1.0, 1.0), (-1.0, 1.0));
        }
        let mut x0 = f32::INFINITY;
        let mut x1 = f32::NEG_INFINITY;
        let mut y0 = f32::INFINITY;
        let mut y1 = f32::NEG_INFINITY;
        for &(x, y) in pts {
            if x.is_finite() && y.is_finite() {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
        if !x0.is_finite() || (x1 - x0).abs() < 1e-4 {
            x0 = -1.0;
            x1 = 1.0;
        }
        if !y0.is_finite() || (y1 - y0).abs() < 1e-4 {
            y0 = -1.0;
            y1 = 1.0;
        }
        let pad_x = (x1 - x0) * 0.08;
        let pad_y = (y1 - y0) * 0.08;
        (
            self.x_bounds.unwrap_or((x0 - pad_x, x1 + pad_x)),
            self.y_bounds.unwrap_or((y0 - pad_y, y1 + pad_y)),
        )
    }

    fn map_pt(x: f32, y: f32, xb: (f32, f32), yb: (f32, f32), plot: Rect) -> Vec2 {
        let tx = ((x - xb.0) / (xb.1 - xb.0).max(1e-5)).clamp(0.0, 1.0);
        let ty = ((y - yb.0) / (yb.1 - yb.0).max(1e-5)).clamp(0.0, 1.0);
        Vec2::new(plot.x + tx * plot.w, plot.bottom() - ty * plot.h)
    }
}

impl Piece for XyPlotter {
    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(220.0, 180.0),
            Fold::Compact => Vec2::new(112.0, 84.0),
            Fold::Spine => Vec2::new(32.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        self.accent(theme)
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        match *ev {
            Event::PointerMove(p) => {
                self.hover = if rect.contains(p) { Some(p) } else { None };
                Touch::NONE
            }
            Event::PointerDown(p) if rect.contains(p) => {
                if matches!(fold, Fold::Spine | Fold::Pip) {
                    return Touch::UNFOLD;
                }
                self.hover = Some(p);
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, _dt: f32) {}

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let accent = self.accent(theme);
        let pts = self.data.snapshot();
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), accent);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                let plot = rect.inset(5.0, 14.0);
                if pts.len() >= 2 && plot.w > 4.0 && plot.h > 8.0 {
                    let (xb, yb) = self.compute_ranges(&pts);
                    let mapped: Vec<Vec2> = pts.iter().map(|&(x, y)| Self::map_pt(x, y, xb, yb, plot)).collect();
                    c.stroke_polyline(&mapped, 1.4, accent);
                }
                let first: String = self.title.chars().take(1).collect();
                c.text(FontRole::Mono, &first, Vec2::new(rect.center().x, rect.y + 8.0), 9.0, theme.ink_muted, Align::Center);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), 11.5, theme.accent, Align::Left);

                let plot = Rect::new(rect.x + 12.0, rect.y + 26.0, (rect.w - 24.0).max(12.0), (rect.h - 38.0).max(12.0));
                c.fill_rounded_rect(plot, 6.0, theme.track);
                c.stroke_rounded_rect(plot, 6.0, 1.0, theme.rim);

                let grid_col = [theme.rim[0], theme.rim[1], theme.rim[2], 0.28];
                let axis_col = [theme.brass[0], theme.brass[1], theme.brass[2], 0.45];
                for i in 1..6 {
                    let x = plot.x + plot.w * (i as f32 / 6.0);
                    c.stroke_line(Vec2::new(x, plot.y), Vec2::new(x, plot.bottom()), 0.8, grid_col);
                }
                for j in 1..4 {
                    let y = plot.y + plot.h * (j as f32 / 4.0);
                    c.stroke_line(Vec2::new(plot.x, y), Vec2::new(plot.right(), y), 0.8, grid_col);
                }

                let (xb, yb) = self.compute_ranges(&pts);
                if xb.0 < 0.0 && xb.1 > 0.0 {
                    let zx = Self::map_pt(0.0, yb.0, xb, yb, plot).x;
                    c.stroke_line(Vec2::new(zx, plot.y), Vec2::new(zx, plot.bottom()), 1.2, axis_col);
                }
                if yb.0 < 0.0 && yb.1 > 0.0 {
                    let zy = Self::map_pt(xb.0, 0.0, xb, yb, plot).y;
                    c.stroke_line(Vec2::new(plot.x, zy), Vec2::new(plot.right(), zy), 1.2, axis_col);
                }

                c.push_clip(plot);
                if pts.len() >= 2 {
                    let mapped: Vec<Vec2> = pts.iter().map(|&(x, y)| Self::map_pt(x, y, xb, yb, plot)).collect();
                    c.stroke_polyline(&mapped, 2.0, accent);
                    if let Some(&last) = mapped.last() {
                        c.fill_circle(last, 3.2, theme.ink);
                    }
                }
                if let Some(hp) = self.hover {
                    if plot.contains(hp) {
                        let cross = [theme.brass[0], theme.brass[1], theme.brass[2], 0.65];
                        c.stroke_line(Vec2::new(hp.x, plot.y), Vec2::new(hp.x, plot.bottom()), 0.9, cross);
                        c.stroke_line(Vec2::new(plot.x, hp.y), Vec2::new(plot.right(), hp.y), 0.9, cross);
                        let vx = xb.0 + ((hp.x - plot.x) / plot.w.max(1.0)) * (xb.1 - xb.0);
                        let vy = yb.0 + ((plot.bottom() - hp.y) / plot.h.max(1.0)) * (yb.1 - yb.0);
                        c.pop_clip();
                        let txt = format!("({vx:.2}, {vy:.2})");
                        c.text(FontRole::Mono, &txt, Vec2::new(rect.right() - 12.0, rect.y + 15.0), 9.5, theme.brass, Align::Right);
                        return;
                    }
                }
                c.pop_clip();

                let count_txt = format!("{} pts", pts.len());
                c.text(FontRole::Mono, &count_txt, Vec2::new(rect.right() - 12.0, rect.y + 15.0), 9.5, theme.ink_muted, Align::Right);
            }
        }
    }
}

/// Rolling time-domain Oscilloscope with graticule grid, trigger line, and sparkline fold.
pub struct Oscilloscope {
    title: String,
    scope: ScopeVar,
    y_range: (f32, f32),
    color: Option<Var<[f32; 3]>>,
}

impl Oscilloscope {
    pub fn new(title: impl Into<String>, scope: ScopeVar) -> Self {
        Self {
            title: title.into(),
            scope,
            y_range: (-1.15, 1.15),
            color: None,
        }
    }

    pub fn with_range(mut self, min_y: f32, max_y: f32) -> Self {
        self.y_range = (min_y, max_y);
        self
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }

    pub fn scope_var(&self) -> ScopeVar {
        self.scope.clone()
    }

    fn trace_color(&self, _theme: &Theme) -> [f32; 4] {
        self.color
            .as_ref()
            .map(|c| {
                let rgb = c.get();
                [rgb[0], rgb[1], rgb[2], 1.0]
            })
            .unwrap_or([0.34, 0.86, 0.62, 1.0])
    }
}

impl Piece for Oscilloscope {
    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(220.0, 160.0),
            Fold::Compact => Vec2::new(112.0, 80.0),
            Fold::Spine => Vec2::new(32.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        self.trace_color(theme)
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) && matches!(fold, Fold::Spine | Fold::Pip) {
                return Touch::UNFOLD;
            }
        }
        Touch::NONE
    }

    fn step(&mut self, _dt: f32) {}

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let trace_col = self.trace_color(theme);
        let (samples, cap, _) = self.scope.snapshot();
        let (y0, y1) = self.y_range;
        let span = (y1 - y0).max(1e-4);

        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), trace_col);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                let plot = rect.inset(5.0, 14.0);
                if samples.len() >= 2 && plot.w > 4.0 && plot.h > 8.0 {
                    let denom = (cap.saturating_sub(1)).max(1) as f32;
                    let pts: Vec<Vec2> = samples
                        .iter()
                        .enumerate()
                        .map(|(i, &v)| {
                            let tx = i as f32 / denom;
                            let ty = ((v - y0) / span).clamp(0.0, 1.0);
                            Vec2::new(plot.x + tx * plot.w, plot.bottom() - ty * plot.h)
                        })
                        .collect();
                    c.stroke_polyline(&pts, 1.4, trace_col);
                }
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), 11.5, theme.accent, Align::Left);

                if let Some(&cur) = samples.last() {
                    let txt = format!("{cur:+.2}");
                    c.text(FontRole::Mono, &txt, Vec2::new(rect.right() - 12.0, rect.y + 15.0), 10.0, trace_col, Align::Right);
                }

                let screen = Rect::new(rect.x + 12.0, rect.y + 26.0, (rect.w - 24.0).max(12.0), (rect.h - 38.0).max(12.0));
                c.fill_rounded_rect(screen, 6.0, [0.05, 0.08, 0.08, 1.0]);
                c.stroke_rounded_rect(screen, 6.0, 1.1, theme.rim);

                let grat = [0.22, 0.42, 0.36, 0.30];
                for i in 1..8 {
                    let x = screen.x + screen.w * (i as f32 / 8.0);
                    c.stroke_line(Vec2::new(x, screen.y), Vec2::new(x, screen.bottom()), 0.8, grat);
                }
                for j in 1..4 {
                    let y = screen.y + screen.h * (j as f32 / 4.0);
                    c.stroke_line(Vec2::new(screen.x, y), Vec2::new(screen.right(), y), 0.8, grat);
                }
                if y0 < 0.0 && y1 > 0.0 {
                    let zy = screen.bottom() - ((0.0 - y0) / span) * screen.h;
                    c.stroke_line(Vec2::new(screen.x, zy), Vec2::new(screen.right(), zy), 1.2, [0.35, 0.65, 0.52, 0.50]);
                }

                c.push_clip(screen);
                if samples.len() >= 2 {
                    let denom = (cap.saturating_sub(1)).max(1) as f32;
                    let pts: Vec<Vec2> = samples
                        .iter()
                        .enumerate()
                        .map(|(i, &v)| {
                            let tx = i as f32 / denom;
                            let ty = ((v - y0) / span).clamp(0.0, 1.0);
                            Vec2::new(screen.x + tx * screen.w, screen.bottom() - ty * screen.h)
                        })
                        .collect();
                    let glow = [trace_col[0], trace_col[1], trace_col[2], 0.28];
                    c.stroke_polyline(&pts, 4.4, glow);
                    c.stroke_polyline(&pts, 1.9, trace_col);
                    if let Some(&tip) = pts.last() {
                        c.fill_circle(tip, 3.0, [0.95, 1.0, 0.96, 1.0]);
                    }
                }
                c.pop_clip();
            }
        }
    }
}
