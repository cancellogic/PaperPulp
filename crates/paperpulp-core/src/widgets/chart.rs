//! Time-driven **Rotary Chart Recorder**: a clockwise-turning circular paper chart, inked by a
//! pen carriage on a radial linear solenoid.
//!
//! Function roadmap
//! ----------------
//! *Time, not sample count, turns the paper.* Every reading carries a timestamp `t` (f64 seconds
//! on the chart's own clock). With period `T` and the paper turning clockwise (`SPIN = +1` in
//! y-down screen space), a point inked under the pen at time `t` has been carried, by time `now`,
//! to screen angle
//!
//! ```text
//!     θ(now, t) = PEN_ANGLE + SPIN · ((now − t) / T) · 2π
//! ```
//!
//! Grid spokes are paper-fixed: spoke `k` is the line that sat under the pen at `t = k·T/12`, so
//! spokes go through the very same `θ`. Ink and grid share one formula and cannot disagree.
//!
//! *The paper is the buffer.* Each revolution is a page of `SLOTS` angular bins. A reading lands in
//! global slot `g = ⌊t/T · SLOTS⌋` (page `g div SLOTS`, slot `g mod SLOTS`) and widens that slot's
//! `lo..hi` envelope; each slot also keeps its `first`/`last` value so neighbouring slots stitch into
//! one line. `PAGES = 3` pages are kept, because fading ink lives up to two turns, and a two-turn
//! window can straddle three revolutions. Memory and draw cost are O(3·SLOTS) whatever the sample
//! rate or period.
//!
//! *Pen-up.* A reading joins the previous one only when both are finite and it arrives no more
//! than `max_gap` seconds later; joined readings that skip slots fill the skipped slots by linear
//! interpolation (the pen drew through them). A NaN reading lifts the pen explicitly.
//!
//! *Clocks.* `Live` reads a monotonic `Instant` relative to chart creation, so it needs no RTC and
//! never jumps when NTP fixes the wall clock (Raspberry Pi friendly). `Playback` time is whatever
//! the producer says: the newest timestamp pushed, or `advance_to`; `seek` starts a fresh sheet.
//!
//! *Zoom gestures.* Selection is done in time, not pixels. `time_at_angle` inverts `paper_angle`
//! for the most recent pass of the paper under the pen. A drag accumulates the *unwrapped* angle it
//! sweeps around the centre (each pointer step adds its wrapped Δθ), so the swept span in time is
//! `Δt = Δθ·SPIN/2π · T`, snapped outward to 1/60-turn "minute" marks. A sweep of a full turn,
//! which is what a quick little "O" drawn near the hub becomes, selects the whole series; so does
//! a plain click on the hub. A plain click on the paper picks the 5/60 wedge around it. The strip
//! view then maps the chosen time window linearly to x and value to y, drawing each slot's lo..hi
//! band, its mean line, and (for a wedge) the previous turn faded underneath for comparison.
//!
//! *Redraw pacing.* The rim moves `r·2π/T` px/s. The piece asks for its next frame when the rim
//! will have moved half a pixel, clamped to at most one second so fresh readings still show.

use std::cell::Cell;
use std::f32::consts::{PI, TAU};
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use web_time::Instant;

use crate::canvas::{Canvas, MeshCanvas};
use crate::geom::{Rect, Vec2};
use crate::glyph;
use crate::motion::Spring;
use lyon::math::point;
use lyon::path::Path;
use lyon::tessellation::FillRule;
use crate::oklch::Lch;
use crate::pages::menu_star;
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::testkit::Framebuffer;
use crate::text::{Align, FontRole, TextEngine};
use crate::var::Var;
use crate::text_size::{fit_width, TEXT_LARGE, TEXT_NORMAL, TEXT_SMALL};

const CMD_SAVE_VALUES: &str = "chart.save.values";
const CMD_SAVE_CHART: &str = "chart.save.chart";
const CMD_TOGGLE_VIEW: &str = "chart.toggle.view";
const CMD_TOGGLE_LIFE: &str = "chart.toggle.life";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SaveKind {
    Values,
    Chart,
}

impl SaveKind {
    fn ext(self) -> &'static str {
        match self {
            Self::Values => "csv",
            Self::Chart => "png",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::Values => "Save values (.csv)",
            Self::Chart => "Save chart (.png)",
        }
    }
}

/// Frozen chart data captured at the moment the user picks Save from the radial menu.
struct SaveSnapshot {
    frame: ChartFrame,
    selection: Option<Selection>,
    traces: Vec<InkTrace>,
}

/// Inline filename prompt shown right on the chart card after picking Values or Chart.
struct SavePrompt {
    kind: SaveKind,
    filename: String,
    cursor: usize,
    caret_clock: f32,
    snapshot: SaveSnapshot,
}

impl SavePrompt {
    fn new(kind: SaveKind, filename: String, snapshot: SaveSnapshot) -> Self {
        let cursor = filename.chars().count();
        Self { kind, filename, cursor, caret_clock: 0.0, snapshot }
    }

    fn byte_index(&self, char_idx: usize) -> usize {
        self.filename
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.filename.len())
    }

    fn insert_char(&mut self, ch: char) {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
            return;
        }
        let b = self.byte_index(self.cursor);
        self.filename.insert(b, ch);
        self.cursor += 1;
        self.caret_clock = 0.0;
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.byte_index(self.cursor);
        let start = self.byte_index(self.cursor - 1);
        self.filename.replace_range(start..end, "");
        self.cursor -= 1;
        self.caret_clock = 0.0;
    }

    fn delete(&mut self) {
        let len = self.filename.chars().count();
        if self.cursor >= len {
            return;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.filename.replace_range(start..end, "");
        self.caret_clock = 0.0;
    }

    fn clear(&mut self) {
        self.filename.clear();
        self.cursor = 0;
        self.caret_clock = 0.0;
    }
}

struct PromptGeom {
    panel: Rect,
    input: Rect,
    clear: Rect,
    save_btn: Rect,
    cancel_btn: Rect,
}

fn prompt_geom(rect: Rect) -> PromptGeom {
    let pad = 7.0;
    let top = 24.0_f32.min(rect.h * 0.25);
    let panel = Rect::new(
        rect.x + pad,
        rect.y + top,
        (rect.w - pad * 2.0).max(12.0),
        (rect.h - top - pad).max(12.0),
    );
    let inner_x = panel.x + 8.0;
    let inner_w = (panel.w - 16.0).max(8.0);
    let input_h = (panel.h * 0.28).clamp(20.0, 28.0);
    let input_y = (panel.y + 24.0).min(panel.bottom() - input_h - 28.0).max(panel.y + 4.0);
    let input = Rect::new(inner_x, input_y, inner_w, input_h);
    let clear_w = (input_h - 4.0).clamp(14.0, 20.0);
    let clear = Rect::new(input.right() - clear_w - 2.0, input.y + 2.0, clear_w, (input.h - 4.0).max(6.0));
    let btn_h = (panel.h * 0.26).clamp(18.0, 26.0);
    let btn_y = (panel.bottom() - btn_h - 8.0).max(input.bottom() + 4.0);
    let gap = 6.0;
    let btn_w = ((inner_w - gap) * 0.5).max(16.0);
    let save_btn = Rect::new(inner_x, btn_y, btn_w, btn_h);
    let cancel_btn = Rect::new(inner_x + btn_w + gap, btn_y, btn_w, btn_h);
    PromptGeom { panel, input, clear, save_btn, cancel_btn }
}

fn file_safe(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if s.trim_matches('_').is_empty() {
        "chart".into()
    } else {
        s
    }
}

fn utc_stamp(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Angular bins per revolution (1440 = one per minute on a day chart, 2.5 s on an hour chart).
pub const SLOTS: usize = 1440;
/// Revolution pages kept: current + two previous (enough for ink that fades over two turns).
const PAGES: usize = 3;
/// +1 = paper turns clockwise on screen (y-down), −1 = counter-clockwise.
pub const SPIN: f32 = 1.0;
/// Where the pen sits (radians, screen space): 0 = 3 o'clock. Solenoid layout assumes 0.
pub const PEN_ANGLE: f32 = 0.0;
/// Ink older than this many turns is invisible in `InkLife::Fade`.
const FADE_TURNS: f64 = 2.0;
/// Discrete fade steps between one and two turns old (polylines are one colour per stroke).
const FADE_BANDS: usize = 8;
/// Paper-fixed spokes per revolution.
const SPOKES: usize = 12;

/// What happens to old ink.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum InkLife {
    /// Fresh for one turn, then dries to a paler shade and fades out by the end of turn two.
    Fade,
    /// A fresh sheet every revolution: only the current turn's ink is shown.
    FreshSheet,
}

/// Screen angle of a paper-fixed point that passed under the pen at time `t`, seen at `now`.
/// The single source of truth for both ink and grid.
pub fn paper_angle(now: f64, t: f64, period: f64) -> f32 {
    let turns = ((now - t) / period).rem_euclid(1.0);
    PEN_ANGLE + SPIN * turns as f32 * TAU
}

/// Inverse of [`paper_angle`] for the most recent pass: the chart time at which the bit of paper
/// now at screen angle `a` was under the pen.
pub fn time_at_angle(now: f64, a: f32, period: f64) -> f64 {
    let turns = ((a - PEN_ANGLE) * SPIN / TAU).rem_euclid(1.0) as f64;
    now - turns * period
}

/// A chosen stretch of chart time for the strip view.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Selection {
    /// Fixed window `t0..t1` (paper-fixed: it doesn't slide as the paper turns).
    Window { t0: f64, t1: f64 },
    /// Everything still on the paper, live.
    Whole,
}

/// Minute marks per turn used for snapping selections.
pub const MINUTES_PER_TURN: f64 = 60.0;
/// Width of the wedge a plain click picks.
const CLICK_MINUTES: f64 = 5.0;

/// Selection from a drag that began at screen angle `a0` and swept an unwrapped `accum` radians
/// (positive = clockwise = back in time). Snaps outward to minute marks; a full turn = `Whole`.
pub fn select_sweep(now: f64, period: f64, a0: f32, accum: f32) -> Selection {
    if accum.abs() >= TAU * 0.95 {
        return Selection::Whole;
    }
    let minute = period / MINUTES_PER_TURN;
    let ta = time_at_angle(now, a0, period);
    let tb = ta - (accum * SPIN / TAU) as f64 * period;
    let t0 = (ta.min(tb) / minute).floor() * minute;
    let t1 = ((ta.max(tb) / minute).ceil() * minute).max(t0 + minute);
    Selection::Window { t0, t1 }
}

/// Selection from a plain click at screen angle `a`: the `CLICK_MINUTES` wedge centred on it.
pub fn select_click(now: f64, period: f64, a: f32) -> Selection {
    let minute = period / MINUTES_PER_TURN;
    let tc = time_at_angle(now, a, period);
    let t0 = ((tc / minute) - CLICK_MINUTES * 0.5).round() * minute;
    Selection::Window { t0, t1: t0 + CLICK_MINUTES * minute }
}

/// An in-progress drag on the disc.
#[derive(Copy, Clone, Debug)]
struct Sweep {
    a0: f32,
    last: f32,
    accum: f32,
    start: Vec2,
    travel: f32,
    on_hub: bool,
}

impl Sweep {
    fn selection(&self, now: f64, period: f64) -> Selection {
        if self.accum.abs() >= TAU * 0.95 {
            Selection::Whole
        } else if self.travel < 4.0 && self.accum.abs() < TAU / 120.0 {
            if self.on_hub {
                Selection::Whole
            } else {
                select_click(now, period, self.a0)
            }
        } else {
            select_sweep(now, period, self.a0, self.accum)
        }
    }
}

/// One angular bin of one revolution: everything the pen did while this sliver passed under it.
#[derive(Copy, Clone, Debug, PartialEq)]
struct InkBlot {
    lo: f32,
    hi: f32,
    first: f32,
    last: f32,
    /// Running sum and count for the slot's average (the clean line through a noisy band).
    sum: f32,
    count: u32,
    inked: bool,
    /// The pen arrived here still down from the previous slot (draw a connecting line).
    joined: bool,
}

const BLANK: InkBlot =
    InkBlot { lo: 0.0, hi: 0.0, first: 0.0, last: 0.0, sum: 0.0, count: 0, inked: false, joined: false };

impl InkBlot {
    fn dab(&mut self, v: f32, joined: bool) {
        if self.inked {
            self.lo = self.lo.min(v);
            self.hi = self.hi.max(v);
            self.last = v;
            self.sum += v;
            self.count += 1;
        } else {
            *self = InkBlot { lo: v, hi: v, first: v, last: v, sum: v, count: 1, inked: true, joined };
        }
    }
}

#[derive(Copy, Clone, Debug)]
enum Clock {
    Live(Instant),
    Playback(f64),
}

/// A drawn slot handed to the renderer (pure data, so tests can inspect it without a canvas).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct InkTrace {
    /// Global slot index (monotonic in time).
    pub slot: i64,
    /// Age of the slot centre in turns (0 = under the pen now).
    pub age_turns: f64,
    /// Screen angles of the slot's start and end edges.
    pub angle_start: f32,
    pub angle_end: f32,
    pub lo: f32,
    pub hi: f32,
    pub first: f32,
    pub last: f32,
    /// Average of everything inked in the slot.
    pub mean: f32,
    /// Chart time of the slot centre.
    pub t_mid: f64,
    pub joined: bool,
}

struct Turntable {
    period: f64,
    max_gap: f64,
    clock: Clock,
    pages: [Vec<InkBlot>; PAGES],
    page_rev: [i64; PAGES],
    /// Last inked reading `(t, v)` while the pen is down.
    pen: Option<(f64, f32)>,
    /// Most recent finite reading (for the readout, survives pen-up).
    latest: Option<f32>,
    /// Optional desk waker: pushes from other threads ask for a frame.
    waker: Option<crate::wake::Waker>,
}

impl Turntable {
    fn new(period: f64, clock: Clock) -> Self {
        let period = if period.is_finite() && period > 1e-3 { period } else { 60.0 };
        Self {
            period,
            max_gap: period / 20.0,
            clock,
            pages: std::array::from_fn(|_| vec![BLANK; SLOTS]),
            page_rev: [i64::MIN; PAGES],
            pen: None,
            latest: None,
            waker: None,
        }
    }

    fn now(&self) -> f64 {
        match self.clock {
            Clock::Live(start) => start.elapsed().as_secs_f64(),
            Clock::Playback(t) => t,
        }
    }

    fn slot_of(&self, t: f64) -> i64 {
        (t / self.period * SLOTS as f64).floor() as i64
    }

    fn slot_time(&self, g: f64) -> f64 {
        g * self.period / SLOTS as f64
    }

    fn wipe(&mut self) {
        for p in &mut self.pages {
            p.fill(BLANK);
        }
        self.page_rev = [i64::MIN; PAGES];
        self.pen = None;
    }

    /// Mutable blot for global slot `g`, recycling a stale page if `g` starts a newer revolution.
    /// Returns `None` when `g` belongs to a revolution whose page has already been recycled.
    fn blot_mut(&mut self, g: i64) -> Option<&mut InkBlot> {
        let rev = g.div_euclid(SLOTS as i64);
        let idx = rev.rem_euclid(PAGES as i64) as usize;
        if self.page_rev[idx] != rev {
            if rev < self.page_rev[idx] {
                return None;
            }
            self.pages[idx].fill(BLANK);
            self.page_rev[idx] = rev;
        }
        Some(&mut self.pages[idx][g.rem_euclid(SLOTS as i64) as usize])
    }

    fn blot(&self, g: i64) -> Option<&InkBlot> {
        let rev = g.div_euclid(SLOTS as i64);
        let idx = rev.rem_euclid(PAGES as i64) as usize;
        (self.page_rev[idx] == rev).then(|| &self.pages[idx][g.rem_euclid(SLOTS as i64) as usize])
    }

    fn ink(&mut self, t: f64, v: f32) {
        if !t.is_finite() {
            return;
        }
        if let Some(w) = &self.waker {
            w.wake();
        }
        if let Clock::Playback(now) = &mut self.clock {
            if t > *now {
                *now = t;
            }
        }
        if !v.is_finite() {
            self.pen = None;
            return;
        }
        let v = v.clamp(0.0, 1.0);
        self.latest = Some(v);
        let g = self.slot_of(t);

        let mut joined = false;
        match self.pen {
            Some((pt, pv)) if t >= pt && t - pt <= self.max_gap => {
                joined = true;
                // Draw through any slots skipped between the previous reading and this one.
                let g_prev = self.slot_of(pt);
                let span = (g - g_prev).min((SLOTS * PAGES) as i64);
                for k in 1..span {
                    let gk = g - span + k;
                    let tk = self.slot_time(gk as f64 + 0.5);
                    let u = ((tk - pt) / (t - pt).max(1e-12)).clamp(0.0, 1.0) as f32;
                    if let Some(b) = self.blot_mut(gk) {
                        b.dab(pv + (v - pv) * u, true);
                    }
                }
            }
            Some((pt, _)) if t < pt => {
                // Out-of-order straggler: ink it alone and keep the pen where it was.
                if let Some(b) = self.blot_mut(g) {
                    b.dab(v, false);
                }
                return;
            }
            _ => {}
        }
        if let Some(b) = self.blot_mut(g) {
            b.dab(v, joined);
        }
        self.pen = Some((t, v));
    }

    /// Pen value if the pen is currently down (last reading recent enough to still be inking).
    fn pen_down(&self, now: f64) -> Option<f32> {
        self.pen.and_then(|(t, v)| (now - t <= self.max_gap).then_some(v))
    }

    /// Earliest chart time still visible on the paper under `life`.
    fn retained_from(&self, now: f64, life: InkLife) -> f64 {
        match life {
            InkLife::Fade => now - self.period * FADE_TURNS,
            InkLife::FreshSheet => self.slot_of(now).div_euclid(SLOTS as i64) as f64 * self.period,
        }
    }

    fn traces(&self, now: f64, life: InkLife) -> Vec<InkTrace> {
        let from = self.retained_from(now, life);
        let mut out = self.window(from, now, now);
        out.retain(|tr| tr.age_turns <= FADE_TURNS);
        out
    }

    /// Inked slots whose span overlaps `t0..=t1` (never past `now`), oldest first.
    fn window(&self, t0: f64, t1: f64, now: f64) -> Vec<InkTrace> {
        let g_from = self.slot_of(t0.min(t1));
        let g_to = self.slot_of(t1.max(t0).min(now));
        let mut out = Vec::new();
        if g_to - g_from > (SLOTS * PAGES) as i64 {
            return out;
        }
        for g in g_from..=g_to {
            let Some(b) = self.blot(g) else { continue };
            if !b.inked {
                continue;
            }
            let s0 = self.slot_time(g as f64);
            let s1 = self.slot_time(g as f64 + 1.0).min(now);
            if s0 > now {
                continue;
            }
            let age = (now - self.slot_time(g as f64 + 0.5)) / self.period;
            out.push(InkTrace {
                slot: g,
                age_turns: age.max(0.0),
                angle_start: paper_angle(now, s0, self.period),
                angle_end: paper_angle(now, s1.max(s0), self.period),
                lo: b.lo,
                hi: b.hi,
                first: b.first,
                last: b.last,
                mean: b.sum / b.count.max(1) as f32,
                t_mid: self.slot_time(g as f64 + 0.5),
                joined: b.joined,
            });
        }
        out
    }
}

/// Shared, thread-safe live feed for a [`RotaryChart`]: a clock plus the inked paper itself.
#[derive(Clone)]
pub struct ChartVar {
    inner: Arc<Mutex<Turntable>>,
}

impl ChartVar {
    /// Real-time chart: the paper turns once every `period_secs` on a monotonic clock.
    pub fn live(period_secs: f64) -> Self {
        Self { inner: Arc::new(Mutex::new(Turntable::new(period_secs, Clock::Live(Instant::now())))) }
    }

    /// Playback chart: time only moves when the producer pushes timestamps or calls `advance_to`.
    pub fn playback(period_secs: f64) -> Self {
        Self { inner: Arc::new(Mutex::new(Turntable::new(period_secs, Clock::Playback(0.0)))) }
    }

    /// Wake a sleeping desk whenever a reading arrives (for producers on other threads):
    /// `ChartVar::live(3600.0).with_waker(desk.waker())`.
    pub fn with_waker(self, waker: crate::wake::Waker) -> Self {
        self.with(|tt| tt.waker = Some(waker));
        self
    }

    /// Longest silence (seconds) the pen bridges before lifting. Default: 1/20 of the period.
    pub fn with_max_gap(self, secs: f64) -> Self {
        self.with(|tt| tt.max_gap = secs.max(0.0));
        self
    }

    fn with<R>(&self, f: impl FnOnce(&mut Turntable) -> R) -> Option<R> {
        self.inner.lock().ok().map(|mut g| f(&mut g))
    }

    /// Record a reading (0..=1) stamped "now" on the chart clock. NaN lifts the pen.
    pub fn push(&self, value: f32) {
        self.with(|tt| {
            let t = tt.now();
            tt.ink(t, value)
        });
    }

    /// Record a reading at an explicit chart time (seconds). Playback clocks advance to `t`.
    pub fn push_at(&self, t: f64, value: f32) {
        self.with(|tt| tt.ink(t, value));
    }

    /// Lift the pen: the next reading starts a new, unconnected line.
    pub fn lift_pen(&self) {
        self.push(f32::NAN);
    }

    /// Playback only: move the clock forward without a reading (the paper keeps turning).
    pub fn advance_to(&self, t: f64) {
        self.with(|tt| {
            if let Clock::Playback(now) = &mut tt.clock {
                if t.is_finite() && t > *now {
                    *now = t;
                }
            }
        });
    }

    /// Playback only: jump to `t` on a fresh sheet (rewinding can't un-ink paper).
    pub fn seek(&self, t: f64) {
        self.with(|tt| {
            if let Clock::Playback(now) = &mut tt.clock {
                if t.is_finite() {
                    *now = t;
                    tt.wipe();
                }
            }
        });
    }

    /// Change the period. Old ink no longer lines up with the paper, so this starts a fresh sheet.
    pub fn set_period(&self, period_secs: f64) {
        self.with(|tt| {
            if period_secs.is_finite() && period_secs > 1e-3 {
                tt.period = period_secs;
                tt.wipe();
            }
        });
    }

    pub fn now(&self) -> f64 {
        self.with(|tt| tt.now()).unwrap_or(0.0)
    }

    pub fn period(&self) -> f64 {
        self.with(|tt| tt.period).unwrap_or(60.0)
    }

    pub fn is_live(&self) -> bool {
        self.with(|tt| matches!(tt.clock, Clock::Live(_))).unwrap_or(false)
    }

    /// Most recent finite reading.
    pub fn latest(&self) -> Option<f32> {
        self.with(|tt| tt.latest).flatten()
    }

    /// Visible ink at chart time `now`, oldest first (what the renderer draws).
    pub fn traces(&self, now: f64, life: InkLife) -> Vec<InkTrace> {
        self.with(|tt| tt.traces(now, life)).unwrap_or_default()
    }

    /// Inked slots between chart times `t0` and `t1` (clipped to now), oldest first.
    pub fn window(&self, t0: f64, t1: f64) -> Vec<InkTrace> {
        self.with(|tt| {
            let now = tt.now();
            tt.window(t0, t1, now)
        })
        .unwrap_or_default()
    }

    /// One locked read of everything a frame needs.
    fn frame(&self, life: InkLife) -> ChartFrame {
        self.with(|tt| {
            let now = tt.now();
            ChartFrame {
                now,
                period: tt.period,
                traces: tt.traces(now, life),
                pen: tt.pen_down(now),
                rest: tt.pen.map(|(_, v)| v).or(tt.latest),
                latest: tt.latest,
                live: matches!(tt.clock, Clock::Live(_)),
            }
        })
        .unwrap_or(ChartFrame { now: 0.0, period: 60.0, traces: Vec::new(), pen: None, rest: None, latest: None, live: false })
    }
}

struct ChartFrame {
    now: f64,
    period: f64,
    traces: Vec<InkTrace>,
    /// Pen value while down.
    pen: Option<f32>,
    /// Where the lifted pen carriage rests.
    rest: Option<f32>,
    latest: Option<f32>,
    live: bool,
}

/// Where everything sits inside the piece rect.
#[derive(Copy, Clone, Debug)]
struct Platter {
    center: Vec2,
    r: f32,
    inner_r: f32,
    outer_r: f32,
    /// Solenoid housing (outside the bezel, on the pen radius).
    coil: Rect,
}

fn platter(rect: Rect, fold: Fold) -> Platter {
    let top = if matches!(fold, Fold::Open) { 24.0 } else { 20.0 };
    let w = (rect.w - 14.0).max(20.0);
    let h = (rect.h - top - 8.0).max(20.0);
    // Disc (2r + bezel 8) + gap 2 + coil 0.34r must fit across; disc + bezel must fit down.
    let r = ((w - 10.0) / 2.34).min(h / 2.0 - 4.0).max(10.0);
    let coil_len = r * 0.34;
    let total_w = 2.0 * r + 8.0 + 2.0 + coil_len;
    let left = rect.x + 7.0 + ((w - total_w) * 0.5).max(0.0);
    let center = Vec2::new(left + r + 4.0, rect.y + top + h * 0.5);
    let coil_h = (r * 0.2).max(7.0);
    let coil = Rect::new(center.x + r + 6.0, center.y - coil_h * 0.5, coil_len, coil_h);
    Platter { center, r, inner_r: r * 0.22, outer_r: r * 0.92, coil }
}

fn polar(c: Vec2, a: f32, rad: f32) -> Vec2 {
    Vec2::new(c.x + a.cos() * rad, c.y + a.sin() * rad)
}

fn format_span(secs: f64) -> String {
    let s = secs.abs();
    if s >= 3_600.0 {
        format!("{:.1} h", s / 3_600.0)
    } else if s >= 60.0 {
        format!("{:.1} min", s / 60.0)
    } else if s >= 1.0 {
        format!("{:.1} s", s)
    } else {
        format!("{:.0} ms", s * 1000.0)
    }
}

fn format_period(secs: f64) -> String {
    let (v, u) = if secs >= 86_400.0 {
        (secs / 86_400.0, "day")
    } else if secs >= 3_600.0 {
        (secs / 3_600.0, "h")
    } else if secs >= 60.0 {
        (secs / 60.0, "min")
    } else {
        (secs, "s")
    };
    if (v - v.round()).abs() < 1e-6 {
        format!("1 rev / {} {}", v.round(), u)
    } else {
        format!("1 rev / {:.1} {}", v, u)
    }
}

/// Old-school circular chart recorder: clockwise paper, fading ink, solenoid pen carriage,
/// and a built-in star menu to save plot values (`.csv`) or the rendered chart (`.png`).
pub struct RotaryChart {
    title: String,
    chart: ChartVar,
    unit: String,
    ink_color: Option<Var<[f32; 3]>>,
    life: InkLife,
    /// Disc radius from the last layout, for redraw pacing.
    laid_r: f32,
    /// Strip plot width from the last layout, for redraw pacing while zoomed.
    laid_w: f32,
    /// Drag in progress on the disc.
    sweep: Option<Sweep>,
    /// Pointer angle while hovering the disc (previews the click wedge).
    hover: Option<f32>,
    /// What the strip view shows (kept while flipping back so the far face can still draw).
    selection: Option<Selection>,
    /// Card flip: 0 = disc face, 1 = strip face.
    flip: Spring,
    /// Star-menu radial channel + pending launch request.
    menu: RadialVar,
    menu_request: Option<RadialRequest>,
    /// Default directory for radial Save (`None`: current working directory).
    save_dir: Option<PathBuf>,
    /// Active inline filename prompt (opened after choosing Save → Values or Save → Chart).
    save_prompt: Option<SavePrompt>,
    /// Brief paper confirmation banner at the bottom of the card (`(text, seconds_left)`).
    stamp: Option<(String, f32)>,
    /// Last successfully saved file path.
    last_saved: Option<PathBuf>,
    /// Theme seen on the most recent draw, used when exporting a chart PNG.
    last_theme: Cell<Theme>,
}

impl RotaryChart {
    pub fn new(title: impl Into<String>, chart: ChartVar) -> Self {
        Self {
            title: title.into(),
            chart,
            unit: String::from("PSI"),
            ink_color: None,
            life: InkLife::Fade,
            laid_r: 0.0,
            laid_w: 0.0,
            sweep: None,
            hover: None,
            selection: None,
            flip: Spring::snappy(0.0),
            menu: RadialVar::new(),
            menu_request: None,
            save_dir: None,
            save_prompt: None,
            stamp: None,
            last_saved: None,
            last_theme: Cell::new(Theme::default()),
        }
    }

    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.ink_color = Some(color);
        self
    }

    pub fn with_ink_life(mut self, life: InkLife) -> Self {
        self.life = life;
        self
    }

    /// Folder used for relative filenames chosen in the radial Save prompt
    /// (default: current working directory).
    pub fn with_save_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.save_dir = Some(dir.into());
        self
    }

    pub fn chart_var(&self) -> ChartVar {
        self.chart.clone()
    }

    /// Most recently saved plot file path (CSV or PNG), if any.
    pub fn last_saved(&self) -> Option<&FsPath> {
        self.last_saved.as_deref()
    }

    /// Whether the inline filename Save prompt is currently open.
    pub fn is_saving(&self) -> bool {
        self.save_prompt.is_some()
    }

    /// Where the star menu button sits on an open or compact card (matches `Teleprinter` & `Book`).
    pub fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 16.0, rect.y + 14.0)
    }

    fn base_save_dir(&self) -> PathBuf {
        self.save_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn default_filename(&self, kind: SaveKind) -> String {
        let dir = self.base_save_dir();
        let stem = format!("{}-{}", file_safe(&self.title), utc_stamp(std::time::SystemTime::now()));
        let ext = kind.ext();
        (1..1000)
            .map(|k| {
                if k == 1 {
                    format!("{stem}.{ext}")
                } else {
                    format!("{stem}-{k}.{ext}")
                }
            })
            .find(|name| !dir.join(name).exists())
            .unwrap_or_else(|| format!("{stem}.{ext}"))
    }

    fn resolve_save_path(&self, raw: &str, kind: SaveKind) -> PathBuf {
        crate::save_sheet::resolve_save_path(raw, &self.title, kind.ext(), self.save_dir.as_deref())
    }

    fn capture_snapshot(&self) -> SaveSnapshot {
        let frame = self.chart.frame(self.life);
        let selection = self.zoomed();
        let traces = match selection {
            Some(sel) => {
                let (t0, t1) = self.span_of(sel, frame.now);
                self.chart.window(t0, t1)
            }
            None => frame.traces.clone(),
        };
        SaveSnapshot { frame, selection, traces }
    }

    fn open_menu(&mut self, at: Vec2) {
        let view_label = if self.showing_strip() { "Disc" } else { "Unroll" };
        let life_label = if self.life == InkLife::Fade { "1 turn" } else { "Fade" };
        let save_branch = RadialNode::branch(
            "Save",
            vec![
                RadialNode::leaf("Values", CMD_SAVE_VALUES).with_glyph(glyph::graph),
                RadialNode::leaf("Chart", CMD_SAVE_CHART).with_glyph(glyph::folded_map),
            ],
        )
        .with_glyph(glyph::save);
        let nodes = vec![
            save_branch,
            RadialNode::leaf(view_label, CMD_TOGGLE_VIEW).with_glyph(glyph::zoom),
            RadialNode::leaf(life_label, CMD_TOGGLE_LIFE).with_glyph(glyph::clock),
        ];
        self.menu_request = Some(RadialRequest {
            anchor: at,
            title: self.title.clone(),
            nodes,
            target: self.menu.clone(),
        });
    }

    fn begin_save(&mut self, kind: SaveKind) {
        let snap = self.capture_snapshot();
        let filename = self.default_filename(kind);
        self.sweep = None;
        self.hover = None;
        self.save_prompt = Some(SavePrompt::new(kind, filename, snap));
    }

    fn act(&mut self, cmd: &str) {
        match cmd {
            CMD_SAVE_VALUES => self.begin_save(SaveKind::Values),
            CMD_SAVE_CHART => self.begin_save(SaveKind::Chart),
            CMD_TOGGLE_VIEW => {
                if self.showing_strip() {
                    self.flip.set_target(0.0);
                } else {
                    self.selection = Some(Selection::Whole);
                    self.flip.set_target(1.0);
                }
                self.hover = None;
            }
            CMD_TOGGLE_LIFE => {
                self.life = match self.life {
                    InkLife::Fade => InkLife::FreshSheet,
                    InkLife::FreshSheet => InkLife::Fade,
                };
            }
            _ => {}
        }
    }

    fn format_csv(&self, traces: &[InkTrace]) -> String {
        let unit = self.unit.replace(',', ";");
        let mut out = String::with_capacity(64 + traces.len() * 44);
        let _ = writeln!(out, "time_s,value,lo,hi,unit,joined");
        for tr in traces {
            let _ = writeln!(
                out,
                "{:.3},{:.4},{:.4},{:.4},{},{}",
                tr.t_mid,
                tr.mean * 100.0,
                tr.lo * 100.0,
                tr.hi * 100.0,
                unit,
                u8::from(tr.joined),
            );
        }
        out
    }

    /// Save the currently visible plot values as CSV to `path`, returning how many points were written.
    pub fn save_values_to(&self, path: impl AsRef<FsPath>) -> std::io::Result<usize> {
        let snap = self.capture_snapshot();
        self.write_values_snapshot(&snap, path.as_ref())
    }

    fn write_values_snapshot(&self, snap: &SaveSnapshot, path: &FsPath) -> std::io::Result<usize> {
        let csv = self.format_csv(&snap.traces);
        crate::save_sheet::write_str_with_parents(path, &csv)?;
        Ok(snap.traces.len())
    }

    /// Render the chart (circular paper disc or active unrolled strip) to a crisp 2× PNG at `path`.
    pub fn save_chart_to(&self, path: impl AsRef<FsPath>, theme: &Theme) -> std::io::Result<()> {
        let snap = self.capture_snapshot();
        self.write_chart_snapshot(&snap, path.as_ref(), theme)
    }

    fn write_chart_snapshot(&self, snap: &SaveSnapshot, path: &FsPath, theme: &Theme) -> std::io::Result<()> {
        let (logical_w, logical_h) = if snap.selection.is_some() { (440.0, 260.0) } else { (360.0, 340.0) };
        let vp = Vec2::new(logical_w, logical_h);
        let rect = Rect::new(0.0, 0.0, logical_w, logical_h);
        let mut text = TextEngine::new();
        let mut canvas = MeshCanvas::new(vp, &mut text);
        canvas.fill_rect(rect, theme.desk);
        self.draw_clean_snapshot(&mut canvas, rect, theme, &snap.frame, snap.selection);
        let list = canvas.finish();
        let fb = Framebuffer::rasterize(&list, (logical_w * 2.0) as u32, (logical_h * 2.0) as u32);
        crate::save_sheet::save_framebuffer_png(&fb, path)
    }

    /// The header row (`pages::header_row`): title left, readout ending at `right_x`.
    fn draw_header(c: &mut dyn Canvas, rect: Rect, title: &str, readout: &str, right_x: f32, theme: &Theme) {
        crate::pages::header_row(c, title, Vec2::new(rect.x + 12.0, rect.y + 15.0), theme.accent, readout, right_x, theme.brass);
    }

    fn draw_clean_snapshot(
        &self,
        c: &mut dyn Canvas,
        rect: Rect,
        theme: &Theme,
        frame: &ChartFrame,
        selection: Option<Selection>,
    ) {
        c.fill_rounded_rect(rect, theme.radius, theme.sheet);
        c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
        if let Some(sel) = selection {
            c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), TEXT_LARGE, theme.accent, Align::Left);
            self.draw_strip(c, rect, Fold::Open, theme, sel, frame, true);
            return;
        }
        let readout = match (frame.pen, frame.latest) {
            (Some(v), _) => format!("{:.0} {}", v * 100.0, self.unit),
            (None, Some(_)) => String::from("pen up"),
            (None, None) => String::from("--"),
        };
        Self::draw_header(c, rect, &self.title, &readout, rect.right() - 12.0, theme);
        let p = platter(rect, Fold::Open);
        self.draw_disc(c, &p, frame, theme);
        self.draw_solenoid(c, &p, frame, theme, true);
        let mode = if frame.live { "" } else { "  playback" };
        let label = format!("{}{}", format_period(frame.period), mode);
        c.text(FontRole::Mono, &label, Vec2::new(rect.x + 10.0, rect.bottom() - 7.0), TEXT_SMALL, theme.ink_muted, Align::Left);
    }

    fn commit_save_prompt(&mut self) {
        let Some(prompt) = self.save_prompt.take() else { return };
        let path = self.resolve_save_path(&prompt.filename, prompt.kind);
        let short_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        match prompt.kind {
            SaveKind::Values => {
                if prompt.snapshot.traces.is_empty() {
                    self.stamp = Some(("Nothing to save".into(), 3.0));
                    return;
                }
                match self.write_values_snapshot(&prompt.snapshot, &path) {
                    Ok(n) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved {n} pts · {short_name}"), 3.5));
                    }
                    Err(e) => {
                        self.stamp = Some((format!("Couldn't save: {e}"), 6.0));
                    }
                }
            }
            SaveKind::Chart => {
                let theme = self.last_theme.get();
                match self.write_chart_snapshot(&prompt.snapshot, &path, &theme) {
                    Ok(()) => {
                        self.last_saved = Some(path);
                        self.stamp = Some((format!("Saved chart · {short_name}"), 3.5));
                    }
                    Err(e) => {
                        self.stamp = Some((format!("Couldn't save: {e}"), 6.0));
                    }
                }
            }
        }
    }

    fn draw_save_prompt(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme, prompt: &SavePrompt) {
        let g = prompt_geom(rect);
        let panel_bg = [theme.pocket[0], theme.pocket[1], theme.pocket[2], 0.96];
        c.fill_rounded_rect(g.panel, 6.0, panel_bg);
        c.stroke_rounded_rect(g.panel, 6.0, 1.4, theme.accent);
        if g.panel.h < 28.0 || g.panel.w < 40.0 {
            return;
        }
        c.push_clip(g.panel);
        c.text(
            FontRole::Ui,
            prompt.kind.heading(),
            Vec2::new(g.panel.x + 8.0, g.panel.y + 13.0),
            TEXT_NORMAL,
            theme.brass,
            Align::Left,
        );

        // Filename input field
        c.fill_rounded_rect(g.input, 4.0, theme.desk);
        c.stroke_rounded_rect(g.input, 4.0, 1.3, theme.accent);

        let text_area = Rect::new(
            g.input.x + 5.0,
            g.input.y,
            (g.clear.x - g.input.x - 8.0).max(4.0),
            g.input.h,
        );
        let font_size = TEXT_NORMAL;
        let prefix_end = prompt.byte_index(prompt.cursor);
        let caret_raw_x = c.measure_text(FontRole::Mono, &prompt.filename[..prefix_end], font_size).x;
        let scroll_x = (caret_raw_x - (text_area.w - 3.0).max(0.0)).max(0.0);
        c.push_clip(text_area);
        if prompt.filename.is_empty() {
            c.text(
                FontRole::Mono,
                "filename...",
                Vec2::new(text_area.x, text_area.center().y),
                font_size,
                theme.ink_muted,
                Align::Left,
            );
        } else {
            c.text(
                FontRole::Mono,
                &prompt.filename,
                Vec2::new(text_area.x - scroll_x, text_area.center().y),
                font_size,
                theme.ink,
                Align::Left,
            );
        }
        if (prompt.caret_clock * 2.0) as u32 % 2 == 0 {
            let cx = (text_area.x + caret_raw_x - scroll_x).clamp(text_area.x, text_area.right() - 1.0);
            c.stroke_line(
                Vec2::new(cx, g.input.y + 4.0),
                Vec2::new(cx, g.input.bottom() - 4.0),
                1.5,
                theme.accent,
            );
        }
        c.pop_clip();

        // Quick-clear × button inside the input box
        c.fill_rounded_rect(g.clear, 3.0, theme.spine);
        let cc = g.clear.center();
        let cr = 3.2;
        c.stroke_line(Vec2::new(cc.x - cr, cc.y - cr), Vec2::new(cc.x + cr, cc.y + cr), 1.2, theme.ink_muted);
        c.stroke_line(Vec2::new(cc.x + cr, cc.y - cr), Vec2::new(cc.x - cr, cc.y + cr), 1.2, theme.ink_muted);

        // Helper hint if vertical room permits
        if g.cancel_btn.y - g.input.bottom() >= 18.0 {
            c.text(
                FontRole::Ui,
                "Enter to save · Esc to cancel",
                Vec2::new(g.panel.center().x, (g.input.bottom() + g.save_btn.y) * 0.5),
                TEXT_SMALL,
                theme.ink_muted,
                Align::Center,
            );
        }

        // Save / Cancel buttons
        c.fill_rounded_rect(g.save_btn, 4.0, theme.accent);
        c.text(FontRole::Ui, "Save", g.save_btn.center(), TEXT_NORMAL, theme.desk, Align::Center);

        c.fill_rounded_rect(g.cancel_btn, 4.0, theme.spine);
        c.stroke_rounded_rect(g.cancel_btn, 4.0, 1.0, theme.rim);
        c.text(FontRole::Ui, "Cancel", g.cancel_btn.center(), TEXT_NORMAL, theme.ink, Align::Center);
        c.pop_clip();
    }

    fn draw_stamp(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme, msg: &str) {
        let h = 18.0;
        let r = Rect::new(rect.x + 8.0, rect.bottom() - h - 5.0, (rect.w - 16.0).max(12.0), h);
        c.fill_rounded_rect(r, 4.0, theme.pocket);
        c.stroke_rounded_rect(r, 4.0, 1.0, theme.brass);
        c.push_clip(r.inset(4.0, 0.0));
        c.text(FontRole::Mono, msg, r.center(), TEXT_SMALL, theme.ink, Align::Center);
        c.pop_clip();
    }

    /// The strip view's selection, if the chart is (flipping to) showing it.
    pub fn zoomed(&self) -> Option<Selection> {
        (self.flip.target > 0.5).then_some(self.selection).flatten()
    }

    fn showing_strip(&self) -> bool {
        self.flip.target > 0.5
    }

    /// Resolve a selection to concrete times right now.
    fn span_of(&self, sel: Selection, now: f64) -> (f64, f64) {
        match sel {
            Selection::Window { t0, t1 } => (t0, t1),
            Selection::Whole => {
                let from = self.chart.with(|tt| tt.retained_from(now, self.life)).unwrap_or(now - 1.0);
                (from, now.max(from + 1e-6))
            }
        }
    }

    fn ink(&self) -> [f32; 4] {
        self.ink_color
            .as_ref()
            .map(|c| {
                let rgb = c.get();
                [rgb[0], rgb[1], rgb[2], 1.0]
            })
            .unwrap_or([0.76, 0.18, 0.16, 1.0])
    }

    /// Ink colour by fade band: 0 = fresh; 1..=FADE_BANDS = dried and fading out.
    fn band_color(fresh: [f32; 4], paper: [f32; 4], band: usize) -> [f32; 4] {
        if band == 0 {
            return fresh;
        }
        let ink = Lch::of([fresh[0], fresh[1], fresh[2]]);
        let pl = Lch::of([paper[0], paper[1], paper[2]]).l;
        let dried = Lch { l: ink.l + (pl - ink.l) * 0.28, c: ink.c * 0.55, h: ink.h }.into_gamut();
        let alpha = 1.0 - (band as f32 - 0.5) / FADE_BANDS as f32;
        dried.rgba(alpha.clamp(0.0, 1.0))
    }

    fn band_of(&self, age_turns: f64) -> usize {
        if self.life == InkLife::FreshSheet || age_turns < 1.0 {
            0
        } else {
            (((age_turns - 1.0) * FADE_BANDS as f64).floor() as usize + 1).min(FADE_BANDS)
        }
    }

    fn draw_disc(&self, c: &mut dyn Canvas, p: &Platter, frame: &ChartFrame, theme: &Theme) {
        const PAPER: [f32; 4] = [0.91, 0.87, 0.77, 1.0];
        let ink = self.ink();
        let Platter { center, r, inner_r, outer_r, .. } = *p;

        c.fill_circle(center, r + 4.0, theme.track);
        c.fill_circle(center, r, PAPER);
        c.stroke_circle(center, r, 1.4, theme.brass);

        // Paper-fixed grid: value rings, then time spokes through the shared paper_angle().
        let grid_ink = [0.46, 0.42, 0.34, 0.34];
        for step in 1..=4 {
            let rr = inner_r + (outer_r - inner_r) * (step as f32 / 4.0);
            c.stroke_circle(center, rr, 0.85, grid_ink);
        }
        for k in 0..SPOKES {
            let t_k = frame.period * k as f64 / SPOKES as f64;
            let a = paper_angle(frame.now, t_k, frame.period);
            let (w, col) = match k {
                0 => (1.5, [0.40, 0.30, 0.22, 0.65]), // sheet-start index line
                _ if k % 3 == 0 => (1.0, grid_ink),
                _ => (0.65, grid_ink),
            };
            c.stroke_line(polar(center, a, inner_r), polar(center, a, outer_r), w, col);
        }

        self.draw_wedge(c, p, frame);

        // Ink, oldest first so fresh ink lies on top where turns overlap.
        let rad = |v: f32| inner_r + v.clamp(0.0, 1.0) * (outer_r - inner_r);
        let mut line: Vec<Vec2> = Vec::new();
        let mut line_band = usize::MAX;
        let mut prev_slot = i64::MIN;
        let flush = |c: &mut dyn Canvas, line: &mut Vec<Vec2>, band: usize| {
            if line.len() >= 2 {
                c.stroke_polyline(line, 1.7, Self::band_color(ink, PAPER, band));
            }
            line.clear();
        };
        for tr in &frame.traces {
            let band = self.band_of(tr.age_turns);
            let a = polar(center, tr.angle_start, rad(tr.first));
            let b = polar(center, tr.angle_end, rad(tr.last));
            let continues = tr.joined && tr.slot == prev_slot + 1;
            if !continues {
                flush(c, &mut line, line_band);
            } else if band != line_band {
                // Same stroke, new shade: restart at the shared point so there's no seam gap.
                let tail = line.last().copied();
                flush(c, &mut line, line_band);
                line.extend(tail);
            }
            line_band = band;
            line.push(a);
            line.push(b);
            // Spikes inside one slot: a short radial stroke over the slot's lo..hi envelope.
            if rad(tr.hi) - rad(tr.lo) > 1.0 {
                let am = (tr.angle_start + tr.angle_end) * 0.5;
                c.stroke_line(polar(center, am, rad(tr.lo)), polar(center, am, rad(tr.hi)), 1.2, Self::band_color(ink, PAPER, band));
            }
            prev_slot = tr.slot;
        }
        flush(c, &mut line, line_band);

        // Hub.
        c.fill_circle(center, inner_r * 0.62, theme.brass);
        c.stroke_circle(center, inner_r * 0.62, 1.1, [0.22, 0.18, 0.12, 0.9]);
        c.fill_circle(center, inner_r * 0.22, [0.16, 0.14, 0.12, 1.0]);
    }

    /// What wedge (if any) to tint on the disc: the live drag, or a hover preview of a click.
    fn wedge_selection(&self, now: f64, period: f64) -> Option<(Selection, bool)> {
        if let Some(sw) = self.sweep {
            return Some((sw.selection(now, period), true));
        }
        if self.showing_strip() {
            return None;
        }
        self.hover.map(|a| (select_click(now, period, a), false))
    }

    /// Amber tint over the paper for the selection, drawn paper-fixed (it turns with the paper).
    fn draw_wedge(&self, c: &mut dyn Canvas, p: &Platter, frame: &ChartFrame) {
        let Some((sel, active)) = self.wedge_selection(frame.now, frame.period) else { return };
        let col = [0.98, 0.62, 0.18, if active { 0.24 } else { 0.11 }];
        let Platter { center, inner_r, outer_r, .. } = *p;
        let (t0, t1) = match sel {
            Selection::Whole => {
                c.fill_circle(center, outer_r, col);
                return;
            }
            Selection::Window { t0, t1 } => (t0, t1.min(frame.now)),
        };
        if t1 <= t0 {
            return;
        }
        // Newest edge sits at paper_angle(t1); older paper lies further round in the SPIN direction.
        let start = paper_angle(frame.now, t1, frame.period);
        let sweep = SPIN * ((t1 - t0) / frame.period) as f32 * TAU;
        let n = ((sweep.abs() / 0.05) as usize).clamp(2, 400);
        let mut b = Path::builder();
        for i in 0..=n {
            let a = start + sweep * i as f32 / n as f32;
            let q = polar(center, a, outer_r);
            if i == 0 {
                b.begin(point(q.x, q.y));
            } else {
                b.line_to(point(q.x, q.y));
            }
        }
        for i in (0..=n).rev() {
            let a = start + sweep * i as f32 / n as f32;
            let q = polar(center, a, inner_r);
            b.line_to(point(q.x, q.y));
        }
        b.end(true);
        c.fill_path(&b.build(), FillRule::NonZero, col);
    }

    /// Selection header text, e.g. `12/60 · 1.6 s` or `whole series`.
    fn selection_label(&self, sel: Selection, period: f64) -> String {
        match sel {
            Selection::Whole => String::from("whole series"),
            Selection::Window { t0, t1 } => {
                let n = ((t1 - t0) / (period / MINUTES_PER_TURN)).round() as i64;
                format!("{}/60 · {}", n, format_span(t1 - t0))
            }
        }
    }

    /// Draw one set of slots into the strip: lo..hi band per slot, then the joined mean line.
    #[allow(clippy::too_many_arguments)]
    fn plot_traces(
        &self,
        c: &mut dyn Canvas,
        traces: &[InkTrace],
        shift: f64,
        map: &dyn Fn(f64, f32) -> Vec2,
        bar_w: f32,
        color_of: &dyn Fn(f64) -> [f32; 4],
        line_w: f32,
    ) {
        for tr in traces {
            let lo = map(tr.t_mid + shift, tr.lo);
            let hi = map(tr.t_mid + shift, tr.hi);
            if lo.y - hi.y > 0.8 {
                let col = color_of(tr.age_turns);
                c.stroke_line(lo, hi, bar_w, [col[0], col[1], col[2], col[3] * 0.30]);
            }
        }
        let mut line: Vec<Vec2> = Vec::new();
        let mut line_col = [0.0; 4];
        let mut prev_slot = i64::MIN;
        for tr in traces {
            let col = color_of(tr.age_turns);
            let pt = map(tr.t_mid + shift, tr.mean);
            let continues = tr.joined && tr.slot == prev_slot + 1;
            if !continues || col != line_col {
                let tail = if continues { line.last().copied() } else { None };
                if line.len() >= 2 {
                    c.stroke_polyline(&line, line_w, line_col);
                }
                line.clear();
                line.extend(tail);
            }
            line_col = col;
            line.push(pt);
            prev_slot = tr.slot;
        }
        if line.len() >= 2 {
            c.stroke_polyline(&line, line_w, line_col);
        } else if let Some(&dot) = line.first() {
            c.fill_circle(dot, line_w, line_col);
        }
    }

    /// The flipped face: the chosen time window unrolled onto graph paper.
    #[allow(clippy::too_many_arguments)]
    fn draw_strip(
        &self,
        c: &mut dyn Canvas,
        rect: Rect,
        fold: Fold,
        theme: &Theme,
        sel: Selection,
        frame: &ChartFrame,
        for_export: bool,
    ) {
        const PAPER: [f32; 4] = [0.91, 0.87, 0.77, 1.0];
        let ink = self.ink();
        let (now, period) = (frame.now, frame.period);
        let (t0, t1) = self.span_of(sel, now);
        let span = (t1 - t0).max(1e-9);

        let right_x = if for_export { rect.right() - 12.0 } else { rect.right() - 32.0 };
        c.text(FontRole::Mono, &self.selection_label(sel, period), Vec2::new(right_x, rect.y + 15.0), TEXT_SMALL, theme.brass, Align::Right);

        let open = matches!(fold, Fold::Open);
        let bottom_pad = if open { 18.0 } else { 8.0 };
        let plot = Rect::new(rect.x + 10.0, rect.y + 24.0, rect.w - 20.0, rect.h - 24.0 - bottom_pad);
        if plot.w < 12.0 || plot.h < 12.0 {
            return;
        }
        c.fill_rect(plot, PAPER);
        let map = |t: f64, v: f32| {
            Vec2::new(
                plot.x + ((t - t0) / span) as f32 * plot.w,
                plot.bottom() - 3.0 - v.clamp(0.0, 1.0) * (plot.h - 6.0),
            )
        };

        // Graph paper: value lines match the disc's rings; minute lines match its paper-fixed marks.
        let grid_ink = [0.46, 0.42, 0.34, 0.34];
        for step in 0..=4 {
            let y = map(t0, step as f32 / 4.0).y;
            c.stroke_line(Vec2::new(plot.x, y), Vec2::new(plot.right(), y), 0.8, grid_ink);
        }
        let minute = period / MINUTES_PER_TURN;
        let n_min = span / minute;
        let every = if n_min <= 15.0 { 1 } else if n_min <= 60.0 { 5 } else { 15 };
        let step_t = minute * every as f64;
        let mut m = (t0 / step_t).ceil() as i64;
        while (m as f64) * step_t <= t1 + 1e-9 {
            let t = m as f64 * step_t;
            let idx = (m * every).rem_euclid(MINUTES_PER_TURN as i64);
            let (w, col) = if idx == 0 {
                (1.5, [0.40, 0.30, 0.22, 0.65]) // the disc's index spoke
            } else if idx % 5 == 0 {
                (1.0, grid_ink) // the disc's spokes
            } else {
                (0.6, [0.46, 0.42, 0.34, 0.22])
            };
            let x = map(t, 0.0).x;
            c.stroke_line(Vec2::new(x, plot.y), Vec2::new(x, plot.bottom()), w, col);
            m += 1;
        }

        c.push_clip(plot);
        let slot_px = (plot.w as f64 * (period / SLOTS as f64) / span) as f32;
        let bar_w = slot_px.clamp(1.0, 6.0);
        let life_color = |age: f64| Self::band_color(ink, PAPER, self.band_of(age));
        if let Selection::Window { .. } = sel {
            // The previous turn at the same time-of-turn, faded underneath: "compared to last time".
            let prev = self.chart.window(t0 - period, t1 - period);
            let ghost = Self::band_color(ink, PAPER, FADE_BANDS / 2);
            self.plot_traces(c, &prev, period, &map, bar_w, &|_| ghost, 1.3);
        }
        let cur = self.chart.window(t0, t1);
        self.plot_traces(c, &cur, 0.0, &map, bar_w, &life_color, 1.8);

        // Live edge: the pen's position in this window.
        if now >= t0 && now <= t1 {
            let x = map(now, 0.0).x;
            c.stroke_line(Vec2::new(x, plot.y), Vec2::new(x, plot.bottom()), 1.0, [0.20, 0.32, 0.45, 0.45]);
            if let Some(v) = frame.pen {
                c.fill_circle(map(now, v), 2.8, ink);
            }
        }
        c.pop_clip();
        c.stroke_rounded_rect(plot, 2.0, 1.0, theme.brass);

        if open {
            let y = rect.bottom() - 6.0;
            let left = format!("-{}", format_span(now - t0));
            let right = if t1 >= now - 1e-9 { String::from("now") } else { format!("-{}", format_span(now - t1)) };
            c.text(FontRole::Mono, &left, Vec2::new(plot.x, y), TEXT_SMALL, theme.ink_muted, Align::Left);
            c.text(FontRole::Mono, &right, Vec2::new(plot.right(), y), TEXT_SMALL, theme.ink_muted, Align::Right);
            if !for_export {
                c.text(FontRole::Mono, "click to flip back", Vec2::new(plot.x + plot.w * 0.5, y), TEXT_SMALL, theme.ink_muted, Align::Center);
            }
        }
    }

    /// Linear solenoid on the pen radius: coil housing outside the bezel, plunger rod running in
    /// to the pen carriage. A faint "now" hairline marks the whole pen radius.
    fn draw_solenoid(&self, c: &mut dyn Canvas, p: &Platter, frame: &ChartFrame, theme: &Theme, detailed: bool) {
        let ink = self.ink();
        let Platter { center, r, inner_r, outer_r, coil } = *p;
        let rad = |v: f32| inner_r + v.clamp(0.0, 1.0) * (outer_r - inner_r);

        c.stroke_line(polar(center, PEN_ANGLE, inner_r), polar(center, PEN_ANGLE, r), 1.0, [0.20, 0.32, 0.45, 0.30]);

        let pen_v = frame.pen.or(frame.rest).unwrap_or(0.5);
        let tip = polar(center, PEN_ANGLE, rad(pen_v));

        // Plunger rod from the coil face to the carriage.
        let face = Vec2::new(coil.x, center.y);
        c.stroke_line(tip, face, 2.6, [0.20, 0.17, 0.12, 0.35]);
        c.stroke_line(tip, face, 1.6, [0.80, 0.80, 0.82, 1.0]);

        // Coil housing with copper windings and a brass end cap.
        if detailed && coil.w >= 8.0 {
            c.fill_rounded_rect(coil, 2.0, [0.22, 0.23, 0.26, 1.0]);
            let turns = ((coil.w / 3.2) as usize).clamp(3, 9);
            for i in 0..turns {
                let x = coil.x + 2.0 + (coil.w - 5.0) * (i as f32 + 0.5) / turns as f32;
                c.stroke_line(Vec2::new(x, coil.y + 1.5), Vec2::new(x, coil.bottom() - 1.5), 1.1, [0.74, 0.44, 0.22, 0.95]);
            }
            let cap = Rect::new(coil.right() - 2.5, coil.y - 1.0, 2.5, coil.h + 2.0);
            c.fill_rect(cap, theme.brass);
            c.stroke_rounded_rect(coil, 2.0, 0.9, [0.08, 0.08, 0.10, 0.9]);
        }

        // Clear acrylic carriage riding the rod, holding the pen.
        let cw = (r * 0.10).max(5.0);
        let carriage = Rect::new(tip.x - cw * 0.5, tip.y - cw * 0.7, cw, cw * 1.4);
        c.fill_rounded_rect(carriage, 2.0, [0.80, 0.90, 1.0, 0.28]);
        c.stroke_rounded_rect(carriage, 2.0, 0.9, [0.55, 0.70, 0.85, 0.75]);
        if frame.pen.is_some() {
            c.fill_circle(tip, 2.6, ink);
        } else {
            // Pen lifted: hollow nib, no ink touching paper.
            c.stroke_circle(tip, 2.6, 1.0, [ink[0], ink[1], ink[2], 0.6]);
        }
    }
}

impl Piece for RotaryChart {
    fn wordiness(&self) -> f32 {
        0.2 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Chart, self.title().to_string())
    }

    fn title(&self) -> &str {
        &self.title
    }

    /// The recorder is a round dial too: it stacks with gauges and watches in Stack layouts.
    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        "dial"
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(210.0, 200.0),
            Fold::Compact => Vec2::new(112.0, 108.0),
            Fold::Spine => Vec2::new(32.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        self.ink()
    }

    fn wants_keyboard(&self) -> bool {
        self.save_prompt.is_some()
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.menu_request.take()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return match key {
                Key::Enter | Key::Space => Touch::UNFOLD,
                _ => Touch::NONE,
            };
        }
        match key {
            Key::Enter | Key::Space => {
                self.open_menu(Self::star_at(rect));
                Touch::CONSUMED
            }
            Key::Escape if self.showing_strip() => {
                self.flip.set_target(0.0);
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            self.sweep = None;
            self.hover = None;
            if let Event::PointerDown(p) = *ev {
                if rect.contains(p) {
                    return Touch::UNFOLD;
                }
            }
            return Touch::NONE;
        }

        // Inline filename Save sheet takes all keyboard & card pointer input while open.
        if self.save_prompt.is_some() {
            match *ev {
                Event::PointerDown(q) => {
                    if !rect.contains(q) {
                        self.save_prompt = None;
                        return Touch::NONE;
                    }
                    let star = Self::star_at(rect);
                    if q.dist(star) <= 13.0 {
                        self.save_prompt = None;
                        self.open_menu(q);
                        return Touch::CONSUMED;
                    }
                    let g = prompt_geom(rect);
                    if g.save_btn.contains(q) {
                        self.commit_save_prompt();
                        return Touch::CHANGED;
                    }
                    if g.cancel_btn.contains(q) {
                        self.save_prompt = None;
                        return Touch::CHANGED;
                    }
                    if g.clear.contains(q) {
                        if let Some(prompt) = &mut self.save_prompt {
                            prompt.clear();
                        }
                        return Touch::CHANGED;
                    }
                    return Touch::CONSUMED;
                }
                Event::Key(key) => {
                    match key {
                        Key::Enter => {
                            self.commit_save_prompt();
                            return Touch::CHANGED;
                        }
                        Key::Escape => {
                            self.save_prompt = None;
                            return Touch::CHANGED;
                        }
                        Key::Backspace => {
                            if let Some(p) = &mut self.save_prompt {
                                p.backspace();
                            }
                            return Touch::CHANGED;
                        }
                        Key::Delete => {
                            if let Some(p) = &mut self.save_prompt {
                                p.delete();
                            }
                            return Touch::CHANGED;
                        }
                        Key::Left => {
                            if let Some(p) = &mut self.save_prompt {
                                p.cursor = p.cursor.saturating_sub(1);
                                p.caret_clock = 0.0;
                            }
                            return Touch::CHANGED;
                        }
                        Key::Right => {
                            if let Some(p) = &mut self.save_prompt {
                                let len = p.filename.chars().count();
                                p.cursor = (p.cursor + 1).min(len);
                                p.caret_clock = 0.0;
                            }
                            return Touch::CHANGED;
                        }
                        Key::Home => {
                            if let Some(p) = &mut self.save_prompt {
                                p.cursor = 0;
                                p.caret_clock = 0.0;
                            }
                            return Touch::CHANGED;
                        }
                        Key::End => {
                            if let Some(p) = &mut self.save_prompt {
                                p.cursor = p.filename.chars().count();
                                p.caret_clock = 0.0;
                            }
                            return Touch::CHANGED;
                        }
                        Key::Space => {
                            if let Some(p) = &mut self.save_prompt {
                                p.insert_char(' ');
                            }
                            return Touch::CHANGED;
                        }
                        Key::Char(ch) => {
                            if let Some(p) = &mut self.save_prompt {
                                p.insert_char(ch);
                            }
                            return Touch::CHANGED;
                        }
                        _ => return Touch::CONSUMED,
                    }
                }
                _ => return Touch::NONE,
            }
        }

        let p = platter(rect, fold);
        let angle_of = |q: Vec2| (q.y - p.center.y).atan2(q.x - p.center.x);
        match *ev {
            Event::PointerDown(q) if rect.contains(q) => {
                let star = Self::star_at(rect);
                if q.dist(star) <= 13.0 {
                    self.sweep = None;
                    self.hover = None;
                    self.open_menu(q);
                    return Touch::CONSUMED;
                }
                if self.showing_strip() {
                    self.flip.set_target(0.0);
                    self.hover = None;
                    return Touch::CHANGED;
                }
                let d = q.dist(p.center);
                if d <= p.r {
                    let a = angle_of(q);
                    self.sweep = Some(Sweep { a0: a, last: a, accum: 0.0, start: q, travel: 0.0, on_hub: d <= p.inner_r });
                    return Touch::CONSUMED;
                }
                Touch::NONE
            }
            Event::PointerMove(q) => {
                if let Some(sw) = &mut self.sweep {
                    // Accumulate unwrapped angle; skip the jittery dead centre.
                    if q.dist(p.center) > 2.0 {
                        let a = angle_of(q);
                        sw.accum += (a - sw.last + PI).rem_euclid(TAU) - PI;
                        sw.last = a;
                    }
                    sw.travel = sw.travel.max(q.dist(sw.start));
                    return Touch::CONSUMED;
                }
                let d = q.dist(p.center);
                self.hover = (!self.showing_strip() && rect.contains(q) && d <= p.r && d > p.inner_r).then(|| angle_of(q));
                Touch::NONE
            }
            Event::PointerUp(_) => match self.sweep.take() {
                Some(sw) => {
                    let sel = sw.selection(self.chart.now(), self.chart.period());
                    self.selection = Some(sel);
                    self.flip.set_target(1.0);
                    self.hover = None;
                    Touch::CHANGED
                }
                None => Touch::NONE,
            },
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, dt: f32) {
        while let Some(cmd) = self.menu.take() {
            self.act(&cmd);
        }
        if let Some(prompt) = &mut self.save_prompt {
            prompt.caret_clock += dt;
        }
        if let Some((_, ttl)) = &mut self.stamp {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.stamp = None;
            }
        }
        self.flip.step(dt);
    }

    fn on_layout(&mut self, rect: Rect, fold: Fold) {
        self.laid_r = match fold {
            Fold::Open | Fold::Compact => platter(rect, fold).r,
            _ => 0.0,
        };
        self.laid_w = (rect.w - 20.0).max(0.0);
    }

    fn next_frame_in(&self) -> f32 {
        if self.sweep.is_some() || !self.flip.is_settled() {
            return 0.0;
        }
        let mut due = if self.laid_r <= 0.0 || !self.chart.is_live() {
            1.0
        } else {
            let px_per_s = match self.zoomed() {
                Some(sel) => {
                    let now = self.chart.now();
                    let (t0, t1) = self.span_of(sel, now);
                    if now > t1 && matches!(sel, Selection::Window { .. }) {
                        0.0
                    } else {
                        self.laid_w as f64 / (t1 - t0).max(1e-9)
                    }
                }
                None => self.laid_r as f64 * TAU as f64 / self.chart.period(),
            };
            if px_per_s <= 0.0 {
                1.0
            } else {
                let half_px = 0.5 / px_per_s.max(1e-9);
                if half_px < 1.0 / 120.0 { 0.0 } else { half_px.min(1.0) as f32 }
            }
        };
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
        let ink = self.ink();
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), ink);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                let r = (rect.w * 0.34).min(11.0);
                c.fill_circle(rect.center(), r, [0.91, 0.87, 0.77, 1.0]);
                c.stroke_circle(rect.center(), r * 0.62, 1.4, ink);
                c.fill_circle(rect.center(), 2.2, theme.brass);
            }
            Fold::Compact | Fold::Open => {
                let frame = self.chart.frame(self.life);
                // Card flip: the face narrows to an edge and widens again showing the other side.
                let k = self.flip.value.clamp(0.0, 1.0);
                let squeeze = (k * PI).cos().abs().max(0.03);
                let card = Rect::new(rect.center().x - rect.w * squeeze * 0.5, rect.y, rect.w * squeeze, rect.h);
                c.push_clip(card);
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                if k > 0.5 {
                    let room = Self::star_at(rect).x - 14.0 - (rect.x + 12.0);
                    let title = fit_width(c, FontRole::Ui, &self.title, TEXT_LARGE, room);
                    c.text(FontRole::Ui, &title, Vec2::new(rect.x + 12.0, rect.y + 15.0), TEXT_LARGE, theme.accent, Align::Left);
                    if let Some(sel) = self.selection {
                        self.draw_strip(c, rect, fold, theme, sel, &frame, false);
                    }
                    menu_star(c, Self::star_at(rect), theme.ink);
                    if let Some(prompt) = &self.save_prompt {
                        self.draw_save_prompt(c, rect, theme, prompt);
                    } else if let Some((msg, _)) = &self.stamp {
                        self.draw_stamp(c, rect, theme, msg);
                    }
                    c.pop_clip();
                    return;
                }
                let readout = if let Some(sw) = self.sweep {
                    self.selection_label(sw.selection(frame.now, frame.period), frame.period)
                } else {
                    match (frame.pen, frame.latest) {
                        (Some(v), _) => format!("{:.0} {}", v * 100.0, self.unit),
                        (None, Some(_)) => String::from("pen up"),
                        (None, None) => String::from("--"),
                    }
                };
                Self::draw_header(c, rect, &self.title, &readout, rect.right() - 32.0, theme);
                menu_star(c, Self::star_at(rect), theme.ink);
                let p = platter(rect, fold);
                self.draw_disc(c, &p, &frame, theme);
                let detailed = matches!(fold, Fold::Open) || p.r >= 30.0;
                self.draw_solenoid(c, &p, &frame, theme, detailed);
                if matches!(fold, Fold::Open) && self.stamp.is_none() && self.save_prompt.is_none() {
                    let mode = if frame.live { "" } else { "  playback" };
                    let label = format!("{}{}", format_period(frame.period), mode);
                    c.text(FontRole::Mono, &label, Vec2::new(rect.x + 10.0, rect.bottom() - 7.0), TEXT_SMALL, theme.ink_muted, Align::Left);
                }
                if let Some(prompt) = &self.save_prompt {
                    self.draw_save_prompt(c, rect, theme, prompt);
                } else if let Some((msg, _)) = &self.stamp {
                    self.draw_stamp(c, rect, theme, msg);
                }
                c.pop_clip();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn ang_diff(a: f32, b: f32) -> f32 {
        let d = (a - b).rem_euclid(TAU);
        d.min(TAU - d)
    }

    #[test]
    fn paper_turns_clockwise_and_ink_rides_the_paper() {
        let t_ink = 10.0;
        let period = 8.0;
        // Under the pen at the moment it was inked.
        assert!(ang_diff(paper_angle(t_ink, t_ink, period), PEN_ANGLE) < 1e-5);
        // A quarter turn later it sits a quarter turn clockwise (y-down: +π/2 = 6 o'clock).
        assert!(ang_diff(paper_angle(t_ink + 2.0, t_ink, period), PEN_ANGLE + FRAC_PI_2) < 1e-5);
        // Ink and a spoke keep the same separation forever (they share one formula).
        let spoke_t = 3.0 * period / 12.0;
        let sep0 = (paper_angle(t_ink, t_ink, period) - paper_angle(t_ink, spoke_t, period)).rem_euclid(TAU);
        for k in 1..50 {
            let now = t_ink + k as f64 * 0.37;
            let sep = (paper_angle(now, t_ink, period) - paper_angle(now, spoke_t, period)).rem_euclid(TAU);
            assert!(ang_diff(sep, sep0) < 1e-4, "ink slid across the paper at now={now}");
        }
    }

    #[test]
    fn traces_follow_paper_angle() {
        let chart = ChartVar::playback(60.0);
        chart.push_at(5.0, 0.5);
        chart.advance_to(20.0);
        let tr = chart.traces(chart.now(), InkLife::Fade);
        assert_eq!(tr.len(), 1);
        let expect = paper_angle(20.0, 5.0, 60.0);
        assert!(ang_diff(tr[0].angle_start, expect) < 0.01);
        assert!(tr[0].angle_start > 1.0 && tr[0].angle_start < 2.0, "15s of a 60s turn ≈ quarter clockwise");
    }

    #[test]
    fn gaps_lift_the_pen_and_nan_lifts_it_explicitly() {
        let chart = ChartVar::playback(1440.0).with_max_gap(5.0); // 1 s per slot
        for i in 0..10 {
            chart.push_at(i as f64, 0.4);
        }
        chart.push_at(30.0, 0.6); // 21 s silence > max_gap: new stroke
        chart.push_at(31.0, 0.6);
        chart.push(f32::NAN);
        chart.push_at(32.0, 0.7); // after NaN: new stroke
        let tr = chart.traces(chart.now(), InkLife::Fade);
        let starts: Vec<i64> = tr.iter().filter(|t| !t.joined).map(|t| t.slot).collect();
        assert_eq!(starts, vec![0, 30, 32]);
    }

    #[test]
    fn joined_readings_draw_through_skipped_slots() {
        let chart = ChartVar::playback(1440.0).with_max_gap(10.0);
        chart.push_at(0.2, 0.0);
        chart.push_at(4.2, 0.8); // skips slots 1..=3
        let tr = chart.traces(chart.now(), InkLife::Fade);
        let slots: Vec<i64> = tr.iter().map(|t| t.slot).collect();
        assert_eq!(slots, vec![0, 1, 2, 3, 4]);
        assert!(tr[1..].iter().all(|t| t.joined));
        assert!(tr[1].last < tr[3].last, "interpolated ramp rises");
    }

    #[test]
    fn ink_fades_out_after_two_turns_and_fresh_sheet_shows_one() {
        let period = 100.0;
        let chart = ChartVar::playback(period).with_max_gap(2.0);
        let mut t = 0.0;
        while t < 350.0 {
            chart.push_at(t, 0.5);
            t += 0.5;
        }
        let now = chart.now();
        let fade = chart.traces(now, InkLife::Fade);
        assert!(fade.iter().all(|t| t.age_turns <= FADE_TURNS));
        assert!(fade.iter().any(|t| t.age_turns > 1.5));
        let sheet = chart.traces(now, InkLife::FreshSheet);
        assert!(sheet.iter().all(|t| t.age_turns < 1.0));
        assert!(sheet.len() < fade.len());
    }

    #[test]
    fn memory_is_bounded_by_pages_not_samples() {
        let chart = ChartVar::playback(10.0);
        for i in 0..200_000 {
            chart.push_at(i as f64 * 0.01, (i % 100) as f32 / 100.0);
        }
        let pages = chart.inner.lock().unwrap().pages.iter().map(|p| p.len()).sum::<usize>();
        assert_eq!(pages, SLOTS * PAGES);
        assert!(chart.traces(chart.now(), InkLife::Fade).len() <= 2 * SLOTS + 2);
    }

    #[test]
    fn seek_starts_a_fresh_sheet_and_stragglers_do_not_move_the_pen() {
        let chart = ChartVar::playback(60.0);
        chart.push_at(10.0, 0.3);
        chart.push_at(11.0, 0.3);
        chart.push_at(10.5, 0.9); // straggler
        assert_eq!(chart.inner.lock().unwrap().pen.map(|p| p.0), Some(11.0));
        chart.seek(2.0);
        assert!(chart.traces(chart.now(), InkLife::Fade).is_empty());
        assert!((chart.now() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn time_at_angle_inverts_paper_angle() {
        let (now, period) = (1_000.0, 60.0);
        for k in 0..40 {
            let t = now - k as f64 * 1.37;
            let back = time_at_angle(now, paper_angle(now, t, period), period);
            assert!((back - t).abs() < 1e-3, "t={t} came back as {back}");
        }
    }

    #[test]
    fn sweeps_snap_to_minutes_and_a_full_turn_is_everything() {
        let (now, period) = (600.0, 60.0); // 1 minute mark = 1 s
        // Drag a quarter turn clockwise from the pen: back in time 15 s.
        match select_sweep(now, period, PEN_ANGLE + 0.01, FRAC_PI_2) {
            Selection::Window { t0, t1 } => {
                assert!((t1 - t0 - 16.0).abs() < 1e-6 || (t1 - t0 - 15.0).abs() < 1e-6, "{t0}..{t1}");
                assert!((t0 - t0.round()).abs() < 1e-9 && (t1 - t1.round()).abs() < 1e-9, "snapped to marks");
                assert!(t1 <= now + 1.0 && t0 >= now - 17.0);
            }
            other => panic!("expected window, got {other:?}"),
        }
        // A tiny drag still gets one minute mark.
        if let Selection::Window { t0, t1 } = select_sweep(now, period, 1.0, 0.001) {
            assert!((t1 - t0 - 1.0).abs() < 1e-9);
        }
        assert_eq!(select_sweep(now, period, 0.3, TAU), Selection::Whole);
        assert_eq!(select_sweep(now, period, 0.3, -TAU * 0.97), Selection::Whole);
    }

    fn laid_chart() -> (RotaryChart, Rect, Platter) {
        let chart = ChartVar::playback(60.0);
        for i in 0..1200 {
            chart.push_at(i as f64 * 0.1, 0.5);
        }
        let mut rc = RotaryChart::new("t", chart);
        let rect = Rect::new(0.0, 0.0, 210.0, 200.0);
        rc.on_layout(rect, Fold::Open);
        (rc, rect, platter(rect, Fold::Open))
    }

    fn gesture(rc: &mut RotaryChart, rect: Rect, pts: &[Vec2]) {
        rc.input(&Event::PointerDown(pts[0]), rect, Fold::Open);
        for &q in &pts[1..] {
            rc.input(&Event::PointerMove(q), rect, Fold::Open);
        }
        rc.input(&Event::PointerUp(*pts.last().unwrap()), rect, Fold::Open);
    }

    #[test]
    fn drag_click_hub_and_quick_o_gestures() {
        // Drag an eighth of a turn clockwise on the paper: ~7.5 s of a 60 s turn, snapped.
        let (mut rc, rect, p) = laid_chart();
        let arc: Vec<Vec2> = (0..=8).map(|i| polar(p.center, 0.4 + i as f32 * (TAU / 8.0) / 8.0, p.r * 0.6)).collect();
        gesture(&mut rc, rect, &arc);
        match rc.zoomed() {
            Some(Selection::Window { t0, t1 }) => assert!((7.0..=9.0).contains(&(t1 - t0)), "{t0}..{t1}"),
            other => panic!("expected a window, got {other:?}"),
        }
        // Any click on the strip flips back.
        rc.input(&Event::PointerDown(rect.center()), rect, Fold::Open);
        assert_eq!(rc.zoomed(), None);

        // Plain click on the paper: the 5/60 wedge.
        let (mut rc, rect, p) = laid_chart();
        let q = polar(p.center, 2.0, p.r * 0.7);
        gesture(&mut rc, rect, &[q, q]);
        match rc.zoomed() {
            Some(Selection::Window { t0, t1 }) => assert!((t1 - t0 - 5.0).abs() < 1e-9),
            other => panic!("expected 5-minute wedge, got {other:?}"),
        }

        // Plain click on the hub: everything.
        let (mut rc, rect, p) = laid_chart();
        gesture(&mut rc, rect, &[p.center, p.center]);
        assert_eq!(rc.zoomed(), Some(Selection::Whole));

        // A quick little O around the hub: everything.
        let (mut rc, rect, p) = laid_chart();
        let o: Vec<Vec2> = (0..=14).map(|i| polar(p.center, 1.0 - i as f32 * TAU / 13.0, 12.0)).collect();
        gesture(&mut rc, rect, &o);
        assert_eq!(rc.zoomed(), Some(Selection::Whole));
    }

    #[test]
    fn strip_window_holds_slot_means() {
        let chart = ChartVar::playback(1440.0); // 1 s slots
        for i in 0..100 {
            chart.push_at(10.0 + i as f64 * 0.01, if i % 2 == 0 { 0.2 } else { 0.8 });
        }
        let w = chart.window(10.0, 11.0);
        assert_eq!(w.len(), 1, "the window stops at now (10.99 s): one slot");
        assert!((w[0].mean - 0.5).abs() < 1e-3, "noisy slot averages to the middle");
        assert!((w[0].lo - 0.2).abs() < 1e-6 && (w[0].hi - 0.8).abs() < 1e-6);
    }

    #[test]
    fn the_recorder_stacks_with_gauges() {
        use crate::desk::{Desk, LayoutStyle};
        use crate::var::Var;
        use crate::widgets::DialGauge;
        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        desk.add(DialGauge::new("Boiler", Var::new(40.0)));
        desk.add(RotaryChart::new("Chart", ChartVar::playback(8.0)));
        desk.add(DialGauge::new("Tach", Var::new(40.0)));
        let vp = Vec2::new(900.0, 460.0);
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let p = desk.main.placements();
        assert_eq!(p[0].rect.x as i32, p[1].rect.x as i32, "gauge and recorder share a column");
        assert!(matches!(p[1].fold, Fold::Open | Fold::Compact), "recorder stays readable: {:?}", p[1].fold);
    }

    #[test]
    fn redraw_pacing_follows_rotation_speed() {
        let mut fast = RotaryChart::new("fast", ChartVar::live(8.0));
        fast.on_layout(Rect::new(0.0, 0.0, 210.0, 200.0), Fold::Open);
        assert_eq!(fast.next_frame_in(), 0.0, "8 s turn moves several px per frame");

        let mut daily = RotaryChart::new("daily", ChartVar::live(86_400.0));
        daily.on_layout(Rect::new(0.0, 0.0, 210.0, 200.0), Fold::Open);
        assert_eq!(daily.next_frame_in(), 1.0, "day chart: once a second is plenty");

        let mut hourly = RotaryChart::new("hourly", ChartVar::live(3_600.0));
        hourly.on_layout(Rect::new(0.0, 0.0, 210.0, 200.0), Fold::Open);
        let h = hourly.next_frame_in();
        assert!(h > 0.5 && h <= 1.0, "hour chart rim moves ~0.13 px/s, got {h}");
    }

    #[test]
    fn star_menu_opens_save_branch_with_values_and_chart() {
        let (mut rc, rect, _) = laid_chart();
        let star = RotaryChart::star_at(rect);
        rc.input(&Event::PointerDown(star), rect, Fold::Open);
        let req = rc.take_radial_request().expect("star opens radial menu");
        assert!(rc.take_radial_request().is_none(), "one request per click");
        let save = req.nodes.iter().find(|n| n.label == "Save").expect("Save branch present");
        let crate::radial::RadialAction::Branch(kids) = &save.action else {
            panic!("Save should be a radial branch");
        };
        let children: Vec<&str> = kids.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(children, vec!["Values", "Chart"]);
    }

    #[test]
    fn save_values_from_radial_menu_prompts_filename_and_writes_csv() {
        let dir = std::env::temp_dir().join(format!("paperpulp_chart_csv_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chart = ChartVar::playback(60.0);
        for i in 0..40 {
            chart.push_at(i as f64 * 0.5, 0.25 + (i as f32 * 0.01));
        }
        let mut rc = RotaryChart::new("Boiler Pressure", chart).with_unit("PSI").with_save_dir(&dir);
        let rect = Rect::new(0.0, 0.0, 220.0, 210.0);
        rc.on_layout(rect, Fold::Open);

        rc.input(&Event::PointerDown(RotaryChart::star_at(rect)), rect, Fold::Open);
        let req = rc.take_radial_request().expect("radial request");
        req.target.send(CMD_SAVE_VALUES);
        rc.step(0.016);
        assert!(rc.is_saving() && rc.wants_keyboard(), "filename prompt should engage keyboard");

        let g = prompt_geom(rect);
        rc.input(&Event::PointerDown(g.clear.center()), rect, Fold::Open);
        for ch in "lunch_run".chars() {
            rc.input(&Event::Key(Key::Char(ch)), rect, Fold::Open);
        }
        rc.input(&Event::Key(Key::Enter), rect, Fold::Open);
        assert!(!rc.is_saving() && !rc.wants_keyboard());

        let saved = rc.last_saved().expect("saved csv path").to_path_buf();
        assert_eq!(saved.file_name().and_then(|s| s.to_str()), Some("lunch_run.csv"));
        let body = std::fs::read_to_string(&saved).expect("read csv");
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines[0], "time_s,value,lo,hi,unit,joined");
        assert!(lines.len() >= 10, "expected plotted rows, got {}", lines.len());
        assert!(lines[1].contains(",PSI,"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_chart_from_radial_menu_prompts_filename_and_writes_png() {
        let dir = std::env::temp_dir().join(format!("paperpulp_chart_png_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chart = ChartVar::playback(60.0);
        for i in 0..120 {
            let t = i as f64 * 0.25;
            chart.push_at(t, 0.5 + 0.3 * (t as f32 * 0.4).sin());
        }
        let mut rc = RotaryChart::new("Boiler Chart", chart).with_unit("PSI").with_save_dir(&dir);
        let rect = Rect::new(0.0, 0.0, 220.0, 210.0);
        rc.on_layout(rect, Fold::Open);

        rc.input(&Event::PointerDown(RotaryChart::star_at(rect)), rect, Fold::Open);
        let req = rc.take_radial_request().expect("radial request");
        req.target.send(CMD_SAVE_CHART);
        rc.step(0.016);
        assert!(rc.is_saving());

        let g = prompt_geom(rect);
        rc.input(&Event::PointerDown(g.clear.center()), rect, Fold::Open);
        for ch in "boiler_disc.png".chars() {
            rc.input(&Event::Key(Key::Char(ch)), rect, Fold::Open);
        }
        rc.input(&Event::PointerDown(g.save_btn.center()), rect, Fold::Open);
        assert!(!rc.is_saving());

        let saved = rc.last_saved().expect("saved png path").to_path_buf();
        assert_eq!(saved.file_name().and_then(|s| s.to_str()), Some("boiler_disc.png"));
        let bytes = std::fs::read(&saved).expect("read png");
        assert!(bytes.len() > 200 && &bytes[..8] == b"\x89PNG\r\n\x1a\n", "valid PNG signature");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_prompt_escape_cancels_without_writing_and_survives_scrunch() {
        use crate::desk::Desk;
        use crate::testkit::assert_scrunch_safe;
        let dir = std::env::temp_dir().join(format!("paperpulp_chart_cancel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chart = ChartVar::playback(30.0);
        chart.push_at(1.0, 0.5);
        let mut rc = RotaryChart::new("Cancel Test", chart.clone()).with_save_dir(&dir);
        let rect = Rect::new(0.0, 0.0, 220.0, 210.0);
        rc.on_layout(rect, Fold::Open);

        rc.input(&Event::PointerDown(RotaryChart::star_at(rect)), rect, Fold::Open);
        let req = rc.take_radial_request().expect("radial request");
        req.target.send(CMD_SAVE_VALUES);
        rc.step(0.016);
        rc.input(&Event::Key(Key::Escape), rect, Fold::Open);
        assert!(!rc.is_saving());
        assert!(rc.last_saved().is_none());
        assert!(!dir.exists(), "cancel must not create files");

        let mut desk = Desk::new();
        let mut rc2 = RotaryChart::new("Scrunch Save", chart).with_save_dir(&dir);
        rc2.begin_save(SaveKind::Values);
        desk.add(rc2);
        assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn desk_star_radial_save_branch_and_filename_prompt_end_to_end() {
        use crate::desk::Desk;
        let dir = std::env::temp_dir().join(format!("paperpulp_chart_desk_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chart = ChartVar::playback(60.0);
        for i in 0..80 {
            chart.push_at(i as f64 * 0.5, 0.35 + 0.25 * (i as f32 * 0.2).sin());
        }
        let mut desk = Desk::new();
        desk.add(RotaryChart::new("Line 4", chart).with_unit("PSI").with_save_dir(&dir));
        let vp = Vec2::new(420.0, 320.0);
        for _ in 0..10 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let rect = desk.active_rects()[0];
        let star = RotaryChart::star_at(rect);

        // 1. Click star -> top-level radial menu opens (petal 0 = Save branch)
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(star), Event::PointerUp(star)]);
        for _ in 0..20 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert!(desk.radial.is_open(), "star opens chart radial menu");
        assert_eq!(desk.radial.spoke_slots().len(), 3, "Save, Unroll, 1 turn");
        let save_slot = desk.radial.spoke_slots()[0].center;

        // 2. Click Save -> unfolds Values / Chart sub-wheel (2 spokes)
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(save_slot), Event::PointerUp(save_slot)]);
        for _ in 0..20 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert!(desk.radial.is_open(), "Save branch unfolds Values/Chart sub-wheel");
        assert_eq!(desk.radial.spoke_slots().len(), 2, "Values and Chart");

        // 3. Click Values (petal 0) -> closes radial and opens inline filename prompt on the chart card
        let val_slot = desk.radial.spoke_slots()[0].center;
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(val_slot), Event::PointerUp(val_slot)]);
        assert!(!desk.radial.is_open(), "picking Values closes radial");

        // 4. Press Enter right away to accept default timestamped filename
        let _ = desk.frame(vp, 0.016, &[Event::Key(Key::Enter)]);
        let files: Vec<_> = std::fs::read_dir(&dir)
            .expect("save dir created")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        assert_eq!(files.len(), 1, "one CSV written: {files:?}");
        assert_eq!(files[0].extension().and_then(|s| s.to_str()), Some("csv"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
