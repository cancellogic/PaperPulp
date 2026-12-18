//! PaperPulp Instrument Bench (`cargo run --example instrument_bench`).
//!
//! **A short story walks you through it.** It's 11:57 and the Chrono wants to know if you'd like a lunch nudge.
//! Then nothing happens until you flip that tempting Drive switch to HI. After that, messages arrive from the
//! plant (Carla in Engineering, Fred in Accounting, Che on the floor) and each one asks for something a real
//! operator would do: back off the drive, reset a gauge's min/max, acknowledge the alarms. The story waits for you
//! at every step. Shut the Power off and the plant broods about its production target (and Fred calls). Press **Help** any time and the pieces explain PaperPulp themselves.
//!
//! Then **resize the window**: very wide, very tall, tiny. Every instrument folds (Open → Compact → Spine → Pip),
//! dials restack two to a column, and nothing ever overlaps; an alarming gauge claims more room.
//!
//! - Left stacked hardware strip (`LayoutStyle::Stack`): `ToggleSwitch`, `RockerSwitch`,
//!   `LedLight` (green Ready + red Redline jewels), and `ScrubNumber` (`Freq Hz` stepper/scrubber)
//! - Analogue Gauges: `DialGauge::tachometer` (kRPM, redline safety limit), `DialGauge::fuel` (% with a
//!   caution reserve), a fully dressed "Boiler #2 Pressure" gauge (green operating band, red safety
//!   limit, 2 Hz flashing latched alarm: acknowledge from the hub-star menu; ghost needles; min/max pointers;
//!   click the hub star for a menu: acknowledge / reset min/max / Size (3x digits); trend readout; app
//!   status word; white livery; the dial grows to fill its card until the alarm is acknowledged).
//!   Flip Drive to HI to push it over its limit.
//!   Plus a `WatchFace` chronograph (click to pause/run).
//! - Scientific Plotters: `Oscilloscope` (live phosphor trace), `XyPlotter` (Lissajous curve with
//!   hover crosshair), and `RotaryChart` (clockwise paper chart on a fast 8 s demo turn; ink dries
//!   after one turn and fades by two; switching Power off lifts the solenoid pen, leaving a gap)
//! - Right breathing `Pocket` showcasing the 4 paper-craft animated glyphs (`envelope`, `paper_fold`,
//!   `page_turn`, `paper_plane`)

use std::f32::consts::TAU;
use std::time::Instant;

use paperpulp_core::{
    PieceId,
    glyph, Answer, Bubble, Button, GaugeWatch, PopupHandle, ChartVar, CycleButton, Desk, DialGauge, Edge, Livery, TrendPer, LayoutStyle, LedColor, LedLight, Oscilloscope,
    PlotVar, Pocket, Popup, PulseVar, Speaker, RockerSwitch, RotaryChart, ScopeVar, ScrubNumber, ToggleSwitch, Var,
    WatchFace, XyPlotter,
};
use paperpulp_desktop::DesktopApp;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desk = Desk::new().with_layout(LayoutStyle::Stack);

    // Left vertical hardware control column:
    let power = desk.add_bound(ToggleSwitch::new("Power", true));
    let turbo = desk.add_bound(RockerSwitch::new("Drive", false).with_marks("LO", "HI"));
    let ready_led = Var::new(true);
    let warn_led = Var::new(false);
    desk.add(LedLight::new("Ready", LedColor::Green, ready_led.clone()));
    desk.add(LedLight::new("Redline", LedColor::Red, warn_led.clone()));
    let freq_hz = desk.add_bound(ScrubNumber::new("Freq", 2.0, 0.5, 8.0, 0.5).with_unit("Hz"));
    // Help: the pieces explain PaperPulp themselves, in speech and thought bubbles.
    let help_pulse = PulseVar::new();
    let help_id = desk.add(Button::new("Help").with_glyph(glyph::bulb).with_var(help_pulse.clone()));

    // Analogue Gauges & Chronograph:
    let rpm = Var::new(4.3); // kRPM
    let fuel = Var::new(72.0); // %
    let psi = Var::new(110.0);
    let boiler_status: Var<&'static str> = Var::new("RUNNING");
    // Different liveries keep gauges recognisable as resizes move them around.
    let tach = DialGauge::tachometer("Tach", rpm.clone()).with_livery(Livery::Navy);
    let tach_watch = tach.watch();
    let tach_id = desk.add(tach);
    let fuel_id = desk.add(DialGauge::fuel("Fuel", fuel.clone()).with_livery(Livery::Brown));
    let boiler = DialGauge::new("Boiler #2 Pressure", psi.clone())
            .with_range(0.0, 200.0, "PSI")
            .with_operating(90.0..=130.0)
            .with_safety_high(150.0)
            .with_ghosts(5.0, 3)
            .with_min_max()
            .with_trend(TrendPer::Minute)
            .with_status(boiler_status.clone())
            .with_livery(Livery::White)
            .with_interactive(false);
    // The app keeps a watch on each gauge it hands over: state, unacknowledged alarm, operator actions.
    let boiler_watch = boiler.watch();
    let boiler_id = desk.add(boiler);

    // Live Scientific Plotters & Rotary Chart Recorder:
    let scope_var = ScopeVar::new(120);
    // Real-time chart, one turn per 8 s (a real one would be an hour or a day).
    let chart_var = ChartVar::live(8.0);
    let xy_var = PlotVar::new(Vec::new());

    for i in 0..100 {
        let t = i as f32 * 0.06;
        scope_var.push((t * 2.0).sin() * 0.65);
    }
    // Back-fill two turns of history before "now" so both fresh and fading ink show at launch.
    for i in 0..320 {
        let t = -16.0 + i as f64 * 0.05;
        let u = t as f32;
        chart_var.push_at(t, (0.52 + 0.24 * (u * 0.9).sin() + 0.08 * (u * 2.6).cos()).clamp(0.05, 0.95));
    }

    // Round dials stack two to a column (same kind, consecutive, each still at full size):
    // [Tach | Fuel]  [Boiler | Chart Rec]  [Chrono]. The order you add pieces is the order they stack.
    let chart_id = desk.add(RotaryChart::new("Chart Rec", chart_var.clone()).with_unit("PSI"));
    // The Chrono reads time of day here: 11:57:00, three minutes to lunch.
    let chrono = WatchFace::new("Chrono", NOON - 180.0).with_time_of_day();
    let clock = chrono.seconds_var();
    let chrono_id = desk.add(chrono);
    let scope_id = desk.add(Oscilloscope::new("Scope", scope_var.clone()));
    desk.add(XyPlotter::new("Lissajous XY", xy_var.clone()).with_bounds((-1.15, 1.15), (-1.15, 1.15)));

    // Right breathing Pocket with paper-craft animated glyphs
    let mut pocket = Pocket::new("Paper Glyphs", Edge::Right, 210.0);
    let _mail = pocket.contents.add_bound(
        CycleButton::new("Letter", ["Open", "Sealed"]).with_glyph(glyph::envelope),
    );
    let _fold = pocket.contents.add_bound(
        CycleButton::new("Origami", ["Flat", "Folded"]).with_glyph(glyph::paper_fold),
    );
    let _page = pocket.contents.add_bound(
        CycleButton::new("Notepad", ["Page 1", "Turn"]).with_glyph(glyph::page_turn),
    );
    let _plane = pocket.contents.add_bound(
        CycleButton::new("Send", ["Ready", "Gliding"]).with_glyph(glyph::paper_plane),
    );
    let glyph_pocket = desk.add_pocket(pocket);

    // The story opens quietly: one question, then nothing until someone flips Drive to HI.
    let mut story = Story::new(desk.ask(
        chrono_id,
        "Lunch time is in 3 minutes. Need a nudge?",
        &[("Yes, please", "yes"), ("No thanks", "no")],
    ));

    // The help tour: (seconds after Help is pressed, speaker, thought?, line). Four lines at most each.
    let tour: Vec<(f32, Speaker, bool, &'static str)> = vec![
        (0.0, help_id.into(), false, "In PaperPulp the pieces explain themselves. Watch them chime in."),
        (1.5, tach_id.into(), false, "I'm vector triangles, tessellated by lyon. Resize all you like: I stay crisp."),
        (3.0, fuel_id.into(), true, "Short on room? We fold: open, compact, spine, dot. Nothing overlaps, ever."),
        (4.5, boiler_id.into(), false, "I act like a real gauge: green, yellow, red. Alarms flash and stay latched until someone acknowledges."),
        (6.0, scope_id.into(), false, "Bubbles like this one look for calm space, and never cover an alarm."),
        (7.5, chrono_id.into(), true, "A star means a menu. Try the one on a gauge's hub. Click my face to pause me."),
        (9.0, chart_id.into(), false, "Time drives my paper. Drag across me to unroll a slice."),
        (10.5, glyph_pocket.into(), true, "When nothing moves, the screen sleeps. Your Pi will thank us."),
        (12.0, help_id.into(), true, "Questions come with a star too, and no answer is ever assumed."),
    ];
    let mut tour_clock: Option<(Instant, usize)> = None;

    let mut phase = 0.0_f32;
    let mut chart_acc = 0.0_f32;
    DesktopApp::new("PaperPulp — Instrument Bench", desk)
        .with_size(1380.0, 490.0)
        .on_frame(move |desk, dt| {
            let is_on = power.get();
            let is_hi = turbo.get();
            ready_led.set(is_on);

            story.tick(
                desk,
                &Cast {
                    chrono: chrono_id,
                    tach: tach_id,
                    fuel: fuel_id,
                    boiler: boiler_id,
                    chart: chart_id,
                    pocket: glyph_pocket.into(),
                },
                &Plant { is_on, is_hi, clock: clock.get(), tach: &tach_watch, boiler: &boiler_watch },
            );

            // Help tour: each line arrives on its cue; the pieces take turns.
            if help_pulse.take_pressed() {
                tour_clock = Some((Instant::now(), 0));
            }
            if let Some((start, next)) = &mut tour_clock {
                let t = start.elapsed().as_secs_f32();
                while *next < tour.len() && tour[*next].0 <= t {
                    let (_, who, thought, line) = tour[*next];
                    if thought {
                        desk.think(who, line).for_secs(9.0);
                    } else {
                        desk.say(who, line).for_secs(9.0);
                    }
                    *next += 1;
                }
                if *next >= tour.len() {
                    tour_clock = None;
                }
            }

            let f = freq_hz.get();
            let gain = if is_on { if is_hi { 0.92 } else { 0.62 } } else { 0.0 };
            if is_on {
                phase += dt * f * TAU;
                let cur_rpm = rpm.get();
                let target_rpm = 8.0 * if is_hi { 0.86 } else { (0.32 + f * 0.06).min(0.75) };
                rpm.set(cur_rpm + (target_rpm - cur_rpm) * (dt * 2.5).min(1.0));
                let next_fuel = fuel.get() - dt * if is_hi { 1.8 } else { 0.6 };
                fuel.set(if next_fuel < 5.0 { 95.0 } else { next_fuel });
            } else {
                rpm.set(rpm.get() * (1.0 - (dt * 1.5).min(1.0)));
            }
            warn_led.set(is_on && (rpm.get() >= 6.4 || fuel.get() <= 22.0));

            // Boiler pressure follows engine load, with a slow swell.
            let pressure = (0.45 + 0.28 * rpm.get() / 8.0 + 0.14 * (phase * 0.18).sin()).clamp(0.05, 0.96);
            psi.set(if is_on { pressure * 200.0 } else { psi.get() - (psi.get() - 20.0) * (dt * 0.3).min(1.0) });
            boiler_status.set(match (is_on, is_hi) {
                _ if story.spilled() => "SPILL",
                (false, _) => "SHUTDOWN",
                (true, true) => "HIGH LOAD",
                (true, false) => "RUNNING",
            });

            let sample = if is_on {
                (phase.sin() * 0.75 + (phase * 2.0).sin() * if is_hi { 0.30 } else { 0.12 }) * gain
            } else {
                0.0
            };
            scope_var.push(sample);

            chart_acc += dt;
            if chart_acc >= 0.05 {
                chart_acc = 0.0;
                if is_on {
                    chart_var.push(pressure);
                } else {
                    chart_var.lift_pen(); // no signal, no ink
                }
            }

            let ratio = if is_hi { 3.0 } else { 2.0 };
            let mut pts = Vec::with_capacity(96);
            for i in 0..96 {
                let u = (i as f32 / 95.0) * TAU;
                let x = (u * ratio + phase * 0.25).sin() * gain.max(0.15);
                let y = (u * (ratio + 1.0)).sin() * gain.max(0.15);
                pts.push((x, y));
            }
            xy_var.set(pts);
        })
        .run()?;
    Ok(())
}

/// Seconds since midnight at noon.
const NOON: f32 = 12.0 * 3600.0;

/// Who's who on the desk.
struct Cast {
    chrono: PieceId,
    tach: PieceId,
    fuel: PieceId,
    boiler: PieceId,
    chart: PieceId,
    pocket: Speaker,
}

/// What the story can see of the plant this frame.
struct Plant<'a> {
    is_on: bool,
    is_hi: bool,
    clock: f32,
    tach: &'a GaugeWatch,
    boiler: &'a GaugeWatch,
}

impl Plant<'_> {
    fn alarms_latched(&self) -> bool {
        self.tach.alarm_unacknowledged() || self.boiler.alarm_unacknowledged()
    }
}

/// Where the story is. Every beat waits for the reader's action, not a timer; timers only add colour (and a
/// gentle repeat if someone seems stuck).
enum Beat {
    /// Waiting for that tempting HI.
    Quiet,
    /// Drive is HI; waiting for Boiler #2 to go over (or a few seconds, whichever first).
    Revving { since: Instant },
    /// Carla wants the drive back on LO.
    Carla { note: PopupHandle, since: Instant, nagged: bool },
    /// A breather before Accounting calls.
    Lull { since: Instant },
    /// Fred wants Boiler #2's min/max reset ("gauge six").
    Fred { note: PopupHandle, since: Instant, resets_before: u32, nagged: bool },
    /// Che has mopped up; waiting for every alarm to be acknowledged.
    Che { note: Option<PopupHandle>, since: Instant, nagged: bool },
    /// The happy ending plays out, then the resize invitation.
    Ending { since: Instant, step: u8 },
    Done,
}

/// The lunch subplot runs on the Chrono's own clock, separate from the disaster (on purpose: a clock doesn't care).
enum Lunch {
    Asked(Bubble),
    Promised,
    Declined,
    Over,
}

/// The shutdown side plot: flip Power off and the plant starts counting what it's losing.
enum Line {
    Running,
    /// Power is off. Fred's note is up once he's called (first shutdown only; he has other people to bother).
    Down { since: Instant, fred: Option<PopupHandle> },
}

struct Story {
    beat: Beat,
    lunch: Lunch,
    line: Line,
    spilled: bool,
    shutdowns: u32,
}

impl Story {
    fn new(lunch_question: Bubble) -> Self {
        Self { beat: Beat::Quiet, lunch: Lunch::Asked(lunch_question), line: Line::Running, spilled: false, shutdowns: 0 }
    }

    /// Between the spill and Che's mop-up, Boiler #2's status word says so.
    fn spilled(&self) -> bool {
        self.spilled
    }

    fn tick(&mut self, desk: &mut Desk, who: &Cast, plant: &Plant) {
        self.lunch(desk, who, plant);
        self.line(desk, who, plant);
        let since = |t: &Instant| t.elapsed().as_secs_f32();
        let next = match &mut self.beat {
            Beat::Quiet if plant.is_hi => {
                desk.say(who.tach, "Here we go! Redline is 6.4 kRPM.").for_secs(5.0);
                Some(Beat::Revving { since: Instant::now() })
            }
            Beat::Quiet => None,
            // At least 2 s so the Tach's line gets read before Carla's message lands.
            Beat::Revving { since: t } if since(t) > 2.0 && (plant.boiler.alarm_unacknowledged() || since(t) > 6.0) => {
                self.spilled = true;
                desk.think(who.boiler, "Is it getting warm in here?").for_secs(5.0);
                let note = desk.popup(Popup::text(
                    "Carla from Engineering: Boiler #2 just went past 150 PSI and the overflow is spilling. \
                     Can you reduce the drive speed?",
                ));
                Some(Beat::Carla { note, since: Instant::now(), nagged: false })
            }
            Beat::Revving { .. } => None,
            Beat::Carla { note, .. } if !plant.is_hi => {
                note.dismiss(); // her request is met; the notice retires itself
                desk.think(who.fuel, "Phew. I'll last longer now.").for_secs(5.0);
                Some(Beat::Lull { since: Instant::now() })
            }
            Beat::Carla { since: t, nagged, .. } => {
                if !*nagged && since(t) > 15.0 {
                    *nagged = true;
                    desk.say(who.boiler, "Carla's right. Drive to LO, please. I'm not built for this.").for_secs(8.0);
                }
                None
            }
            Beat::Lull { since: t } if since(t) > 3.0 => {
                let note = desk.popup(Popup::text(
                    "Fred from Accounting: the auditors want clean numbers. Can you reset the max/min on gauge six?",
                ));
                desk.think(who.boiler, "Gauge six? Accounting counts their own way. He means me: try the star on my hub.")
                    .for_secs(9.0);
                Some(Beat::Fred {
                    note,
                    since: Instant::now(),
                    resets_before: plant.boiler.min_max_resets(),
                    nagged: false,
                })
            }
            Beat::Lull { .. } => None,
            Beat::Fred { note, resets_before, .. } if plant.boiler.min_max_resets() > *resets_before => {
                note.dismiss();
                desk.say(who.boiler, "Min and max start over. Fred's happy.").for_secs(5.0);
                Some(Beat::Che { note: None, since: Instant::now(), nagged: false })
            }
            Beat::Fred { since: t, nagged, .. } => {
                if !*nagged && since(t) > 20.0 {
                    *nagged = true;
                    desk.think(who.boiler, "Star on my hub, then Reset min/max.").for_secs(8.0);
                }
                None
            }
            Beat::Che { note: None, since: t, .. } if since(t) > 3.0 => {
                let msg = if plant.alarms_latched() {
                    "Che here: the overflow spill is mopped up. You can cancel the alarms."
                } else {
                    "Che here: the overflow spill is mopped up, and I see you already cancelled the alarms. Nice."
                };
                let note = desk.popup(Popup::text(msg));
                Some(Beat::Che { note: Some(note), since: Instant::now(), nagged: false })
            }
            Beat::Che { note: Some(note), .. } if !plant.alarms_latched() => {
                note.dismiss();
                self.spilled = false;
                desk.say(who.boiler, "Back in the green. Thanks, crew.").for_secs(6.0);
                Some(Beat::Ending { since: Instant::now(), step: 0 })
            }
            Beat::Che { note: Some(_), since: t, nagged } => {
                if !*nagged && since(t) > 20.0 {
                    *nagged = true;
                    let latched = if plant.tach.alarm_unacknowledged() { who.tach } else { who.boiler };
                    desk.think(latched, "Still flashing over here. Star on my hub, then Acknowledge.").for_secs(8.0);
                }
                None
            }
            Beat::Che { .. } => None,
            Beat::Ending { since: t, step } => {
                if *step == 0 && since(t) > 3.0 {
                    *step = 1;
                    desk.popup(Popup::text(
                        "Resize this window: go wide, tall, tiny. Instruments fold and restack, paperpulp adapts.",
                    ));
                }
                if *step == 1 && since(t) > 9.0 {
                    *step = 2;
                    desk.think(who.pocket, "mmhhh... I'm in here... so squished... mmmhhh").for_secs(10.0);
                }
                (*step == 2).then_some(Beat::Done)
            }
            Beat::Done => None,
        };
        if let Some(b) = next {
            self.beat = b;
        }
    }

    /// Power off mid-shift: the gauges brood about targets, the chart about its gap, and Fred about lost time.
    /// His suggestion for making it up happens to point at that tempting HI.
    fn line(&mut self, desk: &mut Desk, who: &Cast, plant: &Plant) {
        let first = self.shutdowns == 1;
        match &mut self.line {
            Line::Running if !plant.is_on => {
                self.shutdowns += 1;
                if self.shutdowns == 1 {
                    desk.think(who.tach, "Zero RPM... there goes today's production target.").for_secs(6.0);
                    desk.think(who.chart, "Pen's up. That gap stays in the record forever.").for_secs(6.0);
                } else {
                    desk.think(who.fuel, "Down again? The quarterly report is going to be... interesting.").for_secs(6.0);
                }
                self.line = Line::Down { since: Instant::now(), fred: None };
            }
            Line::Running => {}
            Line::Down { fred, .. } if plant.is_on => {
                if let Some(note) = fred.take() {
                    note.dismiss();
                }
                // Before the disaster has started, the Tach does what Fred hinted at; after, it's just glad.
                if matches!(self.beat, Beat::Quiet) {
                    desk.say(who.tach, "Back up! HI on the Drive would make up time... just saying.").for_secs(6.0);
                } else {
                    desk.say(who.tach, "Back up and running.").for_secs(4.0);
                }
                self.line = Line::Running;
            }
            Line::Down { since, fred } => {
                if first && fred.is_none() && since.elapsed().as_secs_f32() > 4.0 {
                    *fred = Some(desk.popup(Popup::text(
                        "Fred from Accounting: the line's down and we're behind today's target. \
                         Isn't there some way to make up for lost time?",
                    )));
                }
            }
        }
    }

    /// The Chrono's side plot. At noon it announces lunch, delighted, whatever else is flashing.
    fn lunch(&mut self, desk: &mut Desk, who: &Cast, plant: &Plant) {
        let noon = plant.clock >= NOON;
        let next = match &self.lunch {
            Lunch::Asked(q) => match q.answer() {
                Some(Answer::Choice(id)) if id == "yes" => {
                    desk.say(who.chrono, "Deal. I'll call it at noon.").for_secs(5.0);
                    Some(Lunch::Promised)
                }
                Some(Answer::Choice(_)) => {
                    desk.think(who.chrono, "Suit yourself. More lunch for me.").for_secs(5.0);
                    Some(Lunch::Declined)
                }
                Some(_) => Some(Lunch::Declined),
                None if noon => {
                    // Nobody answered. The clock doesn't assume a yes; it just mentions it.
                    q.dismiss();
                    desk.think(who.chrono, "Noon came. I'd have nudged you, if asked.").for_secs(6.0);
                    Some(Lunch::Over)
                }
                None => None,
            },
            Lunch::Promised if noon => {
                desk.say(who.chrono, "It's NOON! LUNCH TIME!").until_clicked();
                Some(Lunch::Over)
            }
            Lunch::Declined if noon => {
                desk.think(who.chrono, "Noon. Not that anyone asked me.").for_secs(6.0);
                Some(Lunch::Over)
            }
            _ => None,
        };
        if let Some(l) = next {
            self.lunch = l;
        }
    }
}
