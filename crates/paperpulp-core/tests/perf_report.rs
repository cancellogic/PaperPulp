//! CPU cost per frame (layout + tessellation) for the main pieces and a bench-like desk.
//! Headless, so it runs anywhere, including a Raspberry Pi over SSH:
//!
//! ```text
//! cargo test --release -p paperpulp-core --test perf_report -- --ignored --nocapture
//! ```
//!
//! GPU upload and presentation are *not* included; compare these numbers across machines to see where the
//! CPU time goes, and against your frame budget (16.7 ms at 60 fps, 33 ms at 30 fps).

use paperpulp_core::*;
use std::time::Instant;

fn time(name: &str, mut desk: Desk, vp: Vec2) {
    for _ in 0..30 {
        let _ = desk.frame(vp, 0.016, &[]);
    }
    let n = 300;
    let t0 = Instant::now();
    let mut tris = 0;
    for _ in 0..n {
        let dl = desk.frame(vp, 0.016, &[]);
        tris = dl.indices.len() / 3;
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
    eprintln!("{name:<38} {ms:7.3} ms/frame  {tris:7} triangles");
}

/// Two full turns of noisy ink on a one-minute chart.
fn full_chart() -> ChartVar {
    let cv = ChartVar::playback(60.0).with_max_gap(1.0);
    let mut t = 0.0;
    while t < 125.0 {
        cv.push_at(t, 0.5 + 0.3 * (t as f32 * 0.7).sin() + 0.05 * (t as f32 * 9.0).sin());
        t += 0.05;
    }
    cv
}

fn single<P: Piece + 'static>(piece: P) -> Desk {
    let mut d = Desk::new();
    d.add(piece);
    d
}

fn dressed_gauge() -> DialGauge {
    DialGauge::new("Boiler #2 Pressure", Var::new(118.0))
        .with_range(0.0, 200.0, "PSI")
        .with_operating(90.0..=130.0)
        .with_safety_high(150.0)
        .with_ghosts(1.0, 3)
        .with_min_max()
        .with_trend(TrendPer::Minute)
}

fn scope() -> Oscilloscope {
    let sv = ScopeVar::new(120);
    for i in 0..120 {
        sv.push((i as f32 * 0.12).sin() * 0.6);
    }
    Oscilloscope::new("Scope", sv)
}

#[test]
#[ignore = "benchmark: run explicitly with --ignored --nocapture"]
fn perf_report() {
    let vp = Vec2::new(1380.0, 490.0);
    eprintln!("\npaperpulp perf report: {} x {} viewport, CPU only", vp.x, vp.y);
    time("empty desk", Desk::new(), vp);
    time("DialGauge, dressed", single(dressed_gauge()), vp);
    time(
        "DialGauge, alarming",
        single(DialGauge::new("B", Var::new(170.0)).with_range(0.0, 200.0, "PSI").with_safety_high(150.0)),
        vp,
    );
    time("DialGauge, caution stripes", single(DialGauge::fuel("F", Var::new(10.0))), vp);
    time("RotaryChart, 2 full turns of ink", single(RotaryChart::new("C", full_chart())), vp);
    time("Oscilloscope", single(scope()), vp);
    time("WatchFace", single(WatchFace::new("W", 745.0)), vp);

    let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
    desk.add(ToggleSwitch::new("Power", true));
    desk.add(RockerSwitch::new("Drive", false).with_marks("LO", "HI"));
    desk.add(LedLight::new("Ready", LedColor::Green, Var::new(true)));
    desk.add(LedLight::new("Redline", LedColor::Red, Var::new(false)));
    desk.add(ScrubNumber::new("Freq", 2.0, 0.5, 8.0, 0.5).with_unit("Hz"));
    desk.add(DialGauge::tachometer("Tach", Var::new(4.3)).with_livery(Livery::Navy));
    desk.add(DialGauge::fuel("Fuel", Var::new(72.0)).with_livery(Livery::Brown));
    desk.add(dressed_gauge().with_livery(Livery::White));
    desk.add(RotaryChart::new("Chart Rec", full_chart()));
    desk.add(WatchFace::new("Chrono", 745.0));
    desk.add(scope());
    time("FULL BENCH (11 pieces)", desk, vp);
}
