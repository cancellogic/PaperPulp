//! Scientific & studio plotting instruments:
//! - `XyPlotter` (graph-paper 2D curve plotter with hover crosshair readout & radial Save/Hold menu)
//! - `Oscilloscope` (rolling waveform trace on graticule grid & radial Save/Hold menu)

use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};

use crate::canvas::{Canvas, MeshCanvas};
use crate::geom::{Rect, Vec2};
use crate::glyph;
use crate::pages::menu_star;
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::save_sheet::{
    base_save_dir, default_filename, draw_stamp, resolve_save_path, save_framebuffer_png,
    write_str_with_parents, SaveSheet, SheetAction,
};
use crate::testkit::Framebuffer;
use crate::text::{Align, FontRole, TextEngine};
use crate::var::{note_change, Var};
use crate::wake::Waker;
use crate::text_size::TEXT_SMALL;
use crate::pages::header_row;

const CMD_SAVE_VALUES: &str = "plotter.save.values";
const CMD_SAVE_PLOT: &str = "plotter.save.plot";
const CMD_TOGGLE_HOLD: &str = "plotter.toggle.hold";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum PlotSaveKind {
    Values,
    Plot,
}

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
            g.samples.extend(&data[start..]);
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

/// 2D XY graph-paper plotter with optional fixed bounds, hover crosshair readout,
/// and a built-in star menu for Hold/Live and Save → Values (`.csv`) / Plot (`.png`).
pub struct XyPlotter {
    /// The letters shown when folded to a spine, chosen by the enclosing accordion to be unique among neighbours.
    mark: String,
    title: String,
    data: PlotVar,
    x_bounds: Option<(f32, f32)>,
    y_bounds: Option<(f32, f32)>,
    color: Option<Var<[f32; 3]>>,
    hover: Option<Vec2>,
    held: Option<Vec<(f32, f32)>>,
    menu: RadialVar,
    menu_request: Option<RadialRequest>,
    save_dir: Option<PathBuf>,
    save_prompt: Option<(PlotSaveKind, SaveSheet, Vec<(f32, f32)>)>,
    stamp: Option<(String, f32)>,
    last_saved: Option<PathBuf>,
    last_theme: Cell<Theme>,
}

impl XyPlotter {
    pub fn new(title: impl Into<String>, data: PlotVar) -> Self {
        Self {
            mark: String::new(),
            title: title.into(),
            data,
            x_bounds: None,
            y_bounds: None,
            color: None,
            hover: None,
            held: None,
            menu: RadialVar::new(),
            menu_request: None,
            save_dir: None,
            save_prompt: None,
            stamp: None,
            last_saved: None,
            last_theme: Cell::new(Theme::default()),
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

    pub fn with_save_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.save_dir = Some(dir.into());
        self
    }

    pub fn data_var(&self) -> PlotVar {
        self.data.clone()
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    pub fn is_saving(&self) -> bool {
        self.save_prompt.is_some()
    }

    pub fn last_saved(&self) -> Option<&FsPath> {
        self.last_saved.as_deref()
    }

    pub fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 16.0, rect.y + 14.0)
    }

    fn current_points(&self) -> Vec<(f32, f32)> {
        self.held.clone().unwrap_or_else(|| self.data.snapshot())
    }

    fn trace_color(&self, theme: &Theme) -> [f32; 4] {
        self.color
            .as_ref()
            .map(|c| {
                let rgb = c.get();
                [rgb[0], rgb[1], rgb[2], 1.0]
            })
            .unwrap_or(theme.accent)
    }

    fn compute_ranges(&self, pts: &[(f32, f32)]) -> ((f32, f32), (f32, f32)) {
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
        let xb = self.x_bounds.unwrap_or_else(|| {
            if !x0.is_finite() || (x1 - x0).abs() < 1e-4 { (-1.0, 1.0) } else { (x0, x1) }
        });
        let yb = self.y_bounds.unwrap_or_else(|| {
            if !y0.is_finite() || (y1 - y0).abs() < 1e-4 { (-1.0, 1.0) } else { (y0, y1) }
        });
        (xb, yb)
    }

    fn map_pt(x: f32, y: f32, xb: (f32, f32), yb: (f32, f32), plot: Rect) -> Vec2 {
        let tx = ((x - xb.0) / (xb.1 - xb.0).max(1e-4)).clamp(0.0, 1.0);
        let ty = ((y - yb.0) / (yb.1 - yb.0).max(1e-4)).clamp(0.0, 1.0);
        Vec2::new(plot.x + tx * plot.w, plot.bottom() - ty * plot.h)
    }

    fn open_menu(&mut self, at: Vec2) {
        let hold_label = if self.held.is_some() { "Live" } else { "Hold" };
        let hold_glyph = if self.held.is_some() { glyph::play } else { glyph::pause };
        let save_branch = RadialNode::branch(
            "Save",
            vec![
                RadialNode::leaf("Values", CMD_SAVE_VALUES).with_glyph(glyph::graph),
                RadialNode::leaf("Plot", CMD_SAVE_PLOT).with_glyph(glyph::folded_map),
            ],
        )
        .with_glyph(glyph::save);
        let nodes = vec![save_branch, RadialNode::leaf(hold_label, CMD_TOGGLE_HOLD).with_glyph(hold_glyph)];
        self.menu_request = Some(RadialRequest {
            anchor: at,
            title: self.title.clone(),
            nodes,
            target: self.menu.clone(),
        });
    }

    fn act(&mut self, cmd: &str) {
        match cmd {
            CMD_TOGGLE_HOLD => {
                if self.held.is_some() {
                    self.held = None;
                } else {
                    self.held = Some(self.data.snapshot());
                }
            }
            CMD_SAVE_VALUES | CMD_SAVE_PLOT => {
                let kind = if cmd == CMD_SAVE_VALUES { PlotSaveKind::Values } else { PlotSaveKind::Plot };
                let ext = if kind == PlotSaveKind::Values { "csv" } else { "png" };
                let heading = if kind == PlotSaveKind::Values { "Save XY values (.csv)" } else { "Save XY plot (.png)" };
                let dir = base_save_dir(self.save_dir.as_deref());
                let name = default_filename(&self.title, ext, &dir);
                let snap = self.current_points();
                self.save_prompt = Some((kind, SaveSheet::new(heading, ext, name), snap));
            }
            _ => {}
        }
    }

    fn draw_plot_body(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme, pts: &[(f32, f32)], for_export: bool) {
        let accent = self.trace_color(theme);
        c.fill_rounded_rect(rect, theme.radius, theme.sheet);
        c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
        let title_at = Vec2::new(rect.x + 12.0, rect.y + 15.0); // drawn with the readout (`header_row`)

        let plot = Rect::new(rect.x + 12.0, rect.y + 26.0, (rect.w - 24.0).max(12.0), (rect.h - 38.0).max(12.0));
        c.fill_rounded_rect(plot, 6.0, theme.desk);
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

        let (xb, yb) = self.compute_ranges(pts);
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
        let right_x = if for_export { rect.right() - 12.0 } else { rect.right() - 32.0 };
        if !for_export {
            if let Some(hp) = self.hover {
                if plot.contains(hp) && self.save_prompt.is_none() {
                    let cross = [theme.brass[0], theme.brass[1], theme.brass[2], 0.65];
                    c.stroke_line(Vec2::new(hp.x, plot.y), Vec2::new(hp.x, plot.bottom()), 0.9, cross);
                    c.stroke_line(Vec2::new(plot.x, hp.y), Vec2::new(plot.right(), hp.y), 0.9, cross);
                    let vx = xb.0 + ((hp.x - plot.x) / plot.w.max(1.0)) * (xb.1 - xb.0);
                    let vy = yb.0 + ((plot.bottom() - hp.y) / plot.h.max(1.0)) * (yb.1 - yb.0);
                    c.pop_clip();
                    let txt = format!("({vx:.2}, {vy:.2})");
                    header_row(c, &self.title, title_at, theme.accent, &txt, right_x, theme.brass);
                    return;
                }
            }
        }
        c.pop_clip();
        let count_txt = if self.held.is_some() && !for_export {
            format!("HOLD · {} pts", pts.len())
        } else {
            format!("{} pts", pts.len())
        };
        header_row(c, &self.title, title_at, theme.accent, &count_txt, right_x, theme.ink_muted);
    }

    fn commit_save(&mut self, raw: &str, kind: PlotSaveKind, pts: Vec<(f32, f32)>) {
        let ext = if kind == PlotSaveKind::Values { "csv" } else { "png" };
        let path = resolve_save_path(raw, &self.title, ext, self.save_dir.as_deref());
        let short = path.file_name().and_then(|s| s.to_str()).unwrap_or("file").to_string();
        match kind {
            PlotSaveKind::Values => {
                if pts.is_empty() {
                    self.stamp = Some(("Nothing to save".into(), 3.0));
                    return;
                }
                let mut csv = String::with_capacity(32 + pts.len() * 24);
                let _ = writeln!(csv, "index,x,y");
                for (i, (x, y)) in pts.iter().enumerate() {
                    let _ = writeln!(csv, "{i},{x:.5},{y:.5}");
                }
                match write_str_with_parents(&path, &csv) {
                    Ok(()) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved {} pts · {short}", pts.len()), 3.5));
                    }
                    Err(e) => self.stamp = Some((format!("Couldn't save: {e}"), 6.0)),
                }
            }
            PlotSaveKind::Plot => {
                let theme = self.last_theme.get();
                let (w, h) = (400.0, 320.0);
                let vp = Vec2::new(w, h);
                let r = Rect::new(0.0, 0.0, w, h);
                let mut text = TextEngine::new();
                let mut canvas = MeshCanvas::new(vp, &mut text);
                canvas.fill_rect(r, theme.desk);
                self.draw_plot_body(&mut canvas, r, &theme, &pts, true);
                let fb = Framebuffer::rasterize(&canvas.finish(), (w * 2.0) as u32, (h * 2.0) as u32);
                match save_framebuffer_png(&fb, &path) {
                    Ok(()) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved plot · {short}"), 3.5));
                    }
                    Err(e) => self.stamp = Some((format!("Couldn't save: {e}"), 6.0)),
                }
            }
        }
    }
}

impl Piece for XyPlotter {
    fn wordiness(&self) -> f32 {
        0.2 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Chart, self.title().to_string())
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn set_mark(&mut self, mark: &str) {
        if self.mark != mark {
            self.mark = mark.to_string();
        }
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
        self.trace_color(theme)
    }

    fn wants_keyboard(&self) -> bool {
        self.save_prompt.is_some()
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.menu_request.take()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        if matches!(key, Key::Enter | Key::Space) {
            self.open_menu(Self::star_at(rect));
            return Touch::CONSUMED;
        }
        Touch::NONE
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            self.hover = None;
            if let Event::PointerDown(p) = *ev {
                if rect.contains(p) {
                    return Touch::UNFOLD;
                }
            }
            return Touch::NONE;
        }
        if let Some((kind, sheet, pts)) = &mut self.save_prompt {
            if let Event::PointerDown(q) = *ev {
                if q.dist(Self::star_at(rect)) <= 13.0 {
                    self.save_prompt = None;
                    self.open_menu(q);
                    return Touch::CONSUMED;
                }
            }
            match sheet.input(ev, rect) {
                SheetAction::Stay(t) => return t,
                SheetAction::Cancel(t) => {
                    self.save_prompt = None;
                    return t;
                }
                SheetAction::Commit(raw) => {
                    let (k, p) = (*kind, std::mem::take(pts));
                    self.save_prompt = None;
                    self.commit_save(&raw, k, p);
                    return Touch::CHANGED;
                }
            }
        }
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if p.dist(Self::star_at(rect)) <= 13.0 {
                    self.open_menu(p);
                    return Touch::CONSUMED;
                }
                Touch::NONE
            }
            Event::PointerMove(p) => {
                self.hover = if rect.contains(p) { Some(p) } else { None };
                Touch::NONE
            }
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, dt: f32) {
        while let Some(cmd) = self.menu.take() {
            self.act(&cmd);
        }
        if let Some((_, sheet, _)) = &mut self.save_prompt {
            sheet.step(dt);
        }
        if let Some((_, ttl)) = &mut self.stamp {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.stamp = None;
            }
        }
    }

    fn next_frame_in(&self) -> f32 {
        let mut due = f32::INFINITY;
        if self.save_prompt.is_some() {
            due = due.min(0.45);
        }
        if let Some((_, ttl)) = &self.stamp {
            due = due.min(ttl.clamp(0.05, 0.5));
        }
        due
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        self.last_theme.set(*theme);
        let accent = self.trace_color(theme);
        let pts = self.current_points();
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
                let first = crate::piece::spine_letters(&self.mark, &self.title);
                c.text(FontRole::Mono, &first, Vec2::new(rect.center().x, rect.y + 8.0), TEXT_SMALL, theme.ink_muted, Align::Center);
            }
            Fold::Compact | Fold::Open => {
                self.draw_plot_body(c, rect, theme, &pts, false);
                menu_star(c, Self::star_at(rect), theme.ink);
                if let Some((_, sheet, _)) = &self.save_prompt {
                    sheet.draw(c, rect, theme);
                } else if let Some((msg, _)) = &self.stamp {
                    draw_stamp(c, rect, theme, msg);
                }
            }
        }
    }
}

/// Rolling time-domain Oscilloscope with graticule grid, trigger line, sparkline fold,
/// and a built-in star menu for Hold/Live and Save → Values (`.csv`) / Plot (`.png`).
pub struct Oscilloscope {
    title: String,
    scope: ScopeVar,
    y_range: (f32, f32),
    color: Option<Var<[f32; 3]>>,
    held: Option<(Vec<f32>, usize)>,
    menu: RadialVar,
    menu_request: Option<RadialRequest>,
    save_dir: Option<PathBuf>,
    save_prompt: Option<(PlotSaveKind, SaveSheet, (Vec<f32>, usize))>,
    stamp: Option<(String, f32)>,
    last_saved: Option<PathBuf>,
    last_theme: Cell<Theme>,
}

impl Oscilloscope {
    pub fn new(title: impl Into<String>, scope: ScopeVar) -> Self {
        Self {
            title: title.into(),
            scope,
            y_range: (-1.15, 1.15),
            color: None,
            held: None,
            menu: RadialVar::new(),
            menu_request: None,
            save_dir: None,
            save_prompt: None,
            stamp: None,
            last_saved: None,
            last_theme: Cell::new(Theme::default()),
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

    pub fn with_save_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.save_dir = Some(dir.into());
        self
    }

    pub fn scope_var(&self) -> ScopeVar {
        self.scope.clone()
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    pub fn is_saving(&self) -> bool {
        self.save_prompt.is_some()
    }

    pub fn last_saved(&self) -> Option<&FsPath> {
        self.last_saved.as_deref()
    }

    pub fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 16.0, rect.y + 14.0)
    }

    fn current_samples(&self) -> (Vec<f32>, usize) {
        if let Some(h) = &self.held {
            h.clone()
        } else {
            let (s, cap, _) = self.scope.snapshot();
            (s, cap)
        }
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

    fn open_menu(&mut self, at: Vec2) {
        let hold_label = if self.held.is_some() { "Live" } else { "Hold" };
        let hold_glyph = if self.held.is_some() { glyph::play } else { glyph::pause };
        let save_branch = RadialNode::branch(
            "Save",
            vec![
                RadialNode::leaf("Values", CMD_SAVE_VALUES).with_glyph(glyph::graph),
                RadialNode::leaf("Plot", CMD_SAVE_PLOT).with_glyph(glyph::folded_map),
            ],
        )
        .with_glyph(glyph::save);
        let nodes = vec![save_branch, RadialNode::leaf(hold_label, CMD_TOGGLE_HOLD).with_glyph(hold_glyph)];
        self.menu_request = Some(RadialRequest {
            anchor: at,
            title: self.title.clone(),
            nodes,
            target: self.menu.clone(),
        });
    }

    fn act(&mut self, cmd: &str) {
        match cmd {
            CMD_TOGGLE_HOLD => {
                if self.held.is_some() {
                    self.held = None;
                } else {
                    let (s, cap, _) = self.scope.snapshot();
                    self.held = Some((s, cap));
                }
            }
            CMD_SAVE_VALUES | CMD_SAVE_PLOT => {
                let kind = if cmd == CMD_SAVE_VALUES { PlotSaveKind::Values } else { PlotSaveKind::Plot };
                let ext = if kind == PlotSaveKind::Values { "csv" } else { "png" };
                let heading = if kind == PlotSaveKind::Values { "Save trace (.csv)" } else { "Save scope (.png)" };
                let dir = base_save_dir(self.save_dir.as_deref());
                let name = default_filename(&self.title, ext, &dir);
                let snap = self.current_samples();
                self.save_prompt = Some((kind, SaveSheet::new(heading, ext, name), snap));
            }
            _ => {}
        }
    }

    fn draw_scope_body(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme, samples: &[f32], cap: usize, for_export: bool) {
        let trace_col = self.trace_color(theme);
        let (y0, y1) = self.y_range;
        let span = (y1 - y0).max(1e-4);

        c.fill_rounded_rect(rect, theme.radius, theme.sheet);
        c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
        let right_x = if for_export { rect.right() - 12.0 } else { rect.right() - 32.0 };
        let txt = match samples.last() {
            Some(&cur) if self.held.is_some() && !for_export => format!("HOLD {cur:+.2}"),
            Some(&cur) => format!("{cur:+.2}"),
            None => String::new(),
        };
        header_row(c, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), theme.accent, &txt, right_x, trace_col);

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

    fn commit_save(&mut self, raw: &str, kind: PlotSaveKind, (samples, cap): (Vec<f32>, usize)) {
        let ext = if kind == PlotSaveKind::Values { "csv" } else { "png" };
        let path = resolve_save_path(raw, &self.title, ext, self.save_dir.as_deref());
        let short = path.file_name().and_then(|s| s.to_str()).unwrap_or("file").to_string();
        match kind {
            PlotSaveKind::Values => {
                if samples.is_empty() {
                    self.stamp = Some(("Nothing to save".into(), 3.0));
                    return;
                }
                let mut csv = String::with_capacity(32 + samples.len() * 18);
                let _ = writeln!(csv, "sample,value");
                for (i, v) in samples.iter().enumerate() {
                    let _ = writeln!(csv, "{i},{v:.5}");
                }
                match write_str_with_parents(&path, &csv) {
                    Ok(()) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved {} pts · {short}", samples.len()), 3.5));
                    }
                    Err(e) => self.stamp = Some((format!("Couldn't save: {e}"), 6.0)),
                }
            }
            PlotSaveKind::Plot => {
                let theme = self.last_theme.get();
                let (w, h) = (440.0, 260.0);
                let vp = Vec2::new(w, h);
                let r = Rect::new(0.0, 0.0, w, h);
                let mut text = TextEngine::new();
                let mut canvas = MeshCanvas::new(vp, &mut text);
                canvas.fill_rect(r, theme.desk);
                self.draw_scope_body(&mut canvas, r, &theme, &samples, cap, true);
                let fb = Framebuffer::rasterize(&canvas.finish(), (w * 2.0) as u32, (h * 2.0) as u32);
                match save_framebuffer_png(&fb, &path) {
                    Ok(()) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved scope · {short}"), 3.5));
                    }
                    Err(e) => self.stamp = Some((format!("Couldn't save: {e}"), 6.0)),
                }
            }
        }
    }
}

impl Piece for Oscilloscope {
    fn wordiness(&self) -> f32 {
        0.2 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Chart, self.title().to_string())
    }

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

    fn wants_keyboard(&self) -> bool {
        self.save_prompt.is_some()
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.menu_request.take()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        if matches!(key, Key::Enter | Key::Space) {
            self.open_menu(Self::star_at(rect));
            return Touch::CONSUMED;
        }
        Touch::NONE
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
        if let Some((kind, sheet, snap)) = &mut self.save_prompt {
            if let Event::PointerDown(q) = *ev {
                if q.dist(Self::star_at(rect)) <= 13.0 {
                    self.save_prompt = None;
                    self.open_menu(q);
                    return Touch::CONSUMED;
                }
            }
            match sheet.input(ev, rect) {
                SheetAction::Stay(t) => return t,
                SheetAction::Cancel(t) => {
                    self.save_prompt = None;
                    return t;
                }
                SheetAction::Commit(raw) => {
                    let (k, s) = (*kind, std::mem::take(snap));
                    self.save_prompt = None;
                    self.commit_save(&raw, k, s);
                    return Touch::CHANGED;
                }
            }
        }
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) && p.dist(Self::star_at(rect)) <= 13.0 {
                self.open_menu(p);
                return Touch::CONSUMED;
            }
        }
        Touch::NONE
    }

    fn step(&mut self, dt: f32) {
        while let Some(cmd) = self.menu.take() {
            self.act(&cmd);
        }
        if let Some((_, sheet, _)) = &mut self.save_prompt {
            sheet.step(dt);
        }
        if let Some((_, ttl)) = &mut self.stamp {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.stamp = None;
            }
        }
    }

    fn next_frame_in(&self) -> f32 {
        let mut due = f32::INFINITY;
        if self.save_prompt.is_some() {
            due = due.min(0.45);
        }
        if let Some((_, ttl)) = &self.stamp {
            due = due.min(ttl.clamp(0.05, 0.5));
        }
        due
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        self.last_theme.set(*theme);
        let trace_col = self.trace_color(theme);
        let (samples, cap) = self.current_samples();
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
                self.draw_scope_body(c, rect, theme, &samples, cap, false);
                menu_star(c, Self::star_at(rect), theme.ink);
                if let Some((_, sheet, _)) = &self.save_prompt {
                    sheet.draw(c, rect, theme);
                } else if let Some((msg, _)) = &self.stamp {
                    draw_stamp(c, rect, theme, msg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oscilloscope_and_xy_plotter_star_menu_hold_and_save() {
        let dir = std::env::temp_dir().join(format!("paperpulp_plotter_save_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let scope = ScopeVar::new(32);
        for i in 0..20 {
            scope.push((i as f32 * 0.3).sin());
        }
        let mut osc = Oscilloscope::new("Scope", scope.clone()).with_save_dir(&dir);
        let rect = Rect::new(0.0, 0.0, 240.0, 180.0);

        // Hold freezes live trace
        osc.input(&Event::PointerDown(Oscilloscope::star_at(rect)), rect, Fold::Open);
        let req = osc.take_radial_request().expect("scope star menu");
        req.target.send(CMD_TOGGLE_HOLD);
        osc.step(0.016);
        assert!(osc.is_held());

        // Save -> Values writes CSV
        req.target.send(CMD_SAVE_VALUES);
        osc.step(0.016);
        assert!(osc.is_saving() && osc.wants_keyboard());
        osc.input(&Event::Key(Key::Enter), rect, Fold::Open);
        let csv_path = osc.last_saved().expect("saved scope csv").to_path_buf();
        assert!(std::fs::read_to_string(&csv_path).unwrap().starts_with("sample,value\n"));

        // XY Plotter Save -> Plot writes PNG
        let xy = PlotVar::new(vec![(-0.8, -0.5), (0.0, 0.7), (0.8, -0.2)]);
        let mut plotter = XyPlotter::new("XY", xy).with_save_dir(&dir);
        plotter.input(&Event::PointerDown(XyPlotter::star_at(rect)), rect, Fold::Open);
        let req2 = plotter.take_radial_request().expect("xy star menu");
        req2.target.send(CMD_SAVE_PLOT);
        plotter.step(0.016);
        plotter.input(&Event::Key(Key::Enter), rect, Fold::Open);
        let png_path = plotter.last_saved().expect("saved xy png").to_path_buf();
        let bytes = std::fs::read(&png_path).unwrap();
        assert!(bytes.len() > 100 && &bytes[..8] == b"\x89PNG\r\n\x1a\n");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
