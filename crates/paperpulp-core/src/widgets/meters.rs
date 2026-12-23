//! Studio & industrial metering pieces:
//! - `BarMeter`: horizontal or vertical segmented/smooth linear bar & progress gauge with optional peak hold
//! - `CabinProgress`: square architectural blueprint progress meter that builds a timber log cabin atop it (0% → 100%)
//! - `DigitalReadout`: 7-segment vector LCD and color-selectable LED digital readout tile with click-to-copy

use lyon::math::point;
use lyon::path::Path as LyonPath;
use lyon::tessellation::FillRule;

use crate::canvas::Canvas;
use crate::clipboard::{self, Copied, CopyTicket};
use crate::geom::{Rect, Vec2};
use crate::motion::Spring;
use crate::piece::{BoundPiece, Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::widgets::controls::LedColor;
use crate::widgets::slider::Orientation;
use crate::text_size::{TEXT_LARGE, TEXT_SMALL};

// ============================================================================
// 1a. BarMeter — Horizontal / Vertical Segmented Linear Bar & Progress Gauge
// ============================================================================

/// Linear bar meter / tank level / progress / VU gauge (horizontal or vertical).
pub struct BarMeter {
    /// The letters shown when folded to a spine, chosen by the enclosing accordion to be unique among neighbours.
    mark: String,
    title: String,
    value: Var<f32>,
    min_val: f32,
    max_val: f32,
    unit: String,
    orientation: Orientation,
    segments: usize,
    warn_high: Option<f32>,
    danger_high: Option<f32>,
    peak_hold: bool,
    color: Option<[f32; 3]>,
    fill: Spring,
    peak: f32,
    peak_ttl: f32,
}

impl BarMeter {
    pub fn new(title: impl Into<String>, value: Var<f32>) -> Self {
        let initial = value.get();
        let norm = (initial / 100.0).clamp(0.0, 1.0);
        Self {
            mark: String::new(),
            title: title.into(),
            value,
            min_val: 0.0,
            max_val: 100.0,
            unit: String::from("%"),
            orientation: Orientation::Horizontal,
            segments: 16,
            warn_high: None,
            danger_high: None,
            peak_hold: false,
            color: None,
            fill: Spring::snappy(norm),
            peak: norm,
            peak_ttl: 0.0,
        }
    }

    /// Preset percentage progress bar (`0..=100 %`, smooth or segmented).
    pub fn percent(title: impl Into<String>, value: Var<f32>) -> Self {
        Self::new(title, value).with_range(0.0, 100.0, "%")
    }

    /// Preset vertical VU / level meter (`0..=100`, green → amber at 70 → red at 88, with peak hold).
    pub fn vu(title: impl Into<String>, value: Var<f32>) -> Self {
        Self::new(title, value)
            .with_orientation(Orientation::Vertical)
            .with_range(0.0, 100.0, "dB")
            .with_segments(14)
            .with_warn_high(70.0)
            .with_danger_high(88.0)
            .with_peak_hold(true)
    }

    pub fn with_orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn with_range(mut self, min_val: f32, max_val: f32, unit: impl Into<String>) -> Self {
        self.min_val = min_val;
        self.max_val = if max_val > min_val { max_val } else { min_val + 1.0 };
        self.unit = unit.into();
        let n = self.norm(self.value.get());
        self.fill = Spring::snappy(n);
        self.peak = n;
        self
    }

    /// Number of discrete bar segments (`0` draws a continuous smooth bar).
    pub fn with_segments(mut self, segments: usize) -> Self {
        self.segments = segments;
        self
    }

    pub fn with_warn_high(mut self, warn: f32) -> Self {
        self.warn_high = Some(warn);
        self
    }

    pub fn with_danger_high(mut self, danger: f32) -> Self {
        self.danger_high = Some(danger);
        self
    }

    pub fn with_peak_hold(mut self, on: bool) -> Self {
        self.peak_hold = on;
        self
    }

    pub fn with_color(mut self, rgb: [f32; 3]) -> Self {
        self.color = Some(rgb);
        self
    }

    fn norm(&self, v: f32) -> f32 {
        if !v.is_finite() {
            return 0.0;
        }
        ((v - self.min_val) / (self.max_val - self.min_val)).clamp(0.0, 1.0)
    }

    fn color_at(&self, frac: f32, theme: &Theme) -> [f32; 4] {
        let v = self.min_val + frac * (self.max_val - self.min_val);
        if self.danger_high.is_some_and(|d| v >= d) {
            return [0.90, 0.22, 0.18, 1.0];
        }
        if self.warn_high.is_some_and(|w| v >= w) {
            return [0.95, 0.68, 0.16, 1.0];
        }
        if let Some(rgb) = self.color {
            [rgb[0], rgb[1], rgb[2], 1.0]
        } else if self.warn_high.is_some() || self.danger_high.is_some() {
            [0.24, 0.78, 0.42, 1.0]
        } else {
            theme.accent
        }
    }
}

impl BoundPiece for BarMeter {
    type Value = f32;
    fn var(&self) -> Var<f32> {
        self.value.clone()
    }
}

impl Piece for BarMeter {
    fn wordiness(&self) -> f32 {
        0.5 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        let v = self.value.get();
        let unit = if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) };
        let d = crate::describe::Description::new(crate::describe::Role::Gauge, self.title.clone())
            .value(format!("{v:.1}{unit}"))
            .numeric(v as f64, self.min_val as f64, self.max_val as f64, 0.0);
        if self.danger_high.is_some_and(|h| v >= h) {
            d.alarm("danger")
        } else if self.warn_high.is_some_and(|h| v >= h) {
            d.alarm("warning")
        } else {
            d
        }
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
            (Orientation::Horizontal, Fold::Open) => Vec2::new(200.0, 62.0),
            (Orientation::Horizontal, Fold::Compact) => Vec2::new(120.0, 44.0),
            (Orientation::Vertical, Fold::Open) => Vec2::new(78.0, 190.0),
            (Orientation::Vertical, Fold::Compact) => Vec2::new(56.0, 120.0),
            (_, Fold::Spine) => Vec2::new(30.0, 34.0),
            (_, Fold::Pip) => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        self.color_at(self.norm(self.value.get()), theme)
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) && matches!(fold, Fold::Spine | Fold::Pip) {
                return Touch::UNFOLD;
            }
        }
        Touch::NONE
    }

    fn step(&mut self, dt: f32) {
        let target = self.norm(self.value.get());
        self.fill.set_target(target);
        self.fill.step(dt);
        if self.peak_hold {
            if target >= self.peak {
                self.peak = target;
                self.peak_ttl = 1.1;
            } else if self.peak_ttl > 0.0 {
                self.peak_ttl = (self.peak_ttl - dt).max(0.0);
            } else {
                self.peak = (self.peak - dt * 0.45).max(target);
            }
        }
    }

    fn next_frame_in(&self) -> f32 {
        if !self.fill.is_settled() {
            return 0.0;
        }
        if self.peak_hold && (self.peak - self.norm(self.value.get())).abs() > 1e-3 {
            return 0.0;
        }
        f32::INFINITY
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let level = self.fill.value.clamp(0.0, 1.0);
        let cur_col = self.color_at(level, theme);
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), cur_col);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                let track = rect.inset(7.0, 14.0);
                if track.w > 3.0 && track.h > 6.0 {
                    c.fill_rounded_rect(track, 2.5, theme.track);
                    let fh = track.h * level;
                    c.fill_rounded_rect(Rect::new(track.x, track.bottom() - fh, track.w, fh), 2.5, cur_col);
                }
                let first = crate::piece::spine_letters(&self.mark, &self.title);
                c.text(FontRole::Mono, &first, Vec2::new(rect.center().x, rect.y + 8.0), TEXT_SMALL, theme.ink_muted, Align::Center);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                let v = self.value.get();
                let readout = if v.is_finite() {
                    if self.unit.is_empty() { format!("{v:.0}") } else { format!("{v:.0} {}", self.unit) }
                } else {
                    String::from("--")
                };

                match self.orientation {
                    Orientation::Horizontal => {
                        crate::pages::header_row(c, &self.title, Vec2::new(rect.x + 10.0, rect.y + 13.0), theme.accent, &readout, rect.right() - 10.0, theme.brass);
                        let bar = Rect::new(rect.x + 10.0, rect.y + 24.0, (rect.w - 20.0).max(8.0), (rect.h - 34.0).clamp(8.0, 26.0));
                        c.fill_rounded_rect(bar, 4.0, theme.desk);
                        c.stroke_rounded_rect(bar, 4.0, 1.0, theme.rim);
                        let inner = bar.inset(2.5, 2.5);
                        if self.segments == 0 {
                            let w = inner.w * level;
                            if w > 0.5 {
                                c.fill_rounded_rect(Rect::new(inner.x, inner.y, w, inner.h), 2.5, cur_col);
                            }
                        } else {
                            let n = self.segments.max(2);
                            let gap = 2.0;
                            let seg_w = ((inner.w - gap * (n as f32 - 1.0)) / n as f32).max(1.5);
                            for i in 0..n {
                                let frac = (i as f32 + 0.5) / n as f32;
                                let lit = (i as f32 + 0.15) / n as f32 <= level;
                                let col = if lit {
                                    self.color_at(frac, theme)
                                } else {
                                    [theme.track[0], theme.track[1], theme.track[2], 0.55]
                                };
                                let x = inner.x + i as f32 * (seg_w + gap);
                                c.fill_rounded_rect(Rect::new(x, inner.y, seg_w, inner.h), 1.5, col);
                            }
                        }
                        if self.peak_hold && self.peak > 0.01 {
                            let px = inner.x + inner.w * self.peak.clamp(0.0, 1.0);
                            c.stroke_line(Vec2::new(px, inner.y), Vec2::new(px, inner.bottom()), 2.0, [0.96, 0.94, 0.88, 0.95]);
                        }
                    }
                    Orientation::Vertical => {
                        c.text(FontRole::Ui, &self.title, Vec2::new(rect.center().x, rect.y + 13.0), TEXT_LARGE, theme.accent, Align::Center);
                        let bar = Rect::new(rect.x + 14.0, rect.y + 24.0, (rect.w - 28.0).max(10.0), (rect.h - 46.0).max(12.0));
                        c.fill_rounded_rect(bar, 4.0, theme.desk);
                        c.stroke_rounded_rect(bar, 4.0, 1.0, theme.rim);
                        let inner = bar.inset(2.5, 2.5);
                        if self.segments == 0 {
                            let h = inner.h * level;
                            if h > 0.5 {
                                c.fill_rounded_rect(Rect::new(inner.x, inner.bottom() - h, inner.w, h), 2.5, cur_col);
                            }
                        } else {
                            let n = self.segments.max(2);
                            let gap = 2.0;
                            let seg_h = ((inner.h - gap * (n as f32 - 1.0)) / n as f32).max(1.5);
                            for i in 0..n {
                                let frac = (i as f32 + 0.5) / n as f32;
                                let lit = (i as f32 + 0.15) / n as f32 <= level;
                                let col = if lit {
                                    self.color_at(frac, theme)
                                } else {
                                    [theme.track[0], theme.track[1], theme.track[2], 0.55]
                                };
                                let y = inner.bottom() - (i as f32 + 1.0) * seg_h - i as f32 * gap;
                                c.fill_rounded_rect(Rect::new(inner.x, y, inner.w, seg_h), 1.5, col);
                            }
                        }
                        if self.peak_hold && self.peak > 0.01 {
                            let py = inner.bottom() - inner.h * self.peak.clamp(0.0, 1.0);
                            c.stroke_line(Vec2::new(inner.x, py), Vec2::new(inner.right(), py), 2.0, [0.96, 0.94, 0.88, 0.95]);
                        }
                        c.text(FontRole::Mono, &readout, Vec2::new(rect.center().x, rect.bottom() - 10.0), TEXT_SMALL, theme.brass, Align::Center);
                    }
                }
            }
        }
    }
}

// ============================================================================
// 1a (bonus). CabinProgress — Multi-Form Architectural Blueprint Progress Meter
// ============================================================================

/// Visual form for `CabinProgress` — selectable by the programmer (`.with_form(...)`)
/// or live by the user via the `★` star menu inside the progress circle / sun.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Default)]
pub enum ProgressForm {
    /// Focus & space yields the full log cabin blueprint; tight squares fold to `Ring`;
    /// wide/tall strips fold to `Horizontal`/`Vertical` blueprint bars.
    #[default]
    Auto,
    /// Full square cyan architectural blueprint building a log cabin piece by piece.
    Cabin,
    /// Compact square blueprint with a completing progress ring that bursts into the golden sun at 100%.
    Ring,
    /// Slim horizontal blueprint bar paired with the progress circle / sun.
    Horizontal,
    /// Slim vertical blueprint column paired with the progress circle / sun.
    Vertical,
}

const CABIN_CMD_AUTO: &str = "cabin.form.auto";
const CABIN_CMD_CABIN: &str = "cabin.form.cabin";
const CABIN_CMD_RING: &str = "cabin.form.ring";
const CABIN_CMD_HORIZ: &str = "cabin.form.horiz";
const CABIN_CMD_VERT: &str = "cabin.form.vert";

/// Multi-form progress meter (`0.0..=1.0`) styled as a wordless cyan architectural blueprint.
///
/// With space and focus (`ProgressForm::Auto` or `Cabin`), it builds a log cabin atop the blueprint:
/// 1. Base stone blocks (one at a time)
/// 2. Stone fireplace & chimney
/// 3. Notched timber logs (one at a time, enclosing the hearth)
/// 4. Timber door
/// 5. Matte gray paned window
/// 6. Pitched gable roof
///
/// A progress circle (above left of the roof in `Cabin`, or anchored inside `Ring` / `Horizontal` / `Vertical`)
/// slowly closes from 0% → 100%, turning into a golden sun at completion while smoke puffs rise and
/// warm firelight glows through the window. Clicking the `★` inside the progress circle opens a radial
/// menu to switch between `Auto`, `Cabin`, `Ring`, `Horiz`, and `Vert` (shrinking or growing its desk footprint).
pub struct CabinProgress {
    title: String,
    progress: Var<f32>,
    shown: Spring,
    smoke_clock: f32,
    form: ProgressForm,
    menu: RadialVar,
    pending_radial: Option<RadialRequest>,
}

impl CabinProgress {
    pub fn new(title: impl Into<String>, progress: Var<f32>) -> Self {
        let p = progress.get().clamp(0.0, 1.0);
        Self {
            title: title.into(),
            progress,
            shown: Spring::tactile(p),
            smoke_clock: 0.0,
            form: ProgressForm::Auto,
            menu: RadialVar::new(),
            pending_radial: None,
        }
    }

    /// Choose the initial display form (`Auto`, `Cabin`, `Ring`, `Horizontal`, or `Vertical`).
    pub fn with_form(mut self, form: ProgressForm) -> Self {
        self.form = form;
        self
    }

    pub fn form(&self) -> ProgressForm {
        self.form
    }

    pub fn set_form(&mut self, form: ProgressForm) {
        if self.form != form {
            self.form = form;
            crate::var::note_change();
        }
    }

    #[inline]
    fn ease_out(t: f32) -> f32 {
        let u = 1.0 - t.clamp(0.0, 1.0);
        1.0 - u * u * u
    }

    /// Blueprint content rect inside the piece card for `Open` / `Compact`.
    fn blueprint_rect(rect: Rect, form: ProgressForm) -> Rect {
        let show_header = rect.h >= 54.0 && rect.w >= 54.0;
        let top = if show_header { 22.0 } else { 5.0 };
        let pad_x = if rect.w >= 54.0 { 7.0 } else { 4.0 };
        let pad_b = if rect.h >= 54.0 { 7.0 } else { 4.0 };
        let avail_w = (rect.w - pad_x * 2.0).max(16.0);
        let avail_h = (rect.h - top - pad_b).max(16.0);
        match form {
            ProgressForm::Cabin | ProgressForm::Ring => {
                let side = avail_w.min(avail_h);
                Rect::new(
                    rect.center().x - side * 0.5,
                    rect.y + top + (avail_h - side) * 0.5,
                    side,
                    side,
                )
            }
            ProgressForm::Horizontal | ProgressForm::Vertical | ProgressForm::Auto => {
                let resolved = Self::resolve_form_for_area(form, avail_w, avail_h);
                match resolved {
                    ProgressForm::Cabin | ProgressForm::Ring => {
                        let side = avail_w.min(avail_h);
                        Rect::new(
                            rect.center().x - side * 0.5,
                            rect.y + top + (avail_h - side) * 0.5,
                            side,
                            side,
                        )
                    }
                    _ => Rect::new(rect.x + pad_x, rect.y + top, avail_w, avail_h),
                }
            }
        }
    }

    fn resolve_form_for_area(form: ProgressForm, w: f32, h: f32) -> ProgressForm {
        let min_d = w.min(h);
        match form {
            ProgressForm::Auto => {
                if w > h * 1.65 && h < 98.0 {
                    ProgressForm::Horizontal
                } else if h > w * 1.65 && w < 98.0 {
                    ProgressForm::Vertical
                } else if min_d < 92.0 {
                    ProgressForm::Ring
                } else {
                    ProgressForm::Cabin
                }
            }
            ProgressForm::Cabin => {
                if min_d < 56.0 {
                    ProgressForm::Ring
                } else {
                    ProgressForm::Cabin
                }
            }
            other => other,
        }
    }

    /// Resolved active form for the given card rectangle.
    pub fn resolved_form(&self, rect: Rect) -> ProgressForm {
        let box_r = Self::blueprint_rect(rect, self.form);
        Self::resolve_form_for_area(self.form, box_r.w, box_r.h)
    }

    /// Center and radius of the progress circle / sun (which also hosts the `★` star menu trigger).
    pub fn circle_slot(&self, rect: Rect) -> (Vec2, f32) {
        let box_r = Self::blueprint_rect(rect, self.form);
        let active = Self::resolve_form_for_area(self.form, box_r.w, box_r.h);
        let s = box_r.min_dim();
        match active {
            ProgressForm::Cabin | ProgressForm::Auto => (
                Vec2::new(box_r.x + s * 0.21, box_r.y + s * 0.21),
                (s * 0.084).clamp(6.5, 15.0),
            ),
            ProgressForm::Ring => (box_r.center(), (s * 0.33).clamp(7.0, 44.0)),
            ProgressForm::Horizontal => {
                let r = (box_r.h * 0.34).clamp(6.0, 14.0);
                (Vec2::new(box_r.right() - r - 6.0, box_r.center().y), r)
            }
            ProgressForm::Vertical => {
                let r = (box_r.w * 0.34).clamp(6.0, 14.0);
                (Vec2::new(box_r.center().x, box_r.y + r + 6.0), r)
            }
        }
    }

    fn open_menu(&mut self, at: Vec2) {
        let petal = |label: &str, cmd: &str, f: ProgressForm, icon: crate::glyph::GlyphFn| {
            let text = if self.form == f { format!("· {label} ·") } else { label.to_string() };
            let g = if self.form == f { crate::glyph::ok } else { icon };
            RadialNode::leaf(text, cmd).with_glyph(g)
        };
        let nodes = vec![
            petal("Auto", CABIN_CMD_AUTO, ProgressForm::Auto, crate::glyph::star),
            petal("Cabin", CABIN_CMD_CABIN, ProgressForm::Cabin, crate::glyph::folded_map),
            petal("Ring", CABIN_CMD_RING, ProgressForm::Ring, crate::glyph::clock),
            petal("Horiz", CABIN_CMD_HORIZ, ProgressForm::Horizontal, crate::glyph::graph),
            petal("Vert", CABIN_CMD_VERT, ProgressForm::Vertical, crate::glyph::thermometer),
        ];
        self.pending_radial = Some(RadialRequest {
            title: self.title.clone(),
            anchor: at,
            nodes,
            target: self.menu.clone(),
        });
    }

    fn draw_blueprint_backdrop(c: &mut dyn Canvas, box_r: Rect) -> Rect {
        const BP_BG: [f32; 4] = [0.06, 0.19, 0.38, 1.0];
        const BP_GRID: [f32; 4] = [0.24, 0.52, 0.78, 0.24];
        const BP_DIM: [f32; 4] = [0.55, 0.78, 0.95, 0.34];

        c.fill_rounded_rect(box_r, 4.0, BP_BG);
        c.push_clip(box_r);

        let step = (box_r.min_dim() / 10.0).clamp(7.0, 18.0);
        let mut gx = box_r.x + step;
        while gx < box_r.right() {
            c.stroke_line(Vec2::new(gx, box_r.y), Vec2::new(gx, box_r.bottom()), 0.7, BP_GRID);
            gx += step;
        }
        let mut gy = box_r.y + step;
        while gy < box_r.bottom() {
            c.stroke_line(Vec2::new(box_r.x, gy), Vec2::new(box_r.right(), gy), 0.7, BP_GRID);
            gy += step;
        }
        let inset = if box_r.min_dim() >= 48.0 { 4.5 } else { 2.5 };
        let frame = box_r.inset(inset, inset);
        c.stroke_rounded_rect(frame, 1.0, 0.85, BP_DIM);
        frame
    }

    /// Draw the completing progress circle (or golden sun at 100%) with the subtle `★` menu star inside.
    fn draw_progress_circle_or_sun(
        &self,
        c: &mut dyn Canvas,
        center: Vec2,
        r: f32,
        p: f32,
        show_ticks: bool,
    ) {
        const BP_DIM: [f32; 4] = [0.55, 0.78, 0.95, 0.38];
        let complete = p >= 0.999;

        if complete {
            c.fill_circle(center, r * 1.48, [1.0, 0.84, 0.28, 0.18]);
            c.fill_circle(center, r * 1.20, [1.0, 0.86, 0.32, 0.28]);
            let rays = 10usize;
            let spin = self.smoke_clock * 0.16;
            for i in 0..rays {
                let a = spin + (i as f32 / rays as f32) * std::f32::consts::TAU;
                let inner = r * 1.12;
                let outer = r * if i % 2 == 0 { 1.56 } else { 1.38 };
                c.stroke_line(
                    Vec2::new(center.x + a.cos() * inner, center.y + a.sin() * inner),
                    Vec2::new(center.x + a.cos() * outer, center.y + a.sin() * outer),
                    (r * 0.14).clamp(1.1, 2.4),
                    [1.0, 0.88, 0.34, 0.92],
                );
            }
            c.fill_circle(center, r * 0.94, [1.0, 0.80, 0.20, 1.0]);
            c.fill_circle(center, r * 0.66, [1.0, 0.94, 0.56, 1.0]);
            c.stroke_circle(center, r * 0.94, 1.0, [0.98, 0.68, 0.12, 0.95]);
            // Subtle warm-ink star inside the golden sun
            if r >= 6.5 {
                let sr = (r * 0.38).clamp(2.8, 6.2);
                crate::widgets::gauge::draw_star(c, center, sr, [0.42, 0.22, 0.04, 0.78]);
            }
        } else {
            // Subtle dark recessed interior + blueprint guide ring
            c.fill_circle(center, r, [0.04, 0.13, 0.27, 0.55]);
            c.stroke_circle(center, r, (r * 0.09).clamp(0.9, 1.8), BP_DIM);
            if show_ticks && r >= 11.0 {
                for q in 0..4 {
                    let a = -std::f32::consts::FRAC_PI_2 + q as f32 * std::f32::consts::FRAC_PI_2;
                    let i_r = r * 0.78;
                    let o_r = r * 0.98;
                    c.stroke_line(
                        Vec2::new(center.x + a.cos() * i_r, center.y + a.sin() * i_r),
                        Vec2::new(center.x + a.cos() * o_r, center.y + a.sin() * o_r),
                        0.9,
                        BP_DIM,
                    );
                }
            }
            if p > 0.002 {
                let segs = ((p * 44.0).ceil() as usize).clamp(2, 44);
                let mut arc = Vec::with_capacity(segs + 1);
                for i in 0..=segs {
                    let frac = i as f32 / segs as f32;
                    let a = -std::f32::consts::FRAC_PI_2 + frac * p * std::f32::consts::TAU;
                    arc.push(Vec2::new(center.x + a.cos() * r, center.y + a.sin() * r));
                }
                let sw = (r * 0.20).clamp(1.7, 4.2);
                c.stroke_polyline(&arc, sw, [0.90, 0.97, 1.0, 0.96]);
                if let Some(&tip) = arc.last() {
                    c.fill_circle(tip, (sw * 0.62).clamp(1.4, 3.0), [0.98, 0.99, 1.0, 1.0]);
                }
            }
            // Subtle star inside the progress circle indicating the form menu
            if r >= 6.5 {
                let sr = (r * 0.36).clamp(2.6, 6.0);
                crate::widgets::gauge::draw_star(c, center, sr, [0.78, 0.91, 1.0, 0.72]);
            }
        }
    }

    fn draw_cabin_form(&self, c: &mut dyn Canvas, box_r: Rect, p: f32) {
        const BP_LINE: [f32; 4] = [0.68, 0.86, 0.98, 0.52];
        const BP_DIM: [f32; 4] = [0.55, 0.78, 0.95, 0.34];

        let complete = p >= 0.999;
        let frame = Self::draw_blueprint_backdrop(c, box_r);

        // Cabin layout geometry inside the square blueprint
        let s = box_r.min_dim();
        let cx = box_r.center().x;
        let ground_y = box_r.bottom() - s * 0.13;
        let wall_w = s * 0.62;
        let base_h = (s * 0.062).max(4.0);
        let log_area_h = s * 0.295;
        let wall_h = base_h + log_area_h;
        let wall_l = cx - wall_w * 0.5;
        let wall_r = cx + wall_w * 0.5;
        let base_top = ground_y - base_h;
        let eave_y = ground_y - wall_h;
        let peak_y = eave_y - s * 0.22;
        let eave_over = s * 0.09;

        // Fireplace & stone chimney tucked inside the right end of the cabin so the logs & roof
        // completely enclose the hearth while the stone chimney rises cleanly above the roof slope
        let fp_w = s * 0.14;
        let fp_h = log_area_h * 0.56;
        let fp_x = wall_r - fp_w - s * 0.02;
        let chim_w = s * 0.092;
        let chim_x = fp_x + (fp_w - chim_w) * 0.5;
        let chim_top = peak_y + s * 0.005;

        // Subtle blueprint architectural silhouette guidelines
        c.stroke_line(
            Vec2::new(frame.x + 6.0, ground_y),
            Vec2::new(frame.right() - 6.0, ground_y),
            0.9,
            BP_LINE,
        );
        c.stroke_rounded_rect(Rect::new(wall_l, eave_y, wall_w, wall_h), 0.5, 0.85, BP_LINE);
        c.stroke_line(Vec2::new(wall_l - eave_over, eave_y), Vec2::new(cx, peak_y), 0.85, BP_LINE);
        c.stroke_line(Vec2::new(wall_r + eave_over, eave_y), Vec2::new(cx, peak_y), 0.85, BP_LINE);
        c.stroke_rounded_rect(Rect::new(fp_x, base_top - fp_h, fp_w, fp_h), 0.5, 0.7, BP_DIM);
        c.stroke_rounded_rect(
            Rect::new(chim_x, chim_top, chim_w, (base_top - fp_h - chim_top).max(4.0)),
            0.5,
            0.7,
            BP_DIM,
        );
        let door_w = wall_w * 0.23;
        let door_h = log_area_h * 0.74;
        let door_r = Rect::new(wall_l + wall_w * 0.15, base_top - door_h, door_w, door_h);
        let win_s = (wall_w * 0.25).max(8.0);
        let win_r = Rect::new(wall_r - wall_w * 0.39, eave_y + log_area_h * 0.21, win_s, win_s);
        c.stroke_rounded_rect(door_r, 0.5, 0.65, BP_DIM);
        c.stroke_rounded_rect(win_r, 0.5, 0.65, BP_DIM);

        // Above-left of roof: progress circle → golden sun with `★` inside
        let sun_c = Vec2::new(box_r.x + s * 0.21, box_r.y + s * 0.21);
        let sun_r = (s * 0.084).clamp(6.5, 15.0);
        self.draw_progress_circle_or_sun(c, sun_c, sun_r, p, false);

        // --- Stage 1 (0.00..0.18): Foundation base blocks — ONE BLOCK AT A TIME ---
        let base_t = (p / 0.18).clamp(0.0, 1.0);
        if base_t > 0.001 {
            let blocks = 6usize;
            let total_w = wall_w + s * 0.06;
            let start_x = wall_l - s * 0.03;
            let bw = total_w / blocks as f32;
            let exact = base_t * blocks as f32;
            for i in 0..blocks {
                let k = (exact - i as f32).clamp(0.0, 1.0);
                if k <= 0.01 {
                    break;
                }
                let ease = Self::ease_out(k);
                let drop = (1.0 - ease) * (s * 0.085);
                let a = (k * 2.4).min(1.0);
                let shade = if i % 2 == 0 {
                    [0.54, 0.52, 0.48, a]
                } else {
                    [0.45, 0.44, 0.41, a]
                };
                let sr = Rect::new(start_x + i as f32 * bw + 0.7, base_top - drop, bw - 1.4, base_h);
                c.fill_rounded_rect(sr, 1.6, shade);
                c.stroke_line(
                    Vec2::new(sr.x + 1.5, sr.y + 1.0),
                    Vec2::new(sr.right() - 1.5, sr.y + 1.0),
                    0.8,
                    [0.72, 0.70, 0.66, a * 0.65],
                );
                c.stroke_rounded_rect(sr, 1.6, 0.8, [0.22, 0.21, 0.19, a * 0.92]);
            }
        }

        // --- Stage 2 (0.18..0.34): Stone fireplace & chimney stack ---
        let masonry_t = ((p - 0.18) / 0.16).clamp(0.0, 1.0);
        if masonry_t > 0.001 {
            let fp_k = (masonry_t / 0.38).clamp(0.0, 1.0);
            if fp_k > 0.01 {
                let ease = Self::ease_out(fp_k);
                let cur_h = fp_h * ease;
                let fp_r = Rect::new(fp_x, base_top - cur_h, fp_w, cur_h);
                c.fill_rounded_rect(fp_r, 1.5, [0.47, 0.44, 0.40, 1.0]);
                c.stroke_rounded_rect(fp_r, 1.5, 0.9, [0.22, 0.20, 0.18, 0.95]);
                if fp_k > 0.55 {
                    let mid_y = fp_r.center().y;
                    c.stroke_line(
                        Vec2::new(fp_r.x + 1.0, mid_y),
                        Vec2::new(fp_r.right() - 1.0, mid_y),
                        0.7,
                        [0.26, 0.24, 0.21, 0.7],
                    );
                    let fb_w = (fp_w * 0.48).max(4.0);
                    let fb_h = (fp_h * 0.44).max(4.0);
                    let fb = Rect::new(fp_r.center().x - fb_w * 0.5, base_top - fb_h - 1.0, fb_w, fb_h);
                    let fb_col = if complete { [0.95, 0.52, 0.14, 1.0] } else { [0.16, 0.15, 0.16, 1.0] };
                    c.fill_rounded_rect(fb, 1.5, fb_col);
                    c.stroke_rounded_rect(fb, 1.5, 0.7, [0.24, 0.22, 0.20, 0.9]);
                }
            }

            let shaft_t = ((masonry_t - 0.35) / 0.65).clamp(0.0, 1.0);
            if shaft_t > 0.001 {
                let shaft_bot = base_top - fp_h;
                let shaft_h = (shaft_bot - chim_top).max(8.0);
                let courses = 6usize;
                let ch = shaft_h / courses as f32;
                let exact = shaft_t * courses as f32;
                for i in 0..courses {
                    let k = (exact - i as f32).clamp(0.0, 1.0);
                    if k <= 0.01 {
                        break;
                    }
                    let ease = Self::ease_out(k);
                    let drop = (1.0 - ease) * (s * 0.06);
                    let a = (k * 2.4).min(1.0);
                    let cy = shaft_bot - (i as f32 + 1.0) * ch - drop;
                    let col = if i % 2 == 0 {
                        [0.50, 0.46, 0.42, a]
                    } else {
                        [0.43, 0.40, 0.37, a]
                    };
                    let cr = Rect::new(chim_x, cy + 0.3, chim_w, (ch - 0.6).max(1.5));
                    c.fill_rounded_rect(cr, 1.0, col);
                    c.stroke_rounded_rect(cr, 1.0, 0.75, [0.22, 0.20, 0.18, a * 0.92]);
                }
                if shaft_t > 0.94 {
                    let cap = Rect::new(chim_x - 1.8, chim_top - 2.6, chim_w + 3.6, 2.8);
                    c.fill_rounded_rect(cap, 0.8, [0.36, 0.34, 0.31, 1.0]);
                    c.stroke_rounded_rect(cap, 0.8, 0.7, [0.18, 0.17, 0.16, 0.95]);
                }
            }
        }

        // --- Stage 3 (0.34..0.68): Notched timber logs — ONE LOG AT A TIME ---
        let courses = 7usize;
        let log_t = ((p - 0.34) / 0.34).clamp(0.0, 1.0);
        let log_h = log_area_h / courses as f32;
        if log_t > 0.001 {
            let exact = log_t * courses as f32;
            let overhang = s * 0.045;
            let total_w = wall_w + overhang * 2.0;
            let lx = wall_l - overhang;
            for i in 0..courses {
                let k = (exact - i as f32).clamp(0.0, 1.0);
                if k <= 0.01 {
                    break;
                }
                let ease = Self::ease_out(k);
                let drop = (1.0 - ease) * (s * 0.075);
                let a = (k * 2.5).min(1.0);
                let ly = base_top - (i as f32 + 1.0) * log_h - drop;
                let wood = if i % 2 == 0 {
                    [0.58, 0.34, 0.18, a]
                } else {
                    [0.50, 0.28, 0.15, a]
                };
                let log_r = Rect::new(lx, ly + 0.4, total_w, (log_h - 0.8).max(1.8));
                c.fill_rounded_rect(log_r, log_h * 0.36, wood);
                c.stroke_line(
                    Vec2::new(log_r.x + 2.5, log_r.y + 1.1),
                    Vec2::new(log_r.right() - 2.5, log_r.y + 1.1),
                    0.9,
                    [0.75, 0.49, 0.29, a * 0.65],
                );
                c.stroke_rounded_rect(log_r, log_h * 0.36, 0.75, [0.24, 0.13, 0.07, a * 0.88]);
                let nr = (log_h * 0.38).max(1.5);
                let grain = [0.76, 0.56, 0.36, a];
                let ring = [0.26, 0.14, 0.07, a * 0.92];
                c.fill_circle(Vec2::new(wall_l - overhang * 0.35, log_r.center().y), nr, grain);
                c.stroke_circle(Vec2::new(wall_l - overhang * 0.35, log_r.center().y), nr, 0.7, ring);
                c.fill_circle(Vec2::new(wall_r + overhang * 0.35, log_r.center().y), nr, grain);
                c.stroke_circle(Vec2::new(wall_r + overhang * 0.35, log_r.center().y), nr, 0.7, ring);
            }
        }

        // --- Stage 4 (0.68..0.76): Framed timber door ---
        let door_t = ((p - 0.68) / 0.08).clamp(0.0, 1.0);
        if door_t > 0.01 {
            let ease = Self::ease_out(door_t);
            let cur_h = door_r.h * ease;
            let dr = Rect::new(door_r.x, door_r.bottom() - cur_h, door_r.w, cur_h);
            c.fill_rounded_rect(dr, 1.4, [0.34, 0.20, 0.11, 1.0]);
            if door_t > 0.45 {
                c.stroke_line(
                    Vec2::new(dr.center().x, dr.y + 1.5),
                    Vec2::new(dr.center().x, dr.bottom() - 1.5),
                    0.75,
                    [0.21, 0.12, 0.06, 0.85],
                );
            }
            c.stroke_rounded_rect(dr, 1.4, 1.25, [0.78, 0.60, 0.36, 1.0]);
            if door_t > 0.7 {
                c.fill_circle(Vec2::new(dr.right() - 3.5, dr.center().y + 1.0), 1.6, [0.92, 0.78, 0.35, 1.0]);
            }
        }

        // --- Stage 5 (0.76..0.84): Gray paned window (turns warm glowing at 100%) ---
        let win_t = ((p - 0.76) / 0.08).clamp(0.0, 1.0);
        if win_t > 0.01 {
            let ease = Self::ease_out(win_t);
            let cur_s = (win_r.w * ease).max(3.0);
            let wr = Rect::new(
                win_r.center().x - cur_s * 0.5,
                win_r.center().y - cur_s * 0.5,
                cur_s,
                cur_s,
            );
            if complete {
                c.fill_rounded_rect(wr.inset(-3.0, -3.0), 3.5, [1.0, 0.78, 0.28, 0.28]);
                c.fill_rounded_rect(wr, 1.2, [1.0, 0.84, 0.38, 1.0]);
                c.fill_rounded_rect(wr.inset(2.0, 2.0), 1.0, [1.0, 0.94, 0.64, 0.78]);
            } else {
                c.fill_rounded_rect(wr, 1.2, [0.46, 0.50, 0.54, 1.0]);
                if win_t > 0.5 {
                    c.stroke_line(
                        Vec2::new(wr.x + 2.5, wr.bottom() - 2.5),
                        Vec2::new(wr.right() - 2.5, wr.y + 2.5),
                        1.0,
                        [0.64, 0.68, 0.72, 0.55],
                    );
                }
            }
            let trim = [0.28, 0.16, 0.09, 1.0];
            c.stroke_rounded_rect(wr, 1.2, 1.35, trim);
            c.stroke_line(Vec2::new(wr.center().x, wr.y), Vec2::new(wr.center().x, wr.bottom()), 1.0, trim);
            c.stroke_line(Vec2::new(wr.x, wr.center().y), Vec2::new(wr.right(), wr.center().y), 1.0, trim);
            if win_t > 0.6 {
                c.fill_rect(Rect::new(wr.x - 1.5, wr.bottom(), wr.w + 3.0, 2.0), [0.76, 0.58, 0.36, 1.0]);
            }
        }

        // --- Stage 6 (0.84..0.995): Gable end & pitched cedar-shake roof ---
        let roof_t = ((p - 0.84) / 0.155).clamp(0.0, 1.0);
        if roof_t > 0.01 {
            let ease = Self::ease_out(roof_t);
            let cur_peak_y = eave_y - (eave_y - peak_y) * ease;
            let mut pb = LyonPath::builder();
            pb.begin(point(wall_l - eave_over * 0.6, eave_y + 1.2));
            pb.line_to(point(cx, cur_peak_y));
            pb.line_to(point(wall_r + eave_over * 0.6, eave_y + 1.2));
            pb.close();
            c.fill_path(&pb.build(), FillRule::NonZero, [0.46, 0.25, 0.13, 1.0]);

            let gable_logs = 4usize;
            for g in 1..=gable_logs {
                let frac = g as f32 / (gable_logs as f32 + 0.5);
                if frac < ease {
                    let gy = eave_y - (eave_y - peak_y) * frac;
                    let half = (wall_w * 0.5) * (1.0 - frac);
                    if half > 2.0 {
                        c.stroke_line(
                            Vec2::new(cx - half, gy),
                            Vec2::new(cx + half, gy),
                            1.15,
                            [0.26, 0.14, 0.08, 0.78],
                        );
                    }
                }
            }

            let roof_col = [0.30, 0.18, 0.11, 1.0];
            let trim_col = [0.80, 0.62, 0.40, 1.0];
            let left_eave = Vec2::new(wall_l - eave_over, eave_y + 1.5);
            let right_eave = Vec2::new(wall_r + eave_over, eave_y + 1.5);
            let apex = Vec2::new(cx, cur_peak_y);
            c.stroke_line(left_eave, apex, 4.6, roof_col);
            c.stroke_line(right_eave, apex, 4.6, roof_col);
            c.stroke_line(left_eave, apex, 1.5, trim_col);
            c.stroke_line(right_eave, apex, 1.5, trim_col);
        }

        // --- At 100%: Curling woodsmoke puffs rising from the chimney ---
        if complete {
            for i in 0..4 {
                let phase = (self.smoke_clock * 0.45 + i as f32 / 4.0).fract();
                let sx = chim_x + chim_w * 0.5 + (phase * 5.2).sin() * 3.8 + phase * 7.5;
                let sy = chim_top - 4.5 - phase * (s * 0.17);
                let sr = (2.4 + phase * 4.4).max(1.8);
                let alpha = (1.0 - phase) * 0.74;
                c.fill_circle(Vec2::new(sx, sy), sr, [0.92, 0.95, 0.98, alpha]);
            }
        }

        c.pop_clip();
        c.stroke_rounded_rect(box_r, 4.0, 1.1, [0.46, 0.72, 0.92, 0.75]);
    }

    fn draw_ring_form(&self, c: &mut dyn Canvas, box_r: Rect, p: f32) {
        let _frame = Self::draw_blueprint_backdrop(c, box_r);
        let r = (box_r.min_dim() * 0.33).clamp(7.0, 44.0);
        self.draw_progress_circle_or_sun(c, box_r.center(), r, p, true);
        c.pop_clip();
        c.stroke_rounded_rect(box_r, 4.0, 1.1, [0.46, 0.72, 0.92, 0.75]);
    }

    fn draw_horizontal_form(&self, c: &mut dyn Canvas, box_r: Rect, p: f32) {
        let _frame = Self::draw_blueprint_backdrop(c, box_r);
        let complete = p >= 0.999;
        let cr = (box_r.h * 0.34).clamp(6.0, 14.0);
        let circle_c = Vec2::new(box_r.right() - cr - 6.0, box_r.center().y);

        // Blueprint linear track on the left
        let track_r_x = (circle_c.x - cr - 7.0).max(box_r.x + 16.0);
        let track_h = (box_r.h * 0.44).clamp(8.0, 18.0);
        let track = Rect::new(
            box_r.x + 7.0,
            box_r.center().y - track_h * 0.5,
            (track_r_x - (box_r.x + 7.0)).max(8.0),
            track_h,
        );
        c.fill_rounded_rect(track, 3.0, [0.03, 0.11, 0.24, 0.92]);
        c.stroke_rounded_rect(track, 3.0, 1.0, [0.58, 0.80, 0.96, 0.55]);

        let inner = track.inset(2.0, 2.0);
        let fill_w = inner.w * p;
        if fill_w > 1.0 {
            let col = if complete {
                [1.0, 0.82, 0.28, 1.0]
            } else {
                [0.72, 0.46, 0.24, 1.0]
            };
            let hi = if complete {
                [1.0, 0.95, 0.65, 0.75]
            } else {
                [0.88, 0.66, 0.40, 0.7]
            };
            let fr = Rect::new(inner.x, inner.y, fill_w, inner.h);
            c.fill_rounded_rect(fr, 2.0, col);
            c.stroke_line(
                Vec2::new(fr.x + 1.5, fr.y + 1.2),
                Vec2::new(fr.right() - 1.5, fr.y + 1.2),
                1.0,
                hi,
            );
        }

        // Subtle drafting tick marks along the track
        for q in 1..4 {
            let tx = inner.x + inner.w * (q as f32 * 0.25);
            c.stroke_line(
                Vec2::new(tx, track.y + 1.0),
                Vec2::new(tx, track.bottom() - 1.0),
                0.7,
                [0.58, 0.80, 0.96, 0.28],
            );
        }

        self.draw_progress_circle_or_sun(c, circle_c, cr, p, false);
        c.pop_clip();
        c.stroke_rounded_rect(box_r, 4.0, 1.1, [0.46, 0.72, 0.92, 0.75]);
    }

    fn draw_vertical_form(&self, c: &mut dyn Canvas, box_r: Rect, p: f32) {
        let _frame = Self::draw_blueprint_backdrop(c, box_r);
        let complete = p >= 0.999;
        let cr = (box_r.w * 0.34).clamp(6.0, 14.0);
        let circle_c = Vec2::new(box_r.center().x, box_r.y + cr + 6.0);

        let track_top = (circle_c.y + cr + 7.0).min(box_r.bottom() - 16.0);
        let track_w = (box_r.w * 0.46).clamp(8.0, 18.0);
        let track = Rect::new(
            box_r.center().x - track_w * 0.5,
            track_top,
            track_w,
            (box_r.bottom() - 7.0 - track_top).max(8.0),
        );
        c.fill_rounded_rect(track, 3.0, [0.03, 0.11, 0.24, 0.92]);
        c.stroke_rounded_rect(track, 3.0, 1.0, [0.58, 0.80, 0.96, 0.55]);

        let inner = track.inset(2.0, 2.0);
        let fill_h = inner.h * p;
        if fill_h > 1.0 {
            let col = if complete {
                [1.0, 0.82, 0.28, 1.0]
            } else {
                [0.72, 0.46, 0.24, 1.0]
            };
            let hi = if complete {
                [1.0, 0.95, 0.65, 0.75]
            } else {
                [0.88, 0.66, 0.40, 0.7]
            };
            let fr = Rect::new(inner.x, inner.bottom() - fill_h, inner.w, fill_h);
            c.fill_rounded_rect(fr, 2.0, col);
            c.stroke_line(
                Vec2::new(fr.x + 1.2, fr.y + 1.5),
                Vec2::new(fr.x + 1.2, fr.bottom() - 1.5),
                1.0,
                hi,
            );
        }

        for q in 1..4 {
            let ty = inner.y + inner.h * (q as f32 * 0.25);
            c.stroke_line(
                Vec2::new(track.x + 1.0, ty),
                Vec2::new(track.right() - 1.0, ty),
                0.7,
                [0.58, 0.80, 0.96, 0.28],
            );
        }

        self.draw_progress_circle_or_sun(c, circle_c, cr, p, false);
        c.pop_clip();
        c.stroke_rounded_rect(box_r, 4.0, 1.1, [0.46, 0.72, 0.92, 0.75]);
    }
}

impl BoundPiece for CabinProgress {
    type Value = f32;
    fn var(&self) -> Var<f32> {
        self.progress.clone()
    }
}

impl Piece for CabinProgress {
    fn wordiness(&self) -> f32 {
        0.5 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        let p = self.progress.get().clamp(0.0, 1.0);
        let value = if p >= 0.999 { "done".to_string() } else { format!("{:.0} percent", p * 100.0) };
        crate::describe::Description::new(crate::describe::Role::Gauge, self.title.clone()).value(value).numeric(p as f64, 0.0, 1.0, 0.0)
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        match self.form {
            ProgressForm::Auto | ProgressForm::Cabin => "dial",
            ProgressForm::Ring | ProgressForm::Horizontal | ProgressForm::Vertical => "control",
        }
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match self.form {
            ProgressForm::Auto | ProgressForm::Cabin => match fold {
                Fold::Open => Vec2::new(196.0, 196.0),
                Fold::Compact => Vec2::new(112.0, 112.0),
                Fold::Spine => Vec2::new(32.0, 34.0),
                Fold::Pip => Vec2::new(10.0, 10.0),
            },
            ProgressForm::Ring => match fold {
                Fold::Open => Vec2::new(76.0, 76.0),
                Fold::Compact => Vec2::new(54.0, 54.0),
                Fold::Spine => Vec2::new(30.0, 30.0),
                Fold::Pip => Vec2::new(10.0, 10.0),
            },
            ProgressForm::Horizontal => match fold {
                Fold::Open => Vec2::new(168.0, 46.0),
                Fold::Compact => Vec2::new(108.0, 36.0),
                Fold::Spine => Vec2::new(30.0, 26.0),
                Fold::Pip => Vec2::new(10.0, 10.0),
            },
            ProgressForm::Vertical => match fold {
                Fold::Open => Vec2::new(48.0, 148.0),
                Fold::Compact => Vec2::new(36.0, 94.0),
                Fold::Spine => Vec2::new(26.0, 30.0),
                Fold::Pip => Vec2::new(10.0, 10.0),
            },
        }
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        if self.progress.get() >= 0.999 {
            [1.0, 0.80, 0.22, 1.0]
        } else {
            [0.24, 0.56, 0.88, 1.0]
        }
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Space | Key::Enter => {
                if matches!(fold, Fold::Spine | Fold::Pip) {
                    return Touch::UNFOLD;
                }
                let (c, _) = self.circle_slot(rect);
                self.open_menu(c);
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Spine | Fold::Pip) {
                    return Touch::UNFOLD;
                }
                let (center, r) = self.circle_slot(rect);
                let hit_r = (r + 5.0).max(14.0);
                if (p.x - center.x).hypot(p.y - center.y) <= hit_r {
                    self.open_menu(center);
                    return Touch::CONSUMED;
                }
            }
        }
        Touch::NONE
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.pending_radial.take()
    }

    fn step(&mut self, dt: f32) {
        while let Some(cmd) = self.menu.take() {
            match cmd.as_str() {
                CABIN_CMD_AUTO => self.set_form(ProgressForm::Auto),
                CABIN_CMD_CABIN => self.set_form(ProgressForm::Cabin),
                CABIN_CMD_RING => self.set_form(ProgressForm::Ring),
                CABIN_CMD_HORIZ => self.set_form(ProgressForm::Horizontal),
                CABIN_CMD_VERT => self.set_form(ProgressForm::Vertical),
                _ => {}
            }
        }
        let p = self.progress.get().clamp(0.0, 1.0);
        self.shown.set_target(p);
        self.shown.step(dt);
        if p >= 0.999 {
            self.smoke_clock += dt;
        }
    }

    fn next_frame_in(&self) -> f32 {
        if !self.shown.is_settled() {
            return 0.0;
        }
        if self.progress.get() >= 0.999 {
            // The chimney smoke is decoration: breathe, so it rests when the window isn't focused.
            return crate::motion::BREATH_FRAME;
        }
        f32::INFINITY
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let p = self.shown.value.clamp(0.0, 1.0);
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), self.indicator_color(theme));
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, [0.06, 0.19, 0.38, 1.0]);
                c.stroke_rounded_rect(rect, 6.0, 1.1, [0.55, 0.78, 0.95, 0.8]);
                let cx = rect.center().x;
                let by = rect.bottom() - 8.0;
                if matches!(self.form, ProgressForm::Ring) {
                    self.draw_progress_circle_or_sun(c, rect.center(), (rect.min_dim() * 0.32).max(5.0), p, false);
                } else {
                    c.fill_rect(Rect::new(cx - 7.0, by - 7.0, 14.0, 7.0), [0.58, 0.34, 0.18, 1.0]);
                    c.stroke_line(Vec2::new(cx - 9.0, by - 7.0), Vec2::new(cx, by - 14.0), 2.0, [0.80, 0.62, 0.40, 1.0]);
                    c.stroke_line(Vec2::new(cx + 9.0, by - 7.0), Vec2::new(cx, by - 14.0), 2.0, [0.80, 0.62, 0.40, 1.0]);
                }
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                if rect.h >= 54.0 && rect.w >= 54.0 {
                    c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 9.0, rect.y + 13.0), TEXT_LARGE, theme.accent, Align::Left);
                }
                let box_r = Self::blueprint_rect(rect, self.form);
                let active = Self::resolve_form_for_area(self.form, box_r.w, box_r.h);
                match active {
                    ProgressForm::Cabin | ProgressForm::Auto => self.draw_cabin_form(c, box_r, p),
                    ProgressForm::Ring => self.draw_ring_form(c, box_r, p),
                    ProgressForm::Horizontal => self.draw_horizontal_form(c, box_r, p),
                    ProgressForm::Vertical => self.draw_vertical_form(c, box_r, p),
                }
            }
        }
    }
}

// ============================================================================
// 1b. DigitalReadout — 7-Segment Vector LCD & Color-Selectable LED Tile
// ============================================================================

/// Hardware display style for `DigitalReadout`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum DisplayStyle {
    /// Classic reflective olive-grey LCD glass with dark segments and faint unlit ghosts.
    Lcd,
    /// Smoked black LED bezel with glowing segments in a stock `LedColor`.
    Led(LedColor),
    /// Smoked black LED bezel with custom linear RGB glowing segments.
    LedRgb([f32; 3]),
}

/// High-contrast 7-segment digital readout tile (LCD or color-selectable LED),
/// with optional unit, trend arrow, and click-to-copy.
pub struct DigitalReadout {
    title: String,
    value: Var<f32>,
    unit: String,
    decimals: usize,
    min_digits: usize,
    style: DisplayStyle,
    show_trend: bool,
    last_val: f32,
    trend_dir: i8,
    copy_ticket: Option<CopyTicket>,
    stamp: Option<(String, f32)>,
}

impl DigitalReadout {
    pub fn new(title: impl Into<String>, value: Var<f32>) -> Self {
        let initial = value.get();
        Self {
            title: title.into(),
            value,
            unit: String::new(),
            decimals: 1,
            min_digits: 4,
            style: DisplayStyle::Lcd,
            show_trend: false,
            last_val: initial,
            trend_dir: 0,
            copy_ticket: None,
            stamp: None,
        }
    }

    /// Preset classic reflective olive-grey 7-segment LCD readout.
    pub fn lcd(title: impl Into<String>, value: Var<f32>) -> Self {
        Self::new(title, value).with_style(DisplayStyle::Lcd)
    }

    /// Preset glowing color-selectable 7-segment LED readout.
    pub fn led(title: impl Into<String>, color: LedColor, value: Var<f32>) -> Self {
        Self::new(title, value).with_style(DisplayStyle::Led(color))
    }

    pub fn with_style(mut self, style: DisplayStyle) -> Self {
        self.style = style;
        self
    }

    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn with_decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals.min(4);
        self
    }

    pub fn with_digits(mut self, min_digits: usize) -> Self {
        self.min_digits = min_digits.clamp(1, 8);
        self
    }

    pub fn with_trend(mut self, on: bool) -> Self {
        self.show_trend = on;
        self
    }

    pub fn formatted(&self) -> String {
        let v = self.value.get();
        if !v.is_finite() {
            return "-".repeat(self.min_digits.max(2));
        }
        format!("{:.*}", self.decimals, v)
    }

    fn copy_now(&mut self) {
        let txt = if self.unit.is_empty() {
            self.formatted()
        } else {
            format!("{} {}", self.formatted(), self.unit)
        };
        self.copy_ticket = Some(clipboard::copy(txt));
    }

    fn palette(&self) -> ([f32; 4], [f32; 4], [f32; 4], bool) {
        // Returns (glass_bg, lit_seg, ghost_seg, glow)
        match self.style {
            DisplayStyle::Lcd => (
                [0.54, 0.59, 0.48, 1.0],
                [0.08, 0.10, 0.08, 0.96],
                [0.44, 0.49, 0.39, 0.42],
                false,
            ),
            DisplayStyle::Led(col) => {
                let rgb = col.rgba();
                (
                    [0.04, 0.04, 0.05, 1.0],
                    [rgb[0], rgb[1], rgb[2], 1.0],
                    [rgb[0] * 0.14, rgb[1] * 0.14, rgb[2] * 0.14, 0.55],
                    true,
                )
            }
            DisplayStyle::LedRgb(rgb) => (
                [0.04, 0.04, 0.05, 1.0],
                [rgb[0], rgb[1], rgb[2], 1.0],
                [rgb[0] * 0.14, rgb[1] * 0.14, rgb[2] * 0.14, 0.55],
                true,
            ),
        }
    }

    /// 7-segment bitmask: bit 0=A(top), 1=B(tr), 2=C(br), 3=D(bot), 4=E(bl), 5=F(tl), 6=G(mid).
    fn seg_mask(ch: char) -> u8 {
        match ch {
            '0' => 0b011_1111,
            '1' => 0b000_0110,
            '2' => 0b101_1011,
            '3' => 0b100_1111,
            '4' => 0b110_0110,
            '5' => 0b110_1101,
            '6' => 0b111_1101,
            '7' => 0b000_0111,
            '8' => 0b111_1111,
            '9' => 0b110_1111,
            '-' => 0b100_0000,
            'E' | 'e' => 0b111_1001,
            'F' | 'f' => 0b111_0001,
            'L' => 0b011_1000,
            'P' => 0b111_0011,
            'H' => 0b111_0110,
            'U' => 0b011_1110,
            _ => 0,
        }
    }

    fn draw_digit(c: &mut dyn Canvas, cell: Rect, mask: u8, lit: [f32; 4], ghost: [f32; 4], glow: bool) {
        let t = (cell.w * 0.17).clamp(1.6, 4.2);
        let pad = t * 0.55;
        let x0 = cell.x + pad;
        let x1 = cell.right() - pad;
        let y0 = cell.y + pad;
        let ym = cell.center().y;
        let y1 = cell.bottom() - pad;
        let segs = [
            (Vec2::new(x0 + t * 0.35, y0), Vec2::new(x1 - t * 0.35, y0)), // A top
            (Vec2::new(x1, y0 + t * 0.35), Vec2::new(x1, ym - t * 0.35)), // B top-right
            (Vec2::new(x1, ym + t * 0.35), Vec2::new(x1, y1 - t * 0.35)), // C bot-right
            (Vec2::new(x0 + t * 0.35, y1), Vec2::new(x1 - t * 0.35, y1)), // D bottom
            (Vec2::new(x0, ym + t * 0.35), Vec2::new(x0, y1 - t * 0.35)), // E bot-left
            (Vec2::new(x0, y0 + t * 0.35), Vec2::new(x0, ym - t * 0.35)), // F top-left
            (Vec2::new(x0 + t * 0.35, ym), Vec2::new(x1 - t * 0.35, ym)), // G middle
        ];
        for (bit, &(a, b)) in segs.iter().enumerate() {
            let on = (mask & (1 << bit)) != 0;
            if on {
                if glow {
                    c.stroke_line(a, b, t * 2.1, [lit[0], lit[1], lit[2], 0.24]);
                }
                c.stroke_line(a, b, t, lit);
            } else {
                c.stroke_line(a, b, t * 0.85, ghost);
            }
        }
    }
}

impl BoundPiece for DigitalReadout {
    type Value = f32;
    fn var(&self) -> Var<f32> {
        self.value.clone()
    }
}

impl Piece for DigitalReadout {
    fn wordiness(&self) -> f32 {
        0.3 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        let v = self.value.get();
        let unit = if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) };
        crate::describe::Description::new(crate::describe::Role::Gauge, self.title.clone()).value(format!("{v:.*}{unit}", self.decimals))
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        "control"
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(196.0, 74.0),
            Fold::Compact => Vec2::new(124.0, 52.0),
            Fold::Spine => Vec2::new(30.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        let (bg, lit, _, glow) = self.palette();
        if glow { lit } else { bg }
    }

    fn key(&mut self, key: Key, _rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        if matches!(key, Key::Enter | Key::Space) {
            self.copy_now();
            return Touch::CHANGED;
        }
        Touch::NONE
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Spine | Fold::Pip) {
                    return Touch::UNFOLD;
                }
                self.copy_now();
                return Touch::CHANGED;
            }
        }
        Touch::NONE
    }

    fn step(&mut self, dt: f32) {
        let cur = self.value.get();
        if cur.is_finite() && self.last_val.is_finite() {
            let d = cur - self.last_val;
            if d.abs() > 1e-4 {
                self.trend_dir = if d > 0.0 { 1 } else { -1 };
                self.last_val = cur;
            }
        }
        if let Some(ticket) = &self.copy_ticket {
            if let Some(outcome) = ticket.outcome() {
                self.stamp = Some(match outcome {
                    Copied::Clipboard => ("Copied".into(), 2.0),
                    Copied::File(_) => ("Saved copy".into(), 3.0),
                    Copied::Failed(_) => ("Copy err".into(), 3.0),
                });
                self.copy_ticket = None;
            }
        }
        if let Some((_, ttl)) = &mut self.stamp {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.stamp = None;
            }
        }
    }

    fn next_frame_in(&self) -> f32 {
        if self.copy_ticket.is_some() {
            return 0.0;
        }
        if let Some((_, ttl)) = &self.stamp {
            return ttl.clamp(0.05, 0.5);
        }
        f32::INFINITY
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let (glass, lit, ghost, glow) = self.palette();
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), if glow { lit } else { glass });
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                let screen = rect.inset(4.0, 11.0);
                c.fill_rounded_rect(screen, 3.0, glass);
                c.fill_circle(screen.center(), 2.8, lit);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 10.0, rect.y + 13.0), TEXT_LARGE, theme.accent, Align::Left);
                let right_txt = match &self.stamp {
                    Some((msg, _)) => msg.clone(),
                    None => {
                        let arrow = if self.show_trend {
                            match self.trend_dir {
                                1 => "▲ ",
                                -1 => "▼ ",
                                _ => "",
                            }
                        } else {
                            ""
                        };
                        format!("{arrow}{}", self.unit)
                    }
                };
                if !right_txt.is_empty() {
                    let col = if self.stamp.is_some() { theme.brass } else { theme.ink_muted };
                    c.text(FontRole::Mono, &right_txt, Vec2::new(rect.right() - 10.0, rect.y + 13.0), TEXT_SMALL, col, Align::Right);
                }

                // Recessed LCD / LED glass bezel with authentic hardware aspect ratio (centered vertically)
                let avail_w = (rect.w - 18.0).max(16.0);
                let avail_h = (rect.h - 30.0).max(16.0);
                let glass_h = avail_h.min((avail_w * 0.56).max(46.0));
                let glass_y = rect.y + 22.0 + (avail_h - glass_h) * 0.5;
                let glass_r = Rect::new(rect.x + 9.0, glass_y, avail_w, glass_h);
                c.fill_rounded_rect(glass_r, 4.5, glass);
                c.stroke_rounded_rect(glass_r, 4.5, 1.2, [0.10, 0.11, 0.13, 0.9]);

                // Parse formatted string into `(char, has_dot)` slots, right-aligned
                let raw = self.formatted();
                let mut slots: Vec<(char, bool)> = Vec::new();
                for ch in raw.chars() {
                    if ch == '.' {
                        if let Some(last) = slots.last_mut() {
                            last.1 = true;
                        }
                    } else {
                        slots.push((ch, false));
                    }
                }
                let n_slots = slots.len().max(self.min_digits);
                let pad_left = n_slots.saturating_sub(slots.len());
                let mut padded = vec![(' ', false); pad_left];
                padded.extend(slots);

                let inner = glass_r.inset(6.0, 4.0);
                let gap = (inner.w * 0.03).clamp(2.5, 6.0);
                let max_w = ((inner.w - gap * (n_slots as f32 - 1.0)) / n_slots as f32).max(6.0);
                let digit_h = inner.h.min(max_w * 1.78).max(10.0);
                let digit_w = (digit_h * 0.56).min(max_w);
                let total_w = digit_w * n_slots as f32 + gap * (n_slots as f32 - 1.0);
                let start_x = inner.right() - total_w;
                let start_y = inner.y + (inner.h - digit_h) * 0.5;

                for (i, &(ch, dot)) in padded.iter().enumerate() {
                    let cell = Rect::new(start_x + i as f32 * (digit_w + gap), start_y, digit_w, digit_h);
                    Self::draw_digit(c, cell, Self::seg_mask(ch), lit, ghost, glow);
                    if dot {
                        let dr = (digit_w * 0.11).clamp(1.3, 2.8);
                        let dp = Vec2::new(cell.right() + gap * 0.45, cell.bottom() - dr * 1.1);
                        if glow {
                            c.fill_circle(dp, dr * 1.9, [lit[0], lit[1], lit[2], 0.28]);
                        }
                        c.fill_circle(dp, dr, lit);
                    }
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
    fn bar_meter_cabin_progress_and_digital_readout_work_and_scrunch_safely() {
        let mut desk = Desk::new();
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let sink = got.clone();
        desk.set_clipboard(move |s| {
            sink.borrow_mut().push(s.to_string());
            Ok(())
        });

        let bar_v = Var::new(76.0);
        desk.add(BarMeter::vu("Level", bar_v.clone()));
        desk.add(BarMeter::percent("Tank", Var::new(42.0)));
        let cabin_v = Var::new(0.68);
        desk.add(CabinProgress::new("Build Cabin", cabin_v.clone()));
        let lcd_v = Var::new(142.5);
        desk.add(DigitalReadout::lcd("Pressure", lcd_v.clone()).with_unit("PSI").with_trend(true));
        desk.add(DigitalReadout::led("Voltage", LedColor::Amber, Var::new(12.8)).with_unit("V"));

        // Click the LCD readout to copy its value
        let vp = Vec2::new(1100.0, 360.0);
        for _ in 0..8 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let lcd_rect = desk.active_rects()[3];
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(lcd_rect.center()), Event::PointerUp(lcd_rect.center())]);
        let _ = desk.frame(vp, 0.016, &[]);
        assert_eq!(got.borrow().as_slice(), &["142.5 PSI"]);

        // Test cabin at 0%, 50%, 100% + extreme scrunch safety
        for p in [0.0_f32, 0.5, 1.0] {
            cabin_v.set(p);
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn cabin_progress_auto_scrunches_and_circle_star_menu_switches_forms() {
        let mut cabin = CabinProgress::new("Build", Var::new(0.65));
        assert_eq!(cabin.form(), ProgressForm::Auto);
        // Focus & space yields Cabin; tight square yields Ring; strips yield Horizontal / Vertical
        assert_eq!(cabin.resolved_form(Rect::new(0.0, 0.0, 200.0, 200.0)), ProgressForm::Cabin);
        assert_eq!(cabin.resolved_form(Rect::new(0.0, 0.0, 76.0, 76.0)), ProgressForm::Ring);
        assert_eq!(cabin.resolved_form(Rect::new(0.0, 0.0, 180.0, 48.0)), ProgressForm::Horizontal);
        assert_eq!(cabin.resolved_form(Rect::new(0.0, 0.0, 48.0, 160.0)), ProgressForm::Vertical);

        // Clicking the progress circle opens the 5-petal form menu
        let card = Rect::new(0.0, 0.0, 200.0, 200.0);
        let (center, _) = cabin.circle_slot(card);
        cabin.input(&Event::PointerDown(center), card, Fold::Open);
        let req = cabin.take_radial_request().expect("clicking progress circle opens form star menu");
        assert_eq!(req.nodes.len(), 5);

        // Choosing Ring pins form and shrinks size_hint so desk space is reclaimed
        req.target.send(CABIN_CMD_RING);
        cabin.step(0.016);
        assert_eq!(cabin.form(), ProgressForm::Ring);
        assert!(cabin.size_hint(Fold::Open).x < 100.0);

        // Choosing Horiz / Vert / Cabin updates form & size_hint cleanly
        req.target.send(CABIN_CMD_HORIZ);
        cabin.step(0.016);
        assert_eq!(cabin.form(), ProgressForm::Horizontal);
        assert!(cabin.size_hint(Fold::Open).x > cabin.size_hint(Fold::Open).y * 2.0);

        req.target.send(CABIN_CMD_VERT);
        cabin.step(0.016);
        assert_eq!(cabin.form(), ProgressForm::Vertical);
        assert!(cabin.size_hint(Fold::Open).y > cabin.size_hint(Fold::Open).x * 2.0);

        req.target.send(CABIN_CMD_CABIN);
        cabin.step(0.016);
        assert_eq!(cabin.form(), ProgressForm::Cabin);
        assert!(cabin.size_hint(Fold::Open).x >= 180.0);

        let mut desk = Desk::new();
        desk.add(cabin);
        desk.add(CabinProgress::new("Small", Var::new(1.0)).with_form(ProgressForm::Ring));
        desk.add(CabinProgress::new("Bar", Var::new(0.45)).with_form(ProgressForm::Horizontal));
        desk.add(CabinProgress::new("Col", Var::new(0.72)).with_form(ProgressForm::Vertical));
        assert_scrunch_safe(&mut desk);
    }
}
