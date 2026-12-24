// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! A teleprinter log (`cargo run --example plant_log`).
//!
//! A worker thread prints boiler readings with `writeln!`; flipping the pump switch prints from the UI thread too.
//! Scroll back with the wheel or PageUp (the view holds and counts new lines); End goes live again. Tab or the arrows
//! move the keyboard focus between the switch and the printer.

use std::fmt::Write as _;
use std::time::Duration;

use paperpulp_desktop::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
    let printer = Teleprinter::new("Plant Log").with_waker(desk.waker());
    let mut out = printer.handle();
    let mut worker_out = out.clone();

    desk.add(ToggleSwitch::new("Pump", true).on_change(move |on| {
        let _ = writeln!(out, "------  pump switched {}", if on { "ON" } else { "OFF" });
    }));
    desk.add(printer);

    // Any thread can print: this one reads the "boiler" twice a second.
    std::thread::spawn(move || {
        for tick in 0u64.. {
            let psi = 110.0 + 30.0 * (tick as f32 * 0.07).sin();
            let note = if psi > 135.0 { "  HIGH: check relief valve" } else { "" };
            let _ = writeln!(worker_out, "{:>6}  boiler #2  {psi:6.1} psi{note}", tick);
            std::thread::sleep(Duration::from_millis(500));
        }
    });

    DesktopApp::new("PaperPulp — Plant Log", desk).with_size(820.0, 420.0).run()?;
    Ok(())
}
