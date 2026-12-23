//! Compact time-indexed trend line (`Sparkline`) supporting both Horizontal and Vertical
//! orientation with a time-adjustable `★` star menu (`10 s`, `30 s`, `1 min`, `5 min`, `15 min`, `1 h`),
//! orientation flip, Hold/Live, and Save → Values (`.csv`) / Plot (`.png`).

use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use web_time::Instant;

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
use crate::var::note_change;
use crate::wake::Waker;
use crate::widgets::slider::Orientation;
use crate::text_size::TEXT_SMALL;

const CMD_WIN_10S: &str = "spark.win.10";
const CMD_WIN_30S: &str = "spark.win.30";
const CMD_WIN_1M: &str = "spark.win.60";
const CMD_WIN_5M: &str = "spark.win.300";
const CMD_WIN_15M: &str = "spark.win.900";
const CMD_WIN_1H: &str = "spark.win.3600";
const CMD_FLIP_ORIENT: &str = "spark.flip";
const CMD_HOLD: &str = "spark.hold";
const CMD_SAVE_VALUES: &str = "spark.save.values";
const CMD_SAVE_PLOT: &str = "spark.save.plot";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SparkSaveKind {
    Values,
    Plot,
}

/// Thread-safe ring of timestamped `(t_secs, value)` samples for `Sparkline`.
#[derive(Clone)]
pub struct SparkVar {
    inner: Arc<Mutex<SparkInner>>,
}

struct SparkInner {
    samples: VecDeque<(f64, f32)>,
    capacity: usize,
    start: Instant,
    waker: Option<Waker>,
}

impl SparkVar {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(16);
        Self {
            inner: Arc::new(Mutex::new(SparkInner {
                samples: VecDeque::with_capacity(cap),
                capacity: cap,
                start: Instant::now(),
                waker: None,
            })),
        }
    }

    pub fn with_waker(self, waker: Waker) -> Self {
        if let Ok(mut g) = self.inner.lock() {
            g.waker = Some(waker);
        }
        self
    }

    /// Push a reading stamped with monotonic elapsed seconds since creation.
    pub fn push(&self, value: f32) {
        if let Ok(mut g) = self.inner.lock() {
            let t = g.start.elapsed().as_secs_f64();
            if g.samples.len() >= g.capacity {
                g.samples.pop_front();
            }
            g.samples.push_back((t, value));
            if let Some(w) = &g.waker {
                w.wake();
            }
        }
        note_change();
    }

    /// Push a reading at an explicit timestamp `t_secs` (ideal for playback or tests).
    pub fn push_at(&self, t_secs: f64, value: f32) {
        if let Ok(mut g) = self.inner.lock() {
            if g.samples.len() >= g.capacity {
                g.samples.pop_front();
            }
            g.samples.push_back((t_secs, value));
            if let Some(w) = &g.waker {
                w.wake();
            }
        }
        note_change();
    }

    pub fn snapshot(&self) -> Vec<(f64, f32)> {
        self.inner.lock().map(|g| g.samples.iter().copied().collect()).unwrap_or_default()
    }
}

/// Compact trend line (Horizontal or Vertical) with a time-adjustable `★` star menu.
pub struct Sparkline {
    /// The letters shown when folded to a spine, chosen by the enclosing accordion to be unique among neighbours.
    mark: String,
    title: String,
    data: SparkVar,
    unit: String,
    orientation: Orientation,
    window_secs: f64,
    y_range: Option<(f32, f32)>,
    color: Option<[f32; 3]>,
    held: Option<Vec<(f64, f32)>>,
    menu: RadialVar,
    menu_request: Option<RadialRequest>,
    save_dir: Option<PathBuf>,
    save_prompt: Option<(SparkSaveKind, SaveSheet, Vec<(f64, f32)>)>,
    stamp: Option<(String, f32)>,
    last_saved: Option<PathBuf>,
    last_theme: Cell<Theme>,
}

impl Sparkline {
    pub fn new(title: impl Into<String>, data: SparkVar) -> Self {
        Self {
            mark: String::new(),
            title: title.into(),
            data,
            unit: String::new(),
            orientation: Orientation::Horizontal,
            window_secs: 60.0,
            y_range: None,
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

    pub fn with_orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn with_window_secs(mut self, secs: f64) -> Self {
        if secs.is_finite() && secs > 0.1 {
            self.window_secs = secs;
        }
        self
    }

    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn with_range(mut self, min_y: f32, max_y: f32) -> Self {
        self.y_range = Some((min_y, max_y));
        self
    }

    pub fn with_color(mut self, rgb: [f32; 3]) -> Self {
        self.color = Some(rgb);
        self
    }

    pub fn with_save_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.save_dir = Some(dir.into());
        self
    }

    pub fn window_secs(&self) -> f64 {
        self.window_secs
    }

    pub fn orientation(&self) -> Orientation {
        self.orientation
    }

    pub fn last_saved(&self) -> Option<&FsPath> {
        self.last_saved.as_deref()
    }

    pub fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 15.0, rect.y + 13.0)
    }

    fn format_window(secs: f64) -> String {
        if secs >= 3600.0 {
            format!("{}h", (secs / 3600.0).round() as i64)
        } else if secs >= 60.0 {
            format!("{}m", (secs / 60.0).round() as i64)
        } else {
            format!("{}s", secs.round() as i64)
        }
    }

    fn trace_color(&self, theme: &Theme) -> [f32; 4] {
        self.color.map(|c| [c[0], c[1], c[2], 1.0]).unwrap_or(theme.accent)
    }

    fn visible_samples(&self) -> (Vec<(f64, f32)>, f64, f64) {
        let all = self.held.clone().unwrap_or_else(|| self.data.snapshot());
        let Some(&(t_end, _)) = all.last() else {
            return (Vec::new(), 0.0, self.window_secs);
        };
        let t_start = t_end - self.window_secs;
        let vis: Vec<(f64, f32)> = all.into_iter().filter(|&(t, v)| t >= t_start && v.is_finite()).collect();
        (vis, t_start, t_end)
    }

    fn value_bounds(&self, pts: &[(f64, f32)]) -> (f32, f32) {
        if let Some(r) = self.y_range {
            return r;
        }
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for &(_, v) in pts {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        if !lo.is_finite() || (hi - lo).abs() < 1e-4 {
            (lo.min(0.0), hi.max(1.0))
        } else {
            let pad = (hi - lo) * 0.1;
            (lo - pad, hi + pad)
        }
    }

    fn open_menu(&mut self, at: Vec2) {
        let time_branch = RadialNode::branch(
            "Window",
            vec![
                RadialNode::leaf("10 s", CMD_WIN_10S).with_glyph(glyph::clock),
                RadialNode::leaf("30 s", CMD_WIN_30S).with_glyph(glyph::clock),
                RadialNode::leaf("1 min", CMD_WIN_1M).with_glyph(glyph::clock),
                RadialNode::leaf("5 min", CMD_WIN_5M).with_glyph(glyph::clock),
                RadialNode::leaf("15 min", CMD_WIN_15M).with_glyph(glyph::clock),
                RadialNode::leaf("1 h", CMD_WIN_1H).with_glyph(glyph::clock),
            ],
        )
        .with_glyph(glyph::clock);
        let save_branch = RadialNode::branch(
            "Save",
            vec![
                RadialNode::leaf("Values", CMD_SAVE_VALUES).with_glyph(glyph::graph),
                RadialNode::leaf("Plot", CMD_SAVE_PLOT).with_glyph(glyph::folded_map),
            ],
        )
        .with_glyph(glyph::save);
        let orient_label = match self.orientation {
            Orientation::Horizontal => "Vertical",
            Orientation::Vertical => "Horizontal",
        };
        let hold_label = if self.held.is_some() { "Live" } else { "Hold" };
        let nodes = vec![
            time_branch,
            save_branch,
            RadialNode::leaf(orient_label, CMD_FLIP_ORIENT).with_glyph(glyph::zoom),
            RadialNode::leaf(hold_label, CMD_HOLD).with_glyph(if self.held.is_some() { glyph::play } else { glyph::pause }),
        ];
        self.menu_request = Some(RadialRequest {
            anchor: at,
            title: self.title.clone(),
            nodes,
            target: self.menu.clone(),
        });
    }

    fn act(&mut self, cmd: &str) {
        match cmd {
            CMD_WIN_10S => self.window_secs = 10.0,
            CMD_WIN_30S => self.window_secs = 30.0,
            CMD_WIN_1M => self.window_secs = 60.0,
            CMD_WIN_5M => self.window_secs = 300.0,
            CMD_WIN_15M => self.window_secs = 900.0,
            CMD_WIN_1H => self.window_secs = 3600.0,
            CMD_FLIP_ORIENT => {
                self.orientation = match self.orientation {
                    Orientation::Horizontal => Orientation::Vertical,
                    Orientation::Vertical => Orientation::Horizontal,
                };
            }
            CMD_HOLD => {
                if self.held.is_some() {
                    self.held = None;
                } else {
                    self.held = Some(self.data.snapshot());
                }
            }
            CMD_SAVE_VALUES | CMD_SAVE_PLOT => {
                let kind = if cmd == CMD_SAVE_VALUES { SparkSaveKind::Values } else { SparkSaveKind::Plot };
                let ext = if kind == SparkSaveKind::Values { "csv" } else { "png" };
                let heading = if kind == SparkSaveKind::Values { "Save trend (.csv)" } else { "Save trend (.png)" };
                let dir = base_save_dir(self.save_dir.as_deref());
                let name = default_filename(&self.title, ext, &dir);
                let (vis, _, _) = self.visible_samples();
                self.save_prompt = Some((kind, SaveSheet::new(heading, ext, name), vis));
            }
            _ => {}
        }
    }

    fn draw_body(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme, pts: &[(f64, f32)], t0: f64, t1: f64, for_export: bool) {
        let col = self.trace_color(theme);
        c.fill_rounded_rect(rect, theme.radius, theme.sheet);
        c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
        let title_at = Vec2::new(rect.x + 10.0, rect.y + 13.0); // drawn with the value (`header_row`)

        let right_x = if for_export { rect.right() - 10.0 } else { rect.right() - 30.0 };
        let val_txt = match pts.last() {
            Some(&(_, v)) => {
                if self.unit.is_empty() {
                    format!("{v:.1} · {}", Self::format_window(self.window_secs))
                } else {
                    format!("{v:.1}{} · {}", self.unit, Self::format_window(self.window_secs))
                }
            }
            None => format!("-- · {}", Self::format_window(self.window_secs)),
        };
        let narrow = rect.w < 155.0;
        let plot_bottom_pad = if narrow { 22.0 } else { 8.0 };
        if narrow {
            c.text(FontRole::Mono, &val_txt, Vec2::new(rect.center().x, rect.bottom() - 10.0), TEXT_SMALL, theme.brass, Align::Center);
            crate::pages::header_row(c, &self.title, title_at, theme.accent, "", rect.right() - 10.0, theme.brass);
        } else {
            crate::pages::header_row(c, &self.title, title_at, theme.accent, &val_txt, right_x, theme.brass);
        }

        let plot = Rect::new(rect.x + 9.0, rect.y + 23.0, (rect.w - 18.0).max(10.0), (rect.h - 23.0 - plot_bottom_pad).max(10.0));
        c.fill_rounded_rect(plot, 4.0, theme.desk);
        c.stroke_rounded_rect(plot, 4.0, 0.9, theme.rim);

        let (lo, hi) = self.value_bounds(pts);
        let vspan = (hi - lo).max(1e-4);
        let tspan = (t1 - t0).max(1e-4);

        // Subtle midline guide
        let mid_col = [theme.rim[0], theme.rim[1], theme.rim[2], 0.30];
        match self.orientation {
            Orientation::Horizontal => {
                c.stroke_line(Vec2::new(plot.x, plot.center().y), Vec2::new(plot.right(), plot.center().y), 0.8, mid_col);
            }
            Orientation::Vertical => {
                c.stroke_line(Vec2::new(plot.center().x, plot.y), Vec2::new(plot.center().x, plot.bottom()), 0.8, mid_col);
            }
        }

        c.push_clip(plot);
        if pts.len() >= 2 {
            let mapped: Vec<Vec2> = pts
                .iter()
                .map(|&(t, v)| {
                    let ft = ((t - t0) / tspan).clamp(0.0, 1.0) as f32;
                    let fv = ((v - lo) / vspan).clamp(0.0, 1.0);
                    match self.orientation {
                        Orientation::Horizontal => Vec2::new(plot.x + 3.0 + ft * (plot.w - 6.0), plot.bottom() - 3.0 - fv * (plot.h - 6.0)),
                        Orientation::Vertical => Vec2::new(plot.x + 3.0 + fv * (plot.w - 6.0), plot.bottom() - 3.0 - ft * (plot.h - 6.0)),
                    }
                })
                .collect();
            c.stroke_polyline(&mapped, 1.8, col);
            if let Some(&tip) = mapped.last() {
                c.fill_circle(tip, 2.8, theme.ink);
            }
        }
        c.pop_clip();
    }

    fn commit_save(&mut self, raw: &str, kind: SparkSaveKind, pts: Vec<(f64, f32)>) {
        let ext = if kind == SparkSaveKind::Values { "csv" } else { "png" };
        let path = resolve_save_path(raw, &self.title, ext, self.save_dir.as_deref());
        let short = path.file_name().and_then(|s| s.to_str()).unwrap_or("file").to_string();
        match kind {
            SparkSaveKind::Values => {
                if pts.is_empty() {
                    self.stamp = Some(("Nothing to save".into(), 3.0));
                    return;
                }
                let mut csv = String::with_capacity(32 + pts.len() * 24);
                let _ = writeln!(csv, "time_s,value");
                for (t, v) in &pts {
                    let _ = writeln!(csv, "{t:.3},{v:.5}");
                }
                match write_str_with_parents(&path, &csv) {
                    Ok(()) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved {} pts · {short}", pts.len()), 3.5));
                    }
                    Err(e) => self.stamp = Some((format!("Couldn't save: {e}"), 6.0)),
                }
            }
            SparkSaveKind::Plot => {
                let theme = self.last_theme.get();
                let (w, h) = match self.orientation {
                    Orientation::Horizontal => (380.0, 150.0),
                    Orientation::Vertical => (160.0, 340.0),
                };
                let vp = Vec2::new(w, h);
                let r = Rect::new(0.0, 0.0, w, h);
                let t1 = pts.last().map(|p| p.0).unwrap_or(self.window_secs);
                let t0 = t1 - self.window_secs;
                let mut text = TextEngine::new();
                let mut canvas = MeshCanvas::new(vp, &mut text);
                canvas.fill_rect(r, theme.desk);
                self.draw_body(&mut canvas, r, &theme, &pts, t0, t1, true);
                let fb = Framebuffer::rasterize(&canvas.finish(), (w * 2.0) as u32, (h * 2.0) as u32);
                match save_framebuffer_png(&fb, &path) {
                    Ok(()) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved trend · {short}"), 3.5));
                    }
                    Err(e) => self.stamp = Some((format!("Couldn't save: {e}"), 6.0)),
                }
            }
        }
    }
}

impl Piece for Sparkline {
    fn wordiness(&self) -> f32 {
        0.4 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Chart, self.title.clone())
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn set_mark(&mut self, mark: &str) {
        if self.mark != mark {
            self.mark = mark.to_string();
        }
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        match self.orientation {
            Orientation::Horizontal => "control",
            Orientation::Vertical => "meter_v",
        }
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match (self.orientation, fold) {
            (Orientation::Horizontal, Fold::Open) => Vec2::new(210.0, 74.0),
            (Orientation::Horizontal, Fold::Compact) => Vec2::new(126.0, 50.0),
            (Orientation::Vertical, Fold::Open) => Vec2::new(92.0, 196.0),
            (Orientation::Vertical, Fold::Compact) => Vec2::new(66.0, 124.0),
            (_, Fold::Spine) => Vec2::new(30.0, 34.0),
            (_, Fold::Pip) => Vec2::new(10.0, 10.0),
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
        if let Some((kind, sheet, pts)) = &mut self.save_prompt {
            if let Event::PointerDown(q) = *ev {
                if q.dist(Self::star_at(rect)) <= 12.0 {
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
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) && p.dist(Self::star_at(rect)) <= 12.0 {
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
        let col = self.trace_color(theme);
        let (pts, t0, t1) = self.visible_samples();
        match fold {
            Fold::Pip => c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), col),
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                let first = crate::piece::spine_letters(&self.mark, &self.title);
                c.text(FontRole::Mono, &first, rect.center(), TEXT_SMALL, col, Align::Center);
            }
            Fold::Compact | Fold::Open => {
                self.draw_body(c, rect, theme, &pts, t0, t1, false);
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
    use crate::desk::Desk;
    use crate::testkit::assert_scrunch_safe;

    #[test]
    fn sparkline_adjusts_window_flips_orientation_and_scrunches_safely() {
        let sv = SparkVar::new(128);
        for i in 0..80 {
            sv.push_at(i as f64 * 2.0, 40.0 + (i as f32 * 0.25).sin() * 18.0);
        }
        let mut sp = Sparkline::new("Load", sv.clone()).with_unit("%");
        let rect = Rect::new(0.0, 0.0, 210.0, 74.0);
        sp.input(&Event::PointerDown(Sparkline::star_at(rect)), rect, Fold::Open);
        let req = sp.take_radial_request().expect("star opens window menu");
        req.target.send(CMD_WIN_5M);
        sp.step(0.016);
        assert_eq!(sp.window_secs(), 300.0);

        req.target.send(CMD_FLIP_ORIENT);
        sp.step(0.016);
        assert_eq!(sp.orientation(), Orientation::Vertical);

        let mut desk = Desk::new();
        desk.add(sp);
        desk.add(Sparkline::new("Horiz", sv));
        assert_scrunch_safe(&mut desk);
    }
}
