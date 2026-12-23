//! Analogue dial instruments: `DialGauge` (pressure / temperature / tachometer / fuel) and `WatchFace`.
//!
//! Both instruments fold cleanly across all four `Fold` tiers (`Open` dial -> `Compact` face
//! -> `Spine` live bar -> `Pip` status dot) and use smooth spring-damped needles.
//!
//! DialGauge function roadmap
//! --------------------------
//! *Units and bands.* Values are engineering units; the needle sits at `norm = (v − min)/(max − min)`
//! on a 270° sweep. Bands exist only when programmed (Rust `Option`s), like limits printed on a custom
//! dial face: an operating range draws a green arc, safety limits draw hatched red arcs out to the scale
//! ends, and the stretch between an operating edge and a safety limit on the same side draws yellow.
//!
//! *Zone state with hysteresis* `h = 2 %` of span. Unsafe is entered at a safety limit and left only once
//! the value is `h` back inside it. Normal (inside the operating range, or anywhere safe when no operating
//! range exists) is left only once the value is `h` outside it. Everything else is Caution. A value
//! parked on an edge therefore can't make the rim flicker.
//!
//! *Alarm latch, annunciator style.* Entering Unsafe latches an unacknowledged alarm and starts tracking
//! the worst value. Rim: Unsafe + unacknowledged → red flashing at 2 Hz (below the three-flashes-per-
//! second photosensitivity line); acknowledged-but-still-unsafe, or recovered-but-unacknowledged → steady
//! red; Caution → yellow/black hazard stripes; Normal → black. Acknowledging is deliberate: hub star, then
//! "Acknowledge alarm". A stray touch on the face (a sleeve, a palm on a plant touchscreen) never silences it.
//!
//! *Ghost needles.* Every `interval` seconds of monotonic time the needle position is captured into a ring
//! of `count`. Each ghost is a tapered quad whose vertex alpha runs from an age-faded tip opacity down to
//! zero at the hub, so the GPU interpolates the fade. Steady needles hide their ghosts underneath.
//!
//! *Min/max pointers.* Two 2/3-radius pointers left at the extremes seen.
//!
//! *Hub star menu.* A star on the needle hub opens a radial menu (acknowledge alarm, reset min/max, size).
//! Resets live there, a deliberate two-step, so a casual tap can't wipe the evidence. Size toggles the
//! digital readout to 3x, drawn *under* the needle so the needle is never hidden.
//!
//! *Alarm growth.* While an alarm is unacknowledged the dial springs out to fill its whole card (centre and
//! radius interpolate on one spring), then settles back once acknowledged: "have you seen this yet?". The
//! title rides on a plate above the grown dial so the operator still knows *which* gauge. The gauge also
//! asks its accordion for twice its normal share (`layout_weight`) and to be laid out first, so the card
//! itself grows and an alarming gauge is never the one folded away into a spine. The needle itself never
//! changes colour: it is the one line an operator must always find.
//!
//! *Liveries.* Face/ink palettes (classic, white, navy, forest, amber, brown) so gauges stay
//! recognisable when a resize moves them around. Band colours never change with livery (they carry
//! meaning), and each band gets a contrasting casing so green-on-forest or yellow-on-amber still reads.
//!
//! *Trend.* Roughly 1 s samples over a 10 s window; rate = slope from the oldest sample to the live value,
//! shown per chosen time unit, with a 0.5 %-of-span deadband so noise reads as "steady".

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::ops::RangeInclusive;
use web_time::Instant;

use crate::canvas::{Canvas, Vertex};
use crate::geom::{Rect, Vec2};
use crate::glyph;
use crate::motion::Spring;
use crate::piece::{BoundPiece, Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::{instrument, TEXT_LARGE, TEXT_NORMAL, TEXT_SMALL};

/// Hysteresis on every band edge, as a fraction of the gauge span.
const HYSTERESIS: f32 = 0.02;
/// Alarm flash frequency (Hz). Kept under the 3-flashes-per-second photosensitivity threshold.
const FLASH_HZ: f64 = 2.0;
/// Hub-star menu command IDs.
const CMD_ACK: &str = "gauge.ack";
const CMD_RESET_MIN_MAX: &str = "gauge.reset_min_max";
const CMD_SIZE: &str = "gauge.size";
/// Share of its accordion an unacknowledged alarm asks for, relative to normal.
const ALARM_LAYOUT_WEIGHT: f32 = 2.0;
/// Big-digit readout scale relative to the normal readout.
const BIG_DIGITS: f32 = 3.0;
/// Trend sampling interval and window (seconds).
const TREND_EVERY: f64 = 1.0;
const TREND_WINDOW: f64 = 10.0;
/// Most ghosts a gauge will keep (more is clutter, not information).
const MAX_GHOSTS: usize = 6;

const GREEN: [f32; 4] = [0.20, 0.66, 0.32, 0.95];
const YELLOW: [f32; 4] = [0.98, 0.80, 0.10, 1.0];
const RED: [f32; 4] = [0.90, 0.16, 0.12, 1.0];
const RED_DIM: [f32; 4] = [0.42, 0.08, 0.06, 1.0];
const RIM_BLACK: [f32; 4] = [0.07, 0.07, 0.08, 1.0];

/// Where the reading sits relative to the programmed bands.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum GaugeState {
    /// Inside the operating range (or anywhere safe if no operating range was programmed).
    Normal,
    /// Outside the operating range but within safety limits.
    Caution,
    /// Beyond a safety limit.
    Unsafe,
}

/// What the app can still see of a gauge after handing it to the desk: its state, an unacknowledged alarm, and
/// counters of operator actions (acknowledgements, min/max resets). Counters only grow; compare with a remembered
/// value to notice "someone just did that". Cheap to clone; updated every frame.
#[derive(Clone)]
pub struct GaugeWatch {
    state: Var<GaugeState>,
    alarm: Var<bool>,
    acks: Var<u32>,
    resets: Var<u32>,
}

impl GaugeWatch {
    fn new() -> Self {
        Self { state: Var::new(GaugeState::Normal), alarm: Var::new(false), acks: Var::new(0), resets: Var::new(0) }
    }
    pub fn state(&self) -> GaugeState {
        self.state.get()
    }
    /// A safety excursion happened and nobody has acknowledged it yet.
    pub fn alarm_unacknowledged(&self) -> bool {
        self.alarm.get()
    }
    /// How many times someone acknowledged this gauge's alarm.
    pub fn acknowledgements(&self) -> u32 {
        self.acks.get()
    }
    /// How many times someone reset this gauge's min/max pointers.
    pub fn min_max_resets(&self) -> u32 {
        self.resets.get()
    }
}

/// Time unit for the trend readout.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum TrendPer {
    Second,
    Minute,
    Hour,
}

impl TrendPer {
    fn secs(self) -> f32 {
        match self {
            TrendPer::Second => 1.0,
            TrendPer::Minute => 60.0,
            TrendPer::Hour => 3600.0,
        }
    }
    fn label(self) -> &'static str {
        match self {
            TrendPer::Second => "/s",
            TrendPer::Minute => "/min",
            TrendPer::Hour => "/h",
        }
    }
}

/// Small five-pointed star: PaperPulp's one sign for "there's a menu here" (gauge hubs, question bubbles).
pub(crate) fn draw_star(c: &mut dyn Canvas, center: Vec2, radius: f32, color: [f32; 4]) {
    let mut verts = Vec::with_capacity(11);
    verts.push(Vertex { pos: [center.x, center.y], color });
    for i in 0..10 {
        let a = -FRAC_PI_2 + i as f32 * PI / 5.0;
        let rr = if i % 2 == 0 { radius } else { radius * 0.42 };
        verts.push(Vertex { pos: [center.x + a.cos() * rr, center.y + a.sin() * rr], color });
    }
    let mut idx = Vec::with_capacity(30);
    for i in 0..10u32 {
        idx.extend_from_slice(&[0, 1 + i, 1 + (i + 1) % 10]);
    }
    c.push_raw_triangles(&verts, &idx);
}

/// Dial face palette. Safety colours (green/yellow/red bands, red alarm rim) are the same in every livery.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Livery {
    /// The desk theme's dark-grey face (default).
    Classic,
    /// True black face, white markings.
    Black,
    /// White face, black ticks and needle: the classic industrial gauge.
    White,
    Navy,
    Forest,
    Amber,
    Brown,
}

/// Resolved colours for one livery.
#[derive(Copy, Clone, Debug)]
struct Paint {
    face: [f32; 4],
    ink: [f32; 4],
    muted: [f32; 4],
    needle: [f32; 4],
    scale: [f32; 4],
    status: [f32; 4],
    /// Casing drawn under bands so they stand off the face.
    casing: [f32; 4],
}

impl Livery {
    fn paint(self, theme: &Theme) -> Paint {
        let dark_casing = [0.0, 0.0, 0.0, 0.55];
        let light_casing = [1.0, 1.0, 1.0, 0.55];
        let p = |face: [f32; 3], ink: [f32; 3], muted: [f32; 3], needle: [f32; 3], status: [f32; 3], casing| Paint {
            face: [face[0], face[1], face[2], 1.0],
            ink: [ink[0], ink[1], ink[2], 1.0],
            muted: [muted[0], muted[1], muted[2], 1.0],
            needle: [needle[0], needle[1], needle[2], 1.0],
            scale: [ink[0], ink[1], ink[2], 0.22],
            status: [status[0], status[1], status[2], 1.0],
            casing,
        };
        match self {
            Livery::Classic => Paint {
                face: theme.track,
                ink: theme.ink,
                muted: theme.ink_muted,
                needle: theme.accent,
                scale: [theme.rim[0], theme.rim[1], theme.rim[2], 0.45],
                status: [0.72, 0.62, 0.38, 1.0],
                casing: dark_casing,
            },
            // Colour values are linear light (the renderer brightens them on screen), hence the low numbers.
            Livery::White => p([0.96, 0.95, 0.92], [0.02, 0.02, 0.025], [0.10, 0.10, 0.11], [0.02, 0.02, 0.03], [0.16, 0.11, 0.02], dark_casing),
            Livery::Black => p([0.0, 0.0, 0.0], [0.97, 0.97, 0.97], [0.55, 0.55, 0.57], [1.00, 0.78, 0.25], [1.00, 0.78, 0.25], light_casing),
            Livery::Navy => p([0.012, 0.022, 0.075], [0.93, 0.94, 0.97], [0.55, 0.62, 0.78], [0.98, 0.86, 0.40], [0.98, 0.86, 0.40], light_casing),
            Livery::Forest => p([0.010, 0.048, 0.022], [0.95, 0.94, 0.87], [0.60, 0.70, 0.60], [0.98, 0.96, 0.90], [0.95, 0.88, 0.62], light_casing),
            Livery::Amber => p([0.070, 0.036, 0.006], [1.00, 0.88, 0.60], [0.78, 0.62, 0.36], [1.00, 0.97, 0.90], [1.00, 0.88, 0.60], light_casing),
            Livery::Brown => p([0.075, 0.042, 0.024], [0.95, 0.90, 0.80], [0.70, 0.60, 0.48], [0.98, 0.82, 0.48], [0.98, 0.82, 0.48], light_casing),
        }
    }
}

/// How the bezel is drawn this frame.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum RimMode {
    Black,
    Hazard,
    RedSteady,
    RedFlashOn,
    RedFlashOff,
}

/// Swept 270° analogue dial gauge with optional printed operating/safety bands, a latched safety alarm,
/// ghost needles, min/max drag pointers and a trend readout.
///
/// Driven by a `Var<f32>` in engineering units (PSI, °C, kRPM…). With `.with_interactive(true)` it also
/// works as a direct-manipulation rotary control you can grab or scroll.
pub struct DialGauge {
    /// The letters shown when folded to a spine, chosen by the enclosing accordion to be unique among neighbours.
    mark: String,
    title: String,
    unit: String,
    min_val: f32,
    max_val: f32,
    value: Var<f32>,
    /// Needle position, normalized 0..=1.
    needle: Spring,
    end_labels: Option<(&'static str, &'static str)>,

    operating: Option<(f32, f32)>,
    safety_low: Option<f32>,
    safety_high: Option<f32>,
    state: GaugeState,
    alarm_unacked: bool,
    /// Worst value of the current/last unacknowledged excursion, and whether it was on the high side.
    excursion: Option<(f32, bool)>,

    /// `(interval_secs, count)`.
    ghost_cfg: Option<(f64, usize)>,
    /// Captured needle positions (normalized), oldest first.
    ghosts: VecDeque<f32>,
    next_ghost: f64,

    show_min_max: bool,
    /// Lowest and highest values seen since the last reset (engineering units).
    seen: Option<(f32, f32)>,

    livery: Livery,
    big_digits: bool,
    /// 0 = normal readout, 1 = big digits.
    digit_scale: Spring,
    /// 0 = normal dial, 1 = grown to fill the card (alarm unacknowledged).
    grow: Spring,
    menu: RadialVar,
    menu_request: Option<RadialRequest>,

    trend: Option<TrendPer>,
    trend_samples: VecDeque<(f64, f32)>,
    next_trend: f64,

    status: Option<Var<&'static str>>,
    interactive: bool,
    dragging: bool,
    color: Option<Var<[f32; 3]>>,

    clock_start: Instant,
    clock_manual: Option<f64>,
    watch: GaugeWatch,
    /// Optional stale-signal timeout (seconds). `None` disables timeout-based staleness (`NaN` still triggers stale).
    stale_after: Option<f64>,
    /// Gauge clock timestamp of the last fresh finite reading.
    last_fresh_at: f64,
    /// Last observed `value.writes()` count.
    last_writes: u64,
    /// Gauge clock timestamp when the gauge entered stale/NaN state (`None` = fresh).
    stale_since: Option<f64>,
}

impl DialGauge {
    /// A plain 0..=100 % gauge with no bands. Add ranges, bands and extras with the builders.
    pub fn new(title: impl Into<String>, value: Var<f32>) -> Self {
        let mut g = Self {
            mark: String::new(),
            title: title.into(),
            unit: String::from("%"),
            min_val: 0.0,
            max_val: 100.0,
            needle: Spring::snappy(0.0),
            value,
            end_labels: None,
            operating: None,
            safety_low: None,
            safety_high: None,
            state: GaugeState::Normal,
            alarm_unacked: false,
            excursion: None,
            ghost_cfg: None,
            ghosts: VecDeque::new(),
            next_ghost: 0.0,
            show_min_max: false,
            seen: None,
            livery: Livery::Classic,
            big_digits: false,
            digit_scale: Spring::snappy(0.0),
            grow: Spring::tactile(0.0),
            menu: RadialVar::new(),
            menu_request: None,
            trend: None,
            trend_samples: VecDeque::new(),
            next_trend: 0.0,
            status: None,
            interactive: true,
            dragging: false,
            color: None,
            clock_start: Instant::now(),
            clock_manual: None,
            watch: GaugeWatch::new(),
            stale_after: None,
            last_fresh_at: 0.0,
            last_writes: 0,
            stale_since: None,
        };
        g.last_writes = g.value.writes();
        if !g.value.get().is_finite() {
            g.stale_since = Some(0.0);
        }
        g.needle = Spring::snappy(g.norm(g.value.get()));
        g
    }

    /// Preset tachometer: `0..=8` kRPM with a redline (safety high) at 6.4 kRPM.
    pub fn tachometer(title: impl Into<String>, krpm: Var<f32>) -> Self {
        Self::new(title, krpm).with_range(0.0, 8.0, "kRPM").with_safety_high(6.4)
    }

    /// Preset fuel gauge: `0..=100` % from E to F; below the 22 % reserve is caution (no safety limit).
    pub fn fuel(title: impl Into<String>, percent: Var<f32>) -> Self {
        let mut g = Self::new(title, percent).with_range(0.0, 100.0, "FUEL").with_operating(22.0..=100.0);
        g.end_labels = Some(("E", "F"));
        g
    }

    /// Preset percentage gauge (`0..=100 %`).
    pub fn percent(title: impl Into<String>, pct: Var<f32>) -> Self {
        Self::new(title, pct).with_range(0.0, 100.0, "%")
    }

    /// Preset temperature gauge (`0..=120 °C`, operating `20..=85`, safety high `100`).
    pub fn temperature(title: impl Into<String>, celsius: Var<f32>) -> Self {
        Self::new(title, celsius)
            .with_range(0.0, 120.0, "°C")
            .with_operating(20.0..=85.0)
            .with_safety_high(100.0)
    }

    /// Preset DC battery/rail voltage gauge (`0..=15 V`, operating `11.5..=14.4`, safety low `10.5`, high `14.8`).
    pub fn voltage(title: impl Into<String>, volts: Var<f32>) -> Self {
        Self::new(title, volts)
            .with_range(0.0, 15.0, "V")
            .with_operating(11.5..=14.4)
            .with_safety_low(10.5)
            .with_safety_high(14.8)
    }

    /// Declare the gauge stale if no new finite update arrives within `secs` seconds.
    /// Useful for slow-polling sensors where you decide how long silence means lost signal.
    pub fn with_stale_after(mut self, secs: f64) -> Self {
        self.stale_after = (secs.is_finite() && secs > 0.0).then_some(secs);
        self
    }

    /// Whether the gauge is currently showing the stale / NaN OFF flag.
    pub fn is_stale(&self) -> bool {
        self.stale_since.is_some()
    }

    /// Seconds elapsed since this gauge went stale (or received `NaN`); `0.0` when fresh.
    pub fn stale_secs(&self) -> f32 {
        match self.stale_since {
            Some(since) => (self.now() - since).max(0.0) as f32,
            None => 0.0,
        }
    }

    /// Needle shrink progress while stale: ramps smoothly from `0.0` (full pointer) to `1.0`
    /// (small non-directional round hub dot) over 10 seconds.
    pub fn needle_shrink(&self) -> f32 {
        (self.stale_secs() / 10.0).clamp(0.0, 1.0)
    }

    /// Half-second blinking phase of the red-and-white OFF flag (`true` = visible, `false` = invisible).
    fn stale_flag_visible(&self) -> bool {
        self.stale_since.is_some() && ((self.stale_secs() * 2.0).floor() as u64) % 2 == 0
    }

    pub fn with_range(mut self, min_val: f32, max_val: f32, unit: impl Into<String>) -> Self {
        self.min_val = min_val;
        self.max_val = if max_val > min_val { max_val } else { min_val + 1.0 };
        self.unit = unit.into();
        self.needle = Spring::snappy(self.norm(self.value.get()));
        self
    }

    /// Normal operating range (green arc). Leave it out and there is no green arc.
    pub fn with_operating(mut self, range: RangeInclusive<f32>) -> Self {
        let (a, b) = (*range.start(), *range.end());
        self.operating = Some((a.min(b), a.max(b)));
        self
    }

    /// Low safety limit (red arc from the scale start). Leave it out and there is none.
    pub fn with_safety_low(mut self, limit: f32) -> Self {
        self.safety_low = Some(limit);
        self
    }

    /// High safety limit (red arc to the scale end). Leave it out and there is none.
    pub fn with_safety_high(mut self, limit: f32) -> Self {
        self.safety_high = Some(limit);
        self
    }

    /// Ghost needles: capture the needle every `interval_secs`, show the last `count` (oldest faintest).
    /// `interval_secs <= 0` or `count == 0` means no ghosts.
    pub fn with_ghosts(mut self, interval_secs: f32, count: usize) -> Self {
        self.ghost_cfg = (interval_secs > 0.0 && count > 0).then(|| (interval_secs as f64, count.min(MAX_GHOSTS)));
        self
    }

    /// Min/max drag pointers (2/3 radius). Reset them from the hub-star menu.
    pub fn with_min_max(mut self) -> Self {
        self.show_min_max = true;
        self
    }

    /// Trend readout (`+2.1/min`, `steady`) beside the unit.
    pub fn with_trend(mut self, per: TrendPer) -> Self {
        self.trend = Some(per);
        self
    }

    /// Status word supplied by the app (`"STARTUP"`, `"SHUTDOWN"`); empty string shows nothing.
    /// The gauge never guesses machine state; it only shows what the app says.
    pub fn with_status(mut self, status: Var<&'static str>) -> Self {
        self.status = Some(status);
        self
    }

    /// Start with the 3x digital readout (also toggled from the hub-star menu).
    pub fn with_big_digits(mut self, yes: bool) -> Self {
        self.big_digits = yes;
        self.digit_scale = Spring::snappy(if yes { 1.0 } else { 0.0 });
        self
    }

    pub fn big_digits(&self) -> bool {
        self.big_digits
    }

    /// Face palette; see [`Livery`].
    pub fn with_livery(mut self, livery: Livery) -> Self {
        self.livery = livery;
        self
    }

    pub fn with_interactive(mut self, yes: bool) -> Self {
        self.interactive = yes;
        self
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }

    pub fn value_var(&self) -> Var<f32> {
        self.value.clone()
    }

    pub fn state(&self) -> GaugeState {
        self.state
    }

    /// A handle that keeps reporting this gauge's state and operator actions after it is added to a desk.
    pub fn watch(&self) -> GaugeWatch {
        self.watch.clone()
    }

    /// True while a safety excursion has happened and nobody has acknowledged it.
    pub fn alarm_unacknowledged(&self) -> bool {
        self.alarm_unacked
    }

    /// Worst value of the latched excursion, if one is latched or still in progress.
    pub fn excursion_worst(&self) -> Option<f32> {
        self.excursion.map(|(v, _)| v)
    }

    /// Acknowledge the alarm: stops the flash. A still-unsafe gauge stays steady red until it recovers.
    pub fn acknowledge(&mut self) {
        self.watch.acks.set(self.watch.acks.get() + 1);
        self.watch.alarm.set(false);
        self.alarm_unacked = false;
        if self.state != GaugeState::Unsafe {
            self.excursion = None;
        }
    }

    /// Put the min/max pointers back on the current value.
    pub fn reset_min_max(&mut self) {
        self.watch.resets.set(self.watch.resets.get() + 1);
        let v = self.value.get();
        self.seen = v.is_finite().then_some((v, v));
    }

    /// Lowest and highest values seen since the last reset.
    pub fn min_max(&self) -> Option<(f32, f32)> {
        self.seen
    }

    /// Current trend in units per chosen time unit (`None` until enough history, or trend not enabled).
    pub fn trend_rate(&self) -> Option<f32> {
        let per = self.trend?;
        self.rate_per_sec().map(|r| r * per.secs())
    }

    // ---- internals -------------------------------------------------------------------------------

    fn now(&self) -> f64 {
        self.clock_manual.unwrap_or_else(|| self.clock_start.elapsed().as_secs_f64())
    }

    #[cfg(test)]
    fn set_clock(&mut self, t: f64) {
        self.clock_manual = Some(t);
    }

    fn span(&self) -> f32 {
        (self.max_val - self.min_val).max(1e-6)
    }

    fn norm(&self, v: f32) -> f32 {
        if v.is_finite() {
            ((v - self.min_val) / self.span()).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn classify(&self, v: f32) -> GaugeState {
        let h = HYSTERESIS * self.span();
        let beyond = |slack: f32| {
            self.safety_high.is_some_and(|s| v >= s - slack) || self.safety_low.is_some_and(|s| v <= s + slack)
        };
        let unsafe_now = if self.state == GaugeState::Unsafe { beyond(h) } else { beyond(0.0) };
        if unsafe_now {
            return GaugeState::Unsafe;
        }
        let normal_now = match self.operating {
            None => true,
            Some((lo, hi)) => {
                let m = if self.state == GaugeState::Normal { h } else { 0.0 };
                v >= lo - m && v <= hi + m
            }
        };
        if normal_now {
            GaugeState::Normal
        } else {
            GaugeState::Caution
        }
    }

    fn observe(&mut self, v: f32, now: f64) {
        let next = self.classify(v);
        if next == GaugeState::Unsafe {
            let high = self.safety_high.is_some_and(|s| v >= s - HYSTERESIS * self.span());
            if self.state != GaugeState::Unsafe {
                self.alarm_unacked = true;
                // Heard as well as seen: Read aloud (if the reader wants alarms) or a screen reader cuts in with it.
                let unit = if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) };
                crate::speech::say(format!("{}: alarm, {}{unit}", self.title, self.format_value(v)), crate::speech::SpeechKind::Alarm);
                self.excursion = match self.excursion {
                    Some((w, side)) if side == high => Some((if high { w.max(v) } else { w.min(v) }, high)),
                    _ => Some((v, high)),
                };
            } else if let Some((w, side)) = self.excursion {
                self.excursion = Some((if side { w.max(v) } else { w.min(v) }, side));
            }
        } else if !self.alarm_unacked {
            self.excursion = None;
        }
        self.state = next;

        self.seen = Some(match self.seen {
            Some((lo, hi)) => (lo.min(v), hi.max(v)),
            None => (v, v),
        });

        if let Some((interval, count)) = self.ghost_cfg {
            if now >= self.next_ghost {
                self.ghosts.push_back(self.norm(v));
                while self.ghosts.len() > count {
                    self.ghosts.pop_front();
                }
                self.next_ghost = now + interval;
            }
        }

        if self.trend.is_some() && now >= self.next_trend {
            self.trend_samples.push_back((now, v));
            while self.trend_samples.front().is_some_and(|&(t, _)| now - t > TREND_WINDOW) {
                self.trend_samples.pop_front();
            }
            self.next_trend = now + TREND_EVERY;
        }
    }

    fn rate_per_sec(&self) -> Option<f32> {
        let &(t0, v0) = self.trend_samples.front()?;
        let now = self.now();
        let v = self.value.get();
        let dt = (now - t0) as f32;
        if dt < 2.0 || !v.is_finite() {
            return None;
        }
        if (v - v0).abs() < 0.005 * self.span() {
            return Some(0.0);
        }
        Some((v - v0) / dt)
    }

    fn flash_on(&self) -> bool {
        // Reduced motion: a latched alarm glows steadily rather than flashing (also kinder to photosensitive eyes).
        crate::motion::reduce_motion() || (self.now() * FLASH_HZ).fract() < 0.5
    }

    fn rim_mode(&self) -> RimMode {
        match (self.state, self.alarm_unacked) {
            (GaugeState::Unsafe, true) => {
                if self.flash_on() {
                    RimMode::RedFlashOn
                } else {
                    RimMode::RedFlashOff
                }
            }
            (GaugeState::Unsafe, false) | (_, true) => RimMode::RedSteady,
            (GaugeState::Caution, false) => RimMode::Hazard,
            (GaugeState::Normal, false) => RimMode::Black,
        }
    }

    /// The needle's colour never depends on state: it's the one line an operator must always find.
    fn needle_color(&self, theme: &Theme) -> [f32; 4] {
        self.color
            .as_ref()
            .map(|c| {
                let rgb = c.get();
                [rgb[0], rgb[1], rgb[2], 1.0]
            })
            .unwrap_or(self.livery.paint(theme).needle)
    }

    fn menu_nodes(&self) -> Vec<RadialNode> {
        let mut nodes =
            vec![RadialNode::leaf("Acknowledge alarm", CMD_ACK).with_glyph(glyph::ok).with_color([0.90, 0.16, 0.12])];
        if self.show_min_max {
            nodes.push(RadialNode::leaf("Reset min/max", CMD_RESET_MIN_MAX).with_glyph(glyph::undo));
        }
        // One petal that flip-flops the readout: DIGITAL makes the digits big, digital puts them back. (Not "size":
        // that word belongs to text size, and two Sizes in one menu would compete.)
        let size_label = if self.big_digits { "digital" } else { "DIGITAL" };
        nodes.push(RadialNode::leaf(size_label, CMD_SIZE).with_glyph(glyph::zoom));
        nodes
    }

    fn run_command(&mut self, cmd: &str) {
        match cmd {
            CMD_ACK => self.acknowledge(),
            CMD_RESET_MIN_MAX => self.reset_min_max(),
            CMD_SIZE => self.big_digits = !self.big_digits,
            _ => {}
        }
    }

    fn draw_star(c: &mut dyn Canvas, center: Vec2, radius: f32, color: [f32; 4]) {
        draw_star(c, center, radius, color);
    }

    /// Status colour for folded views and accordion pips.
    fn lamp_color(&self, theme: &Theme) -> [f32; 4] {
        match self.rim_mode() {
            RimMode::Black => self.needle_color(theme),
            RimMode::Hazard => YELLOW,
            RimMode::RedSteady | RimMode::RedFlashOn => RED,
            RimMode::RedFlashOff => RED_DIM,
        }
    }

    /// Dial centre and radius inside `rect` (shared by drawing and pointer mapping).
    fn dial(rect: Rect) -> (Vec2, f32) {
        let top_pad = 24.0;
        let usable_h = (rect.h - top_pad - 12.0).max(20.0);
        let usable_w = (rect.w - 20.0).max(20.0);
        let r = (usable_w.min(usable_h) * 0.44).max(16.0);
        let center = Vec2::new(rect.center().x, rect.y + top_pad + usable_h * 0.52);
        (center, r)
    }

    /// Dial geometry right now: the resting dial, sprung out toward filling the card while an alarm waits
    /// to be acknowledged. Used by drawing *and* input so the hub star is always where it's drawn.
    fn dial_now(&self, rect: Rect) -> (Vec2, f32) {
        let (c0, r0) = Self::dial(rect);
        let k = self.grow.value.clamp(0.0, 1.0);
        if k <= 0.0005 {
            return (c0, r0);
        }
        // Leave room for the bezel and its alarm glow (~0.19 r + 2 px outside the face).
        let half = rect.w.min(rect.h) * 0.5 - 2.0;
        let r1 = (half / 1.19).max(r0);
        let c1 = rect.center();
        (Vec2::new(c0.x + (c1.x - c0.x) * k, c0.y + (c1.y - c0.y) * k), r0 + (r1 - r0) * k)
    }

    fn hub_radius(r: f32) -> f32 {
        (r * 0.12).clamp(4.0, 7.5)
    }

    #[inline]
    fn angle_for(t: f32) -> f32 {
        PI * 0.75 + t.clamp(0.0, 1.0) * PI * 1.50
    }

    fn polar(c: Vec2, a: f32, rad: f32) -> Vec2 {
        Vec2::new(c.x + a.cos() * rad, c.y + a.sin() * rad)
    }

    fn set_from_pointer(&mut self, p: Vec2, rect: Rect) {
        let (c, _) = self.dial_now(rect);
        let mut rel = (p.y - c.y).atan2(p.x - c.x) - PI * 0.75;
        rel = rel.rem_euclid(TAU);
        let sweep = PI * 1.50;
        let n = if rel <= sweep {
            rel / sweep
        } else if rel - sweep < (TAU - sweep) * 0.5 {
            1.0
        } else {
            0.0
        };
        let v = self.min_val + n.clamp(0.0, 1.0) * self.span();
        self.value.set(v);
        self.needle.set_target(n);
    }

    #[allow(clippy::too_many_arguments)]
    fn stroke_arc(c: &mut dyn Canvas, center: Vec2, radius: f32, t0: f32, t1: f32, steps: usize, width: f32, color: [f32; 4]) {
        if steps == 0 || t1 <= t0 {
            return;
        }
        let pts: Vec<Vec2> = (0..=steps)
            .map(|i| Self::polar(center, Self::angle_for(t0 + (t1 - t0) * (i as f32 / steps as f32)), radius))
            .collect();
        c.stroke_polyline(&pts, width, color);
    }

    /// Red arc with dark radial hatching, so "danger" isn't carried by colour alone.
    fn hatched_arc(c: &mut dyn Canvas, center: Vec2, radius: f32, t0: f32, t1: f32, width: f32) {
        if t1 <= t0 {
            return;
        }
        Self::stroke_arc(c, center, radius, t0, t1, 16, width, RED);
        let arc_len = (t1 - t0) * PI * 1.5 * radius;
        let n = (arc_len / 4.5).floor().max(1.0) as usize;
        for i in 0..=n {
            let a = Self::angle_for(t0 + (t1 - t0) * i as f32 / n as f32);
            c.stroke_line(
                Self::polar(center, a + 0.03, radius - width * 0.6),
                Self::polar(center, a - 0.03, radius + width * 0.6),
                0.9,
                [0.22, 0.04, 0.03, 0.85],
            );
        }
    }

    fn draw_rim(&self, c: &mut dyn Canvas, center: Vec2, r: f32) {
        let rim_w = (r * 0.07).clamp(2.5, 6.0);
        let rr = r + 1.0 + rim_w * 0.5;
        match self.rim_mode() {
            RimMode::Black => c.stroke_circle(center, rr, rim_w, RIM_BLACK),
            RimMode::RedSteady => c.stroke_circle(center, rr, rim_w, RED),
            RimMode::RedFlashOn => {
                // "Internal LED" glow just outside the bezel.
                c.stroke_circle(center, rr + rim_w * 0.9, rim_w * 1.6, [1.0, 0.25, 0.18, 0.28]);
                c.stroke_circle(center, rr, rim_w, RED);
            }
            RimMode::RedFlashOff => c.stroke_circle(center, rr, rim_w, RED_DIM),
            RimMode::Hazard => {
                // Half the bezel width: noticeable without shouting over the dial.
                let hw = rim_w * 0.5;
                let rr = r + 1.0 + hw * 0.5;
                c.stroke_circle(center, rr, hw, RIM_BLACK);
                let (ri, ro) = (rr - hw * 0.5, rr + hw * 0.5);
                let stripe = (rim_w * 1.4).max(4.0);
                let n = ((TAU * rr) / (2.0 * stripe)).round().max(6.0) as usize;
                let skew = hw * 1.6 / ro;
                let mut verts = Vec::with_capacity(n * 4);
                let mut idx = Vec::with_capacity(n * 6);
                for k in 0..n {
                    let a0 = k as f32 * TAU / n as f32;
                    let a1 = a0 + TAU / (2 * n) as f32;
                    let base = verts.len() as u32;
                    for (a, rad) in [(a0, ri), (a1, ri), (a0 + skew, ro), (a1 + skew, ro)] {
                        let p = Self::polar(center, a, rad);
                        verts.push(Vertex { pos: [p.x, p.y], color: YELLOW });
                    }
                    idx.extend_from_slice(&[base, base + 1, base + 2, base + 1, base + 3, base + 2]);
                }
                c.push_raw_triangles(&verts, &idx);
            }
        }
    }

    /// Ghost needle: tapered quad, `alpha` at the tip fading to nothing at the hub.
    fn draw_ghost(c: &mut dyn Canvas, center: Vec2, r: f32, norm: f32, rgb: [f32; 4], alpha: f32) {
        let a = Self::angle_for(norm);
        let (dir, perp) = (Vec2::new(a.cos(), a.sin()), Vec2::new(-a.sin(), a.cos()));
        let tip = Vec2::new(center.x + dir.x * r * 0.78, center.y + dir.y * r * 0.78);
        let (wb, wt) = (1.8, 1.1);
        let clear = [rgb[0], rgb[1], rgb[2], 0.0];
        let lit = [rgb[0], rgb[1], rgb[2], alpha];
        let v = |p: Vec2, w: f32, s: f32, col: [f32; 4]| Vertex { pos: [p.x + perp.x * w * s, p.y + perp.y * w * s], color: col };
        let verts = [v(center, wb, -1.0, clear), v(center, wb, 1.0, clear), v(tip, wt, -1.0, lit), v(tip, wt, 1.0, lit)];
        c.push_raw_triangles(&verts, &[0, 1, 2, 1, 3, 2]);
    }

    /// Shrink `text` from `size` toward `min_size` until it fits `max_w`; if it still doesn't, trim it
    /// with "..". Labels must stay readable and must never spill outside their card.
    fn fit_text(c: &mut dyn Canvas, role: FontRole, text: &str, max_w: f32, size: f32, min_size: f32) -> (String, f32) {
        let mut sz = size;
        while sz > min_size && c.measure_text(role, text, sz).x > max_w {
            sz -= 0.5;
        }
        if c.measure_text(role, text, sz).x <= max_w {
            return (text.to_string(), sz);
        }
        let mut chars: Vec<char> = text.chars().collect();
        while !chars.is_empty() {
            chars.pop();
            let trimmed: String = chars.iter().collect::<String>() + "..";
            if c.measure_text(role, &trimmed, sz).x <= max_w {
                return (trimmed, sz);
            }
        }
        (String::new(), sz)
    }

    fn format_value(&self, v: f32) -> String {
        if self.span() <= 12.0 {
            format!("{v:.1}")
        } else {
            format!("{v:.0}")
        }
    }

    fn trend_text(&self) -> Option<String> {
        let per = self.trend?;
        let r = self.rate_per_sec()? * per.secs();
        if r == 0.0 {
            return Some(String::from("steady"));
        }
        let mag = r.abs();
        let num = if mag >= 100.0 {
            format!("{mag:.0}")
        } else if mag >= 1.0 {
            format!("{mag:.1}")
        } else {
            format!("{mag:.2}")
        };
        Some(format!("{}{}{}", if r > 0.0 { "+" } else { "-" }, num, per.label()))
    }

    /// Message shown on the upper face: alarm text beats the app's status word. The second string is a
    /// shorter fallback for small dials.
    fn face_message(&self) -> Option<(String, String, [f32; 4])> {
        if let Some((worst, high)) = self.excursion {
            let side = if high { "HIGH" } else { "LOW" };
            return Some(if self.state == GaugeState::Unsafe {
                (String::from(side), String::from(side), RED)
            } else {
                (format!("WAS {} {}", side, self.format_value(worst)), format!("{}!", self.format_value(worst)), RED)
            });
        }
        let s = self.status.as_ref().map(|v| v.get()).unwrap_or("");
        (!s.is_empty()).then(|| (s.to_string(), s.to_string(), self.livery.paint(&Theme::default()).status))
    }
}

impl BoundPiece for DialGauge {
    type Value = f32;
    fn var(&self) -> Var<f32> {
        self.value.clone()
    }
}

impl Piece for DialGauge {
    fn wordiness(&self) -> f32 {
        0.25 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        let v = self.value.get();
        let unit = if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) };
        let d = crate::describe::Description::new(crate::describe::Role::Gauge, self.title.clone())
            .value(format!("{}{unit}", self.format_value(v)))
            .numeric(v as f64, self.min_val as f64, self.max_val as f64, 0.0);
        match (self.state, self.alarm_unacked) {
            (GaugeState::Unsafe, true) => d.alarm("alarm, not acknowledged"),
            (GaugeState::Unsafe, false) => d.alarm("alarm"),
            (GaugeState::Caution, _) => d.alarm("caution"),
            (GaugeState::Normal, _) => d,
        }
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Space | Key::Enter if matches!(fold, Fold::Open | Fold::Compact) => {
                // Same menu as the hub star (acknowledge, resets, digit size); arrows and Enter pick in it.
                let (center, _) = self.dial_now(rect);
                self.menu_request =
                    Some(RadialRequest { anchor: center, title: self.title.clone(), nodes: self.menu_nodes(), target: self.menu.clone() });
                Touch::CONSUMED
            }
            Key::Space | Key::Enter => crate::piece::click_center(self, rect, fold),
            _ => Touch::NONE,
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

    /// Round dials stack with other round dials in Stack layouts, instead of each claiming a whole column.
    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        "dial"
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(168.0, 168.0),
            Fold::Compact => Vec2::new(96.0, 96.0),
            Fold::Spine => Vec2::new(30.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        self.lamp_color(theme)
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
        let (center, r) = self.dial_now(rect);
        let hub_r = Self::hub_radius(r);
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if p.dist(center) <= hub_r * 1.8 {
                    // Hub star: open the gauge's menu (acknowledge, resets).
                    self.menu_request = Some(RadialRequest {
                        anchor: p,
                        title: self.title.clone(),
                        nodes: self.menu_nodes(),
                        target: self.menu.clone(),
                    });
                    return Touch::CONSUMED;
                }
                if self.interactive {
                    self.dragging = true;
                    self.set_from_pointer(p, rect);
                    return Touch::CHANGED;
                }
                Touch::NONE
            }
            Event::PointerMove(p) => {
                if self.dragging {
                    self.set_from_pointer(p, rect);
                    return Touch::CHANGED;
                }
                Touch::NONE
            }
            Event::PointerUp(_) if self.dragging => {
                self.dragging = false;
                Touch::CONSUMED
            }
            Event::Scroll(p, dy) if self.interactive && rect.contains(p) => {
                let v = (self.value.get() + dy * 0.04 * self.span()).clamp(self.min_val, self.max_val);
                self.value.set(v);
                self.needle.set_target(self.norm(v));
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        // A moving needle, a growing card or changing digits: every frame. A new value wakes the desk by itself
        // (the value is a `Var`), so a still gauge sleeps until its reading actually moves.
        if !self.needle.is_settled() || !self.grow.is_settled() || !self.digit_scale.is_settled() {
            return 0.0;
        }
        let now = self.now();
        let mut wait = f32::INFINITY;
        // An unacknowledged alarm flashes at FLASH_HZ, focused or not: wake for each on/off edge.
        if self.state == GaugeState::Unsafe && self.alarm_unacked && !crate::motion::reduce_motion() {
            let phase = (now * FLASH_HZ).fract();
            let edge = if phase < 0.5 { 0.5 } else { 1.0 };
            wait = wait.min(((edge - phase) / FLASH_HZ) as f32);
        }
        let cur = self.norm(self.value.get());
        // Ghost needles: keep capturing on schedule until the trail has caught up with the needle.
        if let Some((_, count)) = self.ghost_cfg {
            if self.ghosts.len() < count || self.ghosts.iter().any(|g| (g - cur).abs() > 1e-4) {
                wait = wait.min((self.next_ghost - now).max(0.0) as f32);
            }
        }
        // Trend readout: keep sampling until it reads "steady".
        if self.trend.is_some() {
            let v = self.value.get();
            if self.trend_samples.iter().any(|&(_, s)| (s - v).abs() > 1e-6) {
                wait = wait.min((self.next_trend - now).max(0.0) as f32);
            }
        }
        if let Some(since) = self.stale_since {
            let elapsed = (now - since).max(0.0);
            if elapsed < 10.0 {
                // Smoothly animate the 10-second needle shrink into a non-directional dot.
                wait = wait.min(1.0 / 30.0);
            } else {
                // Wake precisely on each 0.5 s red-and-white OFF flag blink edge.
                let phase = (elapsed * 2.0).fract();
                wait = wait.min(((1.0 - phase) * 0.5).max(0.01) as f32);
            }
        } else if let Some(timeout) = self.stale_after {
            let rem = (self.last_fresh_at + timeout - now).max(0.0);
            wait = wait.min(rem as f32);
        }
        wait
    }

    fn step(&mut self, dt: f32) {
        let now = self.now();
        let v = self.value.get();
        let w = self.value.writes();
        if !v.is_finite() {
            self.last_writes = w;
            if self.stale_since.is_none() {
                self.stale_since = Some(now);
            }
        } else {
            if w != self.last_writes {
                self.last_writes = w;
                self.last_fresh_at = now;
                self.stale_since = None;
            } else if let Some(timeout) = self.stale_after {
                if self.stale_since.is_none() && now - self.last_fresh_at >= timeout {
                    self.stale_since = Some(self.last_fresh_at + timeout);
                }
            }
            self.observe(v, now);
        }
        while let Some(cmd) = self.menu.take() {
            self.run_command(&cmd);
        }
        self.grow.set_target(if self.alarm_unacked { 1.0 } else { 0.0 });
        self.watch.state.set(self.state);
        self.watch.alarm.set(self.alarm_unacked);
        self.grow.step(dt);
        self.digit_scale.set_target(if self.big_digits { 1.0 } else { 0.0 });
        self.digit_scale.step(dt);
        if v.is_finite() {
            self.needle.set_target(self.norm(v));
        }
        self.needle.step(dt);
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.menu_request.take()
    }

    /// An unacknowledged alarm asks the layout for a bigger card (and to stay unfolded), rising with the
    /// same spring that grows the dial, so card and dial grow together and settle together.
    fn layout_weight(&self) -> f32 {
        1.0 + (ALARM_LAYOUT_WEIGHT - 1.0) * self.grow.value.clamp(0.0, 1.0)
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let paint = self.livery.paint(theme);
        let norm = self.needle.value.clamp(0.0, 1.0);
        let lamp = self.lamp_color(theme);
        let needle_col = self.needle_color(theme);

        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), lamp);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                let border = if self.rim_mode() == RimMode::Black { theme.rim } else { lamp };
                c.stroke_rounded_rect(rect, 6.0, if border == theme.rim { 1.1 } else { 2.0 }, border);
                let track = rect.inset(7.0, 16.0);
                if track.h > 8.0 && track.w > 3.0 {
                    c.fill_rounded_rect(track, 3.0, theme.track);
                    let fh = track.h * norm;
                    c.fill_rounded_rect(Rect::new(track.x, track.bottom() - fh, track.w, fh), 3.0, needle_col);
                }
                let first = crate::piece::spine_letters(&self.mark, &self.title);
                c.text(FontRole::Mono, &first, Vec2::new(rect.center().x, rect.y + 9.0), TEXT_SMALL, theme.ink_muted, Align::Center);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(
                    rect,
                    theme.radius,
                    if self.dragging { 1.8 } else { 1.2 },
                    if self.dragging { needle_col } else { theme.rim },
                );
                let (title, tsz) = Self::fit_text(c, FontRole::Ui, &self.title, rect.w - 20.0, TEXT_LARGE, TEXT_SMALL);
                let grown = self.grow.value.clamp(0.0, 1.0);
                if grown <= 0.02 {
                    c.text(FontRole::Ui, &title, Vec2::new(rect.x + 10.0, rect.y + 15.0), tsz, theme.accent, Align::Left);
                }

                let (center, r) = self.dial_now(rect);
                c.fill_circle(center, r + 1.0, paint.face);
                self.draw_rim(c, center, r);

                // Scale and printed bands.
                let arc_r = r * 0.84;
                let band_r = r * 0.93;
                let band_w = (r * 0.06).clamp(2.5, 4.5);
                Self::stroke_arc(c, center, arc_r, 0.0, 1.0, 32, 3.6, paint.scale);
                let n = |v: f32| self.norm(v);
                // Casing under every band so it stands off any face colour.
                let cased = |c: &mut dyn Canvas, t0: f32, t1: f32| {
                    Self::stroke_arc(c, center, band_r, t0, t1, 24, band_w + 2.0, paint.casing);
                };
                if let Some((lo, hi)) = self.operating {
                    cased(c, n(self.safety_low.unwrap_or(lo).min(lo)), n(self.safety_high.unwrap_or(hi).max(hi)));
                }
                if let Some(s) = self.safety_high {
                    cased(c, n(s), 1.0);
                }
                if let Some(s) = self.safety_low {
                    cased(c, 0.0, n(s));
                }
                if let Some((lo, hi)) = self.operating {
                    Self::stroke_arc(c, center, band_r, n(lo), n(hi), 24, band_w, GREEN);
                    if let Some(s) = self.safety_high {
                        Self::stroke_arc(c, center, band_r, n(hi), n(s), 10, band_w, YELLOW);
                    }
                    if let Some(s) = self.safety_low {
                        Self::stroke_arc(c, center, band_r, n(s), n(lo), 10, band_w, YELLOW);
                    }
                }
                if let Some(s) = self.safety_high {
                    Self::hatched_arc(c, center, band_r, n(s), 1.0, band_w);
                }
                if let Some(s) = self.safety_low {
                    Self::hatched_arc(c, center, band_r, 0.0, n(s), band_w);
                }
                let arc_alpha = 1.0 - self.needle_shrink();
                if norm > 0.005 && arc_alpha > 0.02 {
                    Self::stroke_arc(
                        c,
                        center,
                        arc_r,
                        0.0,
                        norm,
                        24,
                        3.6,
                        [needle_col[0], needle_col[1], needle_col[2], needle_col[3] * arc_alpha],
                    );
                }

                let major = 8usize;
                for i in 0..=major * 2 {
                    let u = i as f32 / (major * 2) as f32;
                    let a = Self::angle_for(u);
                    let is_maj = i % 2 == 0;
                    let v_u = self.min_val + u * self.span();
                    let in_red = self.safety_high.is_some_and(|s| v_u >= s) || self.safety_low.is_some_and(|s| v_u <= s);
                    let tcol = if in_red { RED } else if is_maj { paint.ink } else { paint.muted };
                    c.stroke_line(
                        Self::polar(center, a, r * if is_maj { 0.68 } else { 0.75 }),
                        Self::polar(center, a, r * 0.88),
                        if is_maj { 1.6 } else { 0.9 },
                        tcol,
                    );
                }

                if let Some((e, f)) = self.end_labels {
                    if r >= 38.0 {
                        let lr = r * 0.54;
                        let low_col = if self.operating.is_some() && self.livery != Livery::White { YELLOW } else { paint.ink };
                        c.text(FontRole::Mono, e, Self::polar(center, Self::angle_for(0.0), lr), instrument(c, TEXT_SMALL), low_col, Align::Center);
                        c.text(FontRole::Mono, f, Self::polar(center, Self::angle_for(1.0), lr), instrument(c, TEXT_SMALL), paint.ink, Align::Center);
                    }
                }

                // Min/max drag pointers: 2/3 radius with a small pen nib.
                if self.show_min_max {
                    if let Some((lo, hi)) = self.seen {
                        for v in [lo, hi] {
                            let a = Self::angle_for(n(v));
                            let tip = Self::polar(center, a, r * 0.667);
                            c.stroke_line(center, tip, 1.5, [0.62, 0.55, 0.40, 0.9]);
                            c.fill_circle(tip, 2.2, [0.62, 0.55, 0.40, 0.95]);
                        }
                    }
                }

                // Ghost needles, oldest (faintest) first.
                let k = self.ghosts.len();
                for (i, &g) in self.ghosts.iter().enumerate() {
                    let rank = (k - 1 - i) as i32; // 0 = newest
                    Self::draw_ghost(c, center, r, g, needle_col, 0.38 * 0.6f32.powi(rank));
                }

                // Upper-face message: alarm text, else the app's status word.
                if let Some((msg, short, col)) = self.face_message() {
                    // Fit inside the upper face, between the scale's tick tips.
                    // Face text belongs to the instrument: sized by its radius (never below Small at 1×), and the same
                    // on screen at any reader text size, since the face doesn't grow with Cmd+.
                    let face = instrument(c, 1.0);
                    let size = (r * 0.2).clamp(TEXT_SMALL, 12.5) * face;
                    let (mut txt, mut sz) = Self::fit_text(c, FontRole::Mono, &msg, r * 1.35, size, TEXT_SMALL * face);
                    if txt != msg {
                        (txt, sz) = Self::fit_text(c, FontRole::Mono, &short, r * 1.05, size, TEXT_SMALL * face);
                    }
                    c.text(FontRole::Mono, &txt, Vec2::new(center.x, center.y - r * 0.36), sz, col, Align::Center);
                    if self.alarm_unacked && r >= 45.0 {
                        c.text(FontRole::Mono, "hub menu: ack", Vec2::new(center.x, center.y - r * 0.22), TEXT_SMALL * face, paint.muted, Align::Center);
                    }
                }

                // Readout: value, then unit and trend (under the needle).
                let v = self.value.get();
                let vtxt = if v.is_finite() { self.format_value(v) } else { String::from("--") };
                let vcol = if self.state == GaugeState::Unsafe { RED } else { paint.ink };
                // Big digits grow up toward the hub; drawn before the needle so the needle stays on top.
                let ds = self.digit_scale.value.clamp(0.0, 1.0);
                // Instrument digits: sized to the face, not the type scale, and deaf to Cmd+ (DIGITAL grows them).
                let face = instrument(c, 1.0);
                let base = (r * 0.3).clamp(11.5, 17.25) * face;
                let big = (base * BIG_DIGITS).min(r * 0.62 * face);
                let (vtxt, vsz) = Self::fit_text(c, FontRole::Mono, &vtxt, r * 1.5, base + (big - base) * ds, base);
                c.text(FontRole::Mono, &vtxt, Vec2::new(center.x, center.y + r * (0.56 - 0.08 * ds)), vsz, vcol, Align::Center);
                if r >= 36.0 {
                    // Keep it on the face (the chord at this height is ~1.2 r). Never trim a number: if
                    // "PSI  +59.4/min" won't fit, drop the unit word before touching the rate.
                    let trend = self.trend_text();
                    let unit = self.unit.as_str();
                    let mut options: Vec<String> = Vec::new();
                    match (&trend, unit.is_empty()) {
                        (Some(t), false) => {
                            options.push(format!("{unit}  {t}"));
                            options.push(format!("{unit} {t}"));
                            options.push(t.clone());
                        }
                        (Some(t), true) => options.push(t.clone()),
                        (None, false) => options.push(unit.to_string()),
                        (None, true) => {}
                    }
                    let room = r * 1.2;
                    let fits = |c: &mut dyn Canvas, o: &str| c.measure_text(FontRole::Mono, o, TEXT_SMALL * face).x <= room;
                    if let Some(pick) = options.iter().find(|o| fits(c, o)).or(options.last()) {
                        let (txt, sz) = Self::fit_text(c, FontRole::Mono, pick, room, TEXT_SMALL * face, TEXT_SMALL * face);
                        c.text(FontRole::Mono, &txt, Vec2::new(center.x, center.y + r * (0.80 + 0.07 * ds)), sz, paint.muted, Align::Center);
                    }
                }

                // Needle and hub (while stale/NaN, needle shrinks over 10 s into a non-directional round hub dot).
                let shrink = self.needle_shrink();
                let hub_r = Self::hub_radius(r);
                if shrink < 0.995 {
                    let na = Self::angle_for(norm);
                    let tip_len = hub_r + (r * 0.78 - hub_r) * (1.0 - shrink);
                    let tail_len = r * 0.20 * (1.0 - shrink);
                    let width = 2.4 + 2.2 * shrink;
                    c.stroke_line(
                        Self::polar(center, na + PI, tail_len),
                        Self::polar(center, na, tip_len),
                        width,
                        needle_col,
                    );
                }
                if shrink > 0.05 {
                    let collar_r = hub_r + 3.8 * shrink;
                    c.fill_circle(center, collar_r, needle_col);
                }
                c.fill_circle(center, hub_r, theme.brass);
                c.stroke_circle(center, hub_r, 1.1, [0.10, 0.08, 0.05, 1.0]);
                Self::draw_star(c, center, hub_r * 0.72, [0.16, 0.12, 0.06, 0.95]);

                // Half-second blinking red-and-white OFF flag while stale or NaN.
                if self.stale_flag_visible() && r >= 22.0 {
                    let fw = (r * 0.72).clamp(28.0, 56.0);
                    let fh = (r * 0.28).clamp(13.0, 22.0);
                    let flag = Rect::new(center.x - fw * 0.5, center.y - r * 0.44 - fh * 0.5, fw, fh);
                    c.fill_rounded_rect(flag, 3.0, [0.97, 0.97, 0.98, 1.0]);
                    // Red & white end stripes like an aviation instrument OFF flag
                    let sw = (fw * 0.18).max(4.0);
                    c.fill_rounded_rect(Rect::new(flag.x, flag.y, sw, flag.h), 2.0, RED);
                    c.fill_rounded_rect(Rect::new(flag.right() - sw, flag.y, sw, flag.h), 2.0, RED);
                    c.stroke_rounded_rect(flag, 3.0, 1.5, RED);
                    c.text(
                        FontRole::Mono,
                        "OFF",
                        flag.center(),
                        instrument(c, (fh * 0.71).clamp(9.2, 14.4)), // the OFF flag is part of the instrument
                        RED,
                        Align::Center,
                    );
                }

                // Grown for an alarm: the title rides on a plate so the operator still knows which gauge.
                if grown > 0.02 {
                    let tw = c.measure_text(FontRole::Ui, &title, tsz).x;
                    let plate = Rect::new(rect.x + 4.0, rect.y + 4.0, tw + 12.0, tsz + 9.0);
                    let a = grown.min(1.0);
                    c.fill_rounded_rect(plate, 5.0, [theme.sheet[0], theme.sheet[1], theme.sheet[2], 0.92 * a]);
                    c.stroke_rounded_rect(plate, 5.0, 1.0, [RED[0], RED[1], RED[2], 0.8 * a]);
                    c.text(FontRole::Ui, &title, Vec2::new(plate.x + 6.0, plate.y + plate.h * 0.5 + 0.5), tsz, theme.accent, Align::Left);
                }

            }
        }
    }
}

/// Analogue watch / chronograph face with brass hour/minute/sweeping second hands.
pub struct WatchFace {
    title: String,
    seconds: Var<f32>,
    running: Var<bool>,
    time_of_day: bool,
}

impl WatchFace {
    pub fn new(title: impl Into<String>, initial_seconds: f32) -> Self {
        Self {
            title: title.into(),
            seconds: Var::new(initial_seconds),
            running: Var::new(true),
            time_of_day: false,
        }
    }

    /// Read the seconds as time of day since midnight: the readout shows `h:mm:ss` (12-hour) instead of a
    /// stopwatch's `mm:ss.t`. The hands are the same either way.
    pub fn with_time_of_day(mut self) -> Self {
        self.time_of_day = true;
        self
    }

    /// Digital readout: `h:mm:ss` for time of day, `mm:ss.t` for a stopwatch.
    fn readout(&self) -> String {
        let secs = self.seconds.get().max(0.0);
        let total_s = secs as u64;
        let (mm, ss) = ((total_s / 60) % 60, total_s % 60);
        if self.time_of_day {
            let h = match (total_s / 3600) % 12 {
                0 => 12,
                h => h,
            };
            format!("{h}:{mm:02}:{ss:02}")
        } else {
            let tenths = ((secs - secs.floor()) * 10.0) as u64;
            format!("{mm:02}:{ss:02}.{tenths}")
        }
    }

    pub fn with_running(self, running: bool) -> Self {
        self.running.set(running);
        self
    }

    pub fn seconds_var(&self) -> Var<f32> {
        self.seconds.clone()
    }

    pub fn running_var(&self) -> Var<bool> {
        self.running.clone()
    }
}

impl BoundPiece for WatchFace {
    type Value = f32;
    fn var(&self) -> Var<f32> {
        self.seconds.clone()
    }
}

impl Piece for WatchFace {
    fn wordiness(&self) -> f32 {
        0.25 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        let running = if self.running.get() { "" } else { ", paused" };
        crate::describe::Description::new(crate::describe::Role::Clock, self.title.clone()).value(format!("{}{running}", self.readout())).clickable()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Space | Key::Enter => crate::piece::click_center(self, rect, fold),
            _ => Touch::NONE,
        }
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        "dial"
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(164.0, 164.0),
            Fold::Compact => Vec2::new(92.0, 92.0),
            Fold::Spine => Vec2::new(30.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        if self.running.get() { theme.brass } else { theme.ink_muted }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Spine | Fold::Pip) {
                    return Touch::UNFOLD;
                }
                self.running.set(!self.running.get());
                return Touch::CHANGED;
            }
        }
        Touch::NONE
    }

    fn next_frame_in(&self) -> f32 {
        // A running watch ticks ten times a second (the readout shows tenths); a stopped one is still.
        if self.running.get() { 0.1 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        if self.running.get() {
            // Quiet: the watch paces its own redraws (`next_frame_in`), so its ticking mustn't wake the desk.
            self.seconds.set_quiet(self.seconds.get() + dt);
        }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let secs = self.seconds.get().max(0.0);
        let running = self.running.get();
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), if running { theme.brass } else { theme.rim });
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                let r = (rect.w * 0.34).min(11.0);
                let center = rect.center();
                c.stroke_circle(center, r, 1.3, theme.brass);
                let sa = -FRAC_PI_2 + (secs % 60.0) / 60.0 * TAU;
                c.stroke_line(center, Vec2::new(center.x + sa.cos() * r * 0.8, center.y + sa.sin() * r * 0.8), 1.4, theme.accent);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                crate::pages::header_row(
                    c,
                    &self.title,
                    Vec2::new(rect.x + 12.0, rect.y + 15.0),
                    theme.accent,
                    if running { "RUN" } else { "HOLD" },
                    rect.right() - 12.0,
                    if running { theme.brass } else { theme.ink_muted },
                );

                let top_pad = 24.0;
                let bot_pad = 22.0;
                let usable_h = (rect.h - top_pad - bot_pad).max(20.0);
                let usable_w = (rect.w - 20.0).max(20.0);
                let r = (usable_w.min(usable_h) * 0.47).max(16.0);
                let center = Vec2::new(rect.center().x, rect.y + top_pad + usable_h * 0.5);

                c.fill_circle(center, r + 3.0, theme.track);
                c.stroke_circle(center, r + 3.0, 1.8, theme.brass);
                c.stroke_circle(center, r - 1.0, 0.9, [theme.rim[0], theme.rim[1], theme.rim[2], 0.5]);

                for i in 0..12 {
                    let a = -FRAC_PI_2 + (i as f32 / 12.0) * TAU;
                    let cardinal = i % 3 == 0;
                    let inner = r * if cardinal { 0.72 } else { 0.80 };
                    let outer = r * 0.92;
                    c.stroke_line(
                        Vec2::new(center.x + a.cos() * inner, center.y + a.sin() * inner),
                        Vec2::new(center.x + a.cos() * outer, center.y + a.sin() * outer),
                        if cardinal { 2.0 } else { 1.1 },
                        if cardinal { theme.brass } else { theme.ink_muted },
                    );
                }

                let ha = -FRAC_PI_2 + ((secs / 43200.0) % 1.0) * TAU;
                let ma = -FRAC_PI_2 + ((secs / 3600.0) % 1.0) * TAU;
                let sa = -FRAC_PI_2 + ((secs / 60.0) % 1.0) * TAU;

                c.stroke_line(center, Vec2::new(center.x + ha.cos() * r * 0.48, center.y + ha.sin() * r * 0.48), 2.8, theme.ink);
                c.stroke_line(center, Vec2::new(center.x + ma.cos() * r * 0.70, center.y + ma.sin() * r * 0.70), 2.0, theme.ink);
                let s_tail = Vec2::new(center.x - sa.cos() * r * 0.18, center.y - sa.sin() * r * 0.18);
                let s_tip = Vec2::new(center.x + sa.cos() * r * 0.82, center.y + sa.sin() * r * 0.82);
                c.stroke_line(s_tail, s_tip, 1.4, theme.accent);
                c.fill_circle(center, 3.5, theme.brass);

                let stamp = self.readout();
                c.text(FontRole::Mono, &stamp, Vec2::new(rect.center().x, rect.bottom() - 11.0), TEXT_NORMAL, theme.ink_muted, Align::Center);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boiler(v: &Var<f32>) -> DialGauge {
        DialGauge::new("Boiler #2 Pressure", v.clone())
            .with_range(0.0, 200.0, "PSI")
            .with_operating(90.0..=130.0)
            .with_safety_high(150.0)
            .with_interactive(false)
    }

    fn at(g: &mut DialGauge, v: &Var<f32>, t: f64, value: f32) {
        v.set(value);
        g.set_clock(t);
        g.step(0.016);
    }

    #[test]
    fn the_app_keeps_watching_a_gauge_after_handing_it_over() {
        let v = Var::new(100.0);
        let mut g = boiler(&v);
        let watch = g.watch();
        at(&mut g, &v, 0.0, 100.0);
        assert_eq!(watch.state(), GaugeState::Normal);
        at(&mut g, &v, 1.0, 175.0);
        assert!(watch.alarm_unacknowledged());
        assert_eq!(watch.state(), GaugeState::Unsafe);
        at(&mut g, &v, 2.0, 100.0);
        assert!(watch.alarm_unacknowledged(), "latched after recovery");
        g.menu.send(CMD_RESET_MIN_MAX);
        at(&mut g, &v, 3.0, 100.0);
        g.menu.send(CMD_ACK);
        at(&mut g, &v, 3.1, 100.0);
        assert_eq!((watch.acknowledgements(), watch.min_max_resets()), (1, 1));
        assert!(!watch.alarm_unacknowledged());
    }

    #[test]
    fn watch_face_reads_time_of_day_when_asked() {
        let noonish = WatchFace::new("Chrono", 11.0 * 3600.0 + 57.0 * 60.0).with_time_of_day();
        assert_eq!(noonish.readout(), "11:57:00");
        assert_eq!(WatchFace::new("Chrono", 12.0 * 3600.0 + 5.0).with_time_of_day().readout(), "12:00:05");
        assert_eq!(WatchFace::new("Chrono", 745.0).readout(), "12:25.0", "stopwatch unchanged");
    }

    #[test]
    fn bands_only_exist_when_programmed() {
        let v = Var::new(0.0);
        let mut g = DialGauge::new("Plain", v.clone()).with_range(0.0, 200.0, "PSI");
        for (i, x) in [0.0, 199.0, 5.0, 200.0].into_iter().enumerate() {
            at(&mut g, &v, i as f64, x);
            assert_eq!(g.state(), GaugeState::Normal);
        }
        assert!(!g.alarm_unacknowledged());
    }

    #[test]
    fn zones_and_hysteresis() {
        let v = Var::new(110.0);
        let mut g = boiler(&v); // h = 2 % of 200 = 4 PSI
        at(&mut g, &v, 0.0, 110.0);
        assert_eq!(g.state(), GaugeState::Normal);
        at(&mut g, &v, 1.0, 132.0); // inside the 4 PSI slack above 130
        assert_eq!(g.state(), GaugeState::Normal);
        at(&mut g, &v, 2.0, 135.0);
        assert_eq!(g.state(), GaugeState::Caution);
        at(&mut g, &v, 3.0, 128.0); // re-entering needs to be truly inside
        assert_eq!(g.state(), GaugeState::Normal);
        at(&mut g, &v, 4.0, 151.0);
        assert_eq!(g.state(), GaugeState::Unsafe);
        at(&mut g, &v, 5.0, 147.0); // still within 4 PSI of the limit: stays unsafe
        assert_eq!(g.state(), GaugeState::Unsafe);
        at(&mut g, &v, 6.0, 144.0);
        assert_eq!(g.state(), GaugeState::Caution);
    }

    #[test]
    fn alarm_latches_flashes_at_2hz_and_acknowledges_like_an_annunciator() {
        let v = Var::new(110.0);
        let mut g = boiler(&v);
        at(&mut g, &v, 0.0, 110.0);
        assert_eq!(g.rim_mode(), RimMode::Black);
        at(&mut g, &v, 10.10, 160.0);
        assert!(g.alarm_unacknowledged());
        assert_eq!(g.rim_mode(), RimMode::RedFlashOn);
        g.set_clock(10.30);
        assert_eq!(g.rim_mode(), RimMode::RedFlashOff);
        // At most two on-phases in any second (2 Hz, under the 3-flash line).
        let mut ons = 0;
        let mut prev = false;
        for i in 0..1000 {
            g.set_clock(20.0 + i as f64 * 0.001);
            let on = g.rim_mode() == RimMode::RedFlashOn;
            if on && !prev {
                ons += 1;
            }
            prev = on;
        }
        assert!(ons <= 2, "{ons} flashes in one second");

        at(&mut g, &v, 21.0, 168.0);
        at(&mut g, &v, 22.0, 120.0); // recovered, not acknowledged: steady red, worst remembered
        assert_eq!(g.state(), GaugeState::Normal);
        assert_eq!(g.rim_mode(), RimMode::RedSteady);
        assert_eq!(g.excursion_worst(), Some(168.0));

        g.acknowledge();
        assert_eq!(g.rim_mode(), RimMode::Black);
        assert_eq!(g.excursion_worst(), None);

        // Acknowledged while still unsafe: steady red until it recovers.
        at(&mut g, &v, 30.0, 155.0);
        g.acknowledge();
        assert_eq!(g.rim_mode(), RimMode::RedSteady);
        at(&mut g, &v, 31.0, 110.0);
        assert_eq!(g.rim_mode(), RimMode::Black);
    }

    #[test]
    fn caution_shows_hazard_stripes() {
        let v = Var::new(10.0);
        let mut g = DialGauge::fuel("Fuel", v.clone());
        at(&mut g, &v, 0.0, 10.0);
        assert_eq!(g.state(), GaugeState::Caution);
        assert_eq!(g.rim_mode(), RimMode::Hazard);
        assert!(!g.alarm_unacknowledged(), "low fuel is caution, not a safety alarm");
    }

    #[test]
    fn a_stray_touch_on_the_face_never_silences_an_alarm() {
        let v = Var::new(160.0);
        let mut g = boiler(&v);
        let rect = Rect::new(0.0, 0.0, 168.0, 168.0);
        at(&mut g, &v, 0.0, 160.0);
        assert!(g.alarm_unacknowledged());
        for p in [Vec2::new(40.0, 120.0), Vec2::new(84.0, 40.0), Vec2::new(130.0, 150.0)] {
            g.input(&Event::PointerDown(p), rect, Fold::Open);
            g.input(&Event::PointerUp(p), rect, Fold::Open);
        }
        at(&mut g, &v, 1.0, 160.0);
        assert!(g.alarm_unacknowledged(), "only the hub-star menu acknowledges");
    }

    #[test]
    fn ghosts_capture_every_interval_and_keep_count() {
        let v = Var::new(0.0);
        let mut g = DialGauge::new("G", v.clone()).with_range(0.0, 100.0, "").with_ghosts(5.0, 3);
        let mut t = 0.0;
        for i in 0..=40 {
            at(&mut g, &v, t, i as f32 * 2.0); // value climbs 2 per 0.5 s step
            t += 0.5;
        }
        assert_eq!(g.ghosts.len(), 3);
        let gs: Vec<f32> = g.ghosts.iter().copied().collect();
        assert!(gs[0] < gs[1] && gs[1] < gs[2], "oldest first, climbing: {gs:?}");
        assert!((gs[2] - gs[1] - 0.20).abs() < 1e-4, "5 s apart = 20 units = 0.20 of span");

        let mut none = DialGauge::new("G", v.clone()).with_ghosts(0.0, 3);
        at(&mut none, &v, 0.0, 10.0);
        at(&mut none, &v, 9.0, 20.0);
        assert!(none.ghosts.is_empty());
    }

    #[test]
    fn hub_star_opens_a_menu_that_acknowledges_and_resets() {
        let v = Var::new(100.0);
        let mut g = boiler(&v).with_min_max();
        for (i, x) in [100.0, 80.0, 160.0, 110.0].into_iter().enumerate() {
            at(&mut g, &v, i as f64, x);
        }
        assert_eq!(g.min_max(), Some((80.0, 160.0)));
        assert!(g.alarm_unacknowledged());

        let rect = Rect::new(0.0, 0.0, 168.0, 168.0);
        let (center, _) = g.dial_now(rect); // the dial may be growing for the alarm: aim where it's drawn
        g.input(&Event::PointerDown(center), rect, Fold::Open);
        assert!(g.alarm_unacknowledged(), "the hub opens the menu; it doesn't acknowledge by itself");
        let req = g.take_radial_request().expect("hub star requests a radial menu");
        let ids: Vec<_> = req.nodes.iter().map(|n| n.label.clone()).collect();
        assert!(ids.iter().any(|l| l.contains("Acknowledge")) && ids.iter().any(|l| l.contains("min/max")), "{ids:?}");
        assert!(ids.iter().any(|l| l == "DIGITAL") && !ids.iter().any(|l| l.contains("Reset all")), "{ids:?}");
        assert!(g.take_radial_request().is_none(), "one request per click");

        req.target.send(CMD_RESET_MIN_MAX);
        at(&mut g, &v, 10.0, 110.0);
        assert_eq!(g.min_max(), Some((110.0, 110.0)));
        assert!(g.alarm_unacknowledged(), "resetting min/max leaves the alarm latched");

        req.target.send(CMD_ACK);
        at(&mut g, &v, 11.0, 110.0);
        assert!(!g.alarm_unacknowledged());

        req.target.send(CMD_SIZE);
        at(&mut g, &v, 12.0, 110.0);
        assert!(g.big_digits());
        assert!(g.menu_nodes().iter().any(|n| n.label == "digital"), "lower-case once big: press again to shrink");
        req.target.send(CMD_SIZE);
        at(&mut g, &v, 13.0, 110.0);
        assert!(!g.big_digits(), "Size toggles back");
    }

    #[test]
    fn an_unacknowledged_alarm_grows_the_dial_to_fill_its_card() {
        let v = Var::new(110.0);
        let mut g = boiler(&v);
        let rect = Rect::new(0.0, 0.0, 168.0, 120.0);
        let (_, r_rest) = DialGauge::dial(rect);
        at(&mut g, &v, 0.0, 160.0);
        for i in 0..120 {
            at(&mut g, &v, 0.1 + i as f64 * 0.016, 160.0);
        }
        let (c, r) = g.dial_now(rect);
        assert!(r > r_rest * 1.15, "grew from {r_rest} to {r}");
        assert!(c.y + r * 1.19 <= rect.bottom() + 0.5 && c.y - r * 1.19 >= rect.y - 0.5, "glow stays inside the card");
        g.acknowledge();
        for i in 0..200 {
            at(&mut g, &v, 3.0 + i as f64 * 0.016, 160.0);
        }
        let (_, r_after) = g.dial_now(rect);
        assert!((r_after - r_rest).abs() < 0.5, "settles back once seen, even if still unsafe");
    }

    #[test]
    fn a_plain_click_on_the_hub_keeps_the_menu_open_and_fires_nothing() {
        use crate::desk::Desk;
        let mut desk = Desk::new();
        let psi = Var::new(110.0);
        desk.add(boiler(&psi).with_min_max());
        let vp = Vec2::new(520.0, 380.0);
        for _ in 0..5 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let (center, _) = DialGauge::dial(desk.main.placements()[0].rect);
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(center)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(center)]);
        assert!(desk.radial.is_open(), "release without moving must not pick a petal or close the wheel");
    }

    fn row_of_three(alarm_psi: f32) -> (crate::desk::Desk, Var<f32>) {
        let mut desk = crate::desk::Desk::new();
        let psi = Var::new(alarm_psi);
        desk.add(boiler(&psi)); // added first = least recently touched = normally the first squeezed out
        desk.add(DialGauge::new("A", Var::new(50.0)));
        desk.add(DialGauge::new("B", Var::new(50.0)));
        (desk, psi)
    }

    #[test]
    fn an_alarm_widens_its_card_and_settles_back_after_acknowledge() {
        let (mut desk, psi) = row_of_three(110.0);
        let vp = Vec2::new(900.0, 260.0);
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let w = |d: &crate::desk::Desk| d.main.placements().iter().map(|p| p.rect.w).collect::<Vec<_>>();
        let calm = w(&desk);
        psi.set(165.0);
        for _ in 0..120 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let loud = w(&desk);
        assert!(loud[0] > calm[0] * 1.3 && loud[0] > loud[1] * 1.5, "calm {calm:?} vs alarm {loud:?}");

        // Acknowledge the deliberate way: hub star (fully grown dial = card centre), then the first petal.
        let hub = desk.main.placements()[0].rect.center();
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(hub)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(hub)]);
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let ack = desk.radial.spoke_slots()[0].center;
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(ack)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(ack)]);
        for _ in 0..200 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let after = w(&desk);
        assert!((after[0] - calm[0]).abs() < 2.0, "settles back: calm {calm:?} after {after:?}");
    }

    #[test]
    fn when_space_is_tight_the_alarming_gauge_is_the_one_kept_open() {
        let folds = |d: &crate::desk::Desk| d.main.placements().iter().map(|p| p.fold).collect::<Vec<_>>();
        let (mut desk, psi) = row_of_three(110.0);
        let vp = Vec2::new(240.0, 200.0); // room for one open gauge; the others fold to spines
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert!(matches!(folds(&desk)[0], Fold::Spine | Fold::Pip), "calm: boiler folded {:?}", folds(&desk));
        psi.set(165.0);
        for _ in 0..120 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let f = folds(&desk);
        assert!(matches!(f[0], Fold::Open | Fold::Compact), "alarm must unfold the boiler: {f:?}");
    }

    #[test]
    fn gauges_stack_with_gauges_not_with_switches() {
        use crate::desk::{Desk, LayoutStyle};
        use crate::widgets::ToggleSwitch;
        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        desk.add(ToggleSwitch::new("Power", true));
        desk.add(ToggleSwitch::new("Pump", false));
        for name in ["Tach", "Fuel", "Boiler", "Oil"] {
            desk.add(DialGauge::new(name, Var::new(40.0)));
        }
        let vp = Vec2::new(1000.0, 440.0);
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let p = desk.main.placements();
        let col = |i: usize| p[i].rect.x as i32;
        assert_eq!(col(0), col(1), "switches share a column");
        assert!(col(2) != col(1), "the first gauge doesn't get wedged under the switches");
        assert_eq!(col(2), col(3), "gauges stack two to a column at this height");
        assert_eq!(col(4), col(5));
        assert!(col(4) != col(2));
        for (i, pl) in p.iter().enumerate().skip(2) {
            assert!(matches!(pl.fold, Fold::Open | Fold::Compact), "gauge {i} stayed readable: {:?}", pl.fold);
        }
    }

    #[test]
    fn the_needle_never_changes_colour() {
        let theme = Theme::default();
        let v = Var::new(110.0);
        let mut g = boiler(&v);
        at(&mut g, &v, 0.0, 110.0);
        let normal = g.needle_color(&theme);
        for (t, x) in [(1.0, 140.0), (2.0, 170.0), (3.0, 120.0)] {
            at(&mut g, &v, t, x);
            assert_eq!(g.needle_color(&theme), normal, "needle colour changed at {x}");
        }
    }

    #[test]
    fn every_livery_draws_cleanly_in_every_state() {
        use crate::canvas::MeshCanvas;
        use crate::text::TextEngine;
        let theme = Theme::default();
        let mut text = TextEngine::new();
        for livery in [Livery::Classic, Livery::Black, Livery::White, Livery::Navy, Livery::Forest, Livery::Amber, Livery::Brown] {
            let v = Var::new(100.0);
            let mut g = boiler(&v).with_livery(livery).with_ghosts(1.0, 3).with_min_max().with_trend(TrendPer::Minute);
            for (t, x) in [(0.0, 100.0), (1.0, 140.0), (2.0, 170.0), (3.0, 120.0)] {
                at(&mut g, &v, t, x);
                let mut canvas = MeshCanvas::new(Vec2::new(400.0, 400.0), &mut text);
                for (fold, r) in [
                    (Fold::Open, Rect::new(0.0, 0.0, 168.0, 168.0)),
                    (Fold::Compact, Rect::new(200.0, 0.0, 96.0, 96.0)),
                    (Fold::Spine, Rect::new(300.0, 0.0, 30.0, 34.0)),
                    (Fold::Pip, Rect::new(340.0, 0.0, 10.0, 10.0)),
                ] {
                    g.draw(&mut canvas, r, fold, &theme);
                }
                let dl = canvas.finish();
                assert!(dl.vertices.iter().all(|v| v.pos.iter().chain(v.color.iter()).all(|f| f.is_finite())));
            }
        }
    }

    #[test]
    fn trend_reads_rate_per_unit_with_a_deadband() {
        let v = Var::new(100.0);
        let mut g = boiler(&v).with_trend(TrendPer::Minute);
        for i in 0..=12 {
            at(&mut g, &v, i as f64, 100.0 + i as f32 * 0.5); // +0.5 PSI/s
        }
        let r = g.trend_rate().unwrap();
        assert!((r - 30.0).abs() < 0.5, "expected ~30 PSI/min, got {r}");
        assert_eq!(g.trend_text().as_deref(), Some("+30.0/min"));

        let mut flat = boiler(&v).with_trend(TrendPer::Minute);
        for i in 0..=12 {
            at(&mut flat, &v, i as f64, 100.0 + if i % 2 == 0 { 0.3 } else { -0.3 });
        }
        assert_eq!(flat.trend_text().as_deref(), Some("steady"));
    }

    #[test]
    fn pointer_mapping_uses_the_drawn_centre() {
        let v = Var::new(0.0);
        let mut g = DialGauge::new("G", v.clone()).with_range(0.0, 100.0, "%");
        let rect = Rect::new(0.0, 0.0, 168.0, 168.0);
        let (center, r) = DialGauge::dial(rect);
        // Straight up from the drawn centre is the middle of the 270° sweep.
        g.input(&Event::PointerDown(Vec2::new(center.x, center.y - r * 0.6)), rect, Fold::Open);
        assert!((v.get() - 50.0).abs() < 0.5, "got {}", v.get());
    }

    #[test]
    fn stale_after_and_nan_blink_off_flag_and_shrink_needle_over_ten_seconds() {
        let v = Var::new(50.0);
        let mut g = DialGauge::temperature("Coolant", v.clone()).with_stale_after(4.0);
        at(&mut g, &v, 0.0, 50.0);
        assert!(!g.is_stale());
        assert_eq!(g.needle_shrink(), 0.0);

        // Slow poll checks in with same reading before timeout -> stays fresh
        g.clock_manual = Some(3.0);
        v.set(50.0);
        g.step(0.016);
        assert!(!g.is_stale(), "repeating a value refreshes the stale timer");

        // Silence past 4.0 s after t=3.0 (at t=7.0 -> stale starts at 7.0)
        g.clock_manual = Some(7.1);
        g.step(0.016);
        assert!(g.is_stale());
        assert!(g.stale_flag_visible(), "first half-second of blink is visible");

        // Half a second later -> invisible phase of 0.5 s blink
        g.clock_manual = Some(7.6);
        g.step(0.016);
        assert!(!g.stale_flag_visible(), "second half-second of blink is invisible");

        // Halfway through 10 s shrink
        g.clock_manual = Some(12.0);
        g.step(0.016);
        assert!((g.needle_shrink() - 0.5).abs() < 0.02);

        // After 10 s: completely shrunk non-directional hub dot
        g.clock_manual = Some(17.5);
        g.step(0.016);
        assert!((g.needle_shrink() - 1.0).abs() < 1e-4);

        // Fresh reading restores pointer immediately
        at(&mut g, &v, 18.0, 52.0);
        assert!(!g.is_stale());
        assert_eq!(g.needle_shrink(), 0.0);

        // NaN triggers stale immediately even without stale_after
        let v2 = Var::new(12.6);
        let mut volt = DialGauge::voltage("Rail", v2.clone());
        at(&mut volt, &v2, 0.0, f32::NAN);
        assert!(volt.is_stale());
    }
}
