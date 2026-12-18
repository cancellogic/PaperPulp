//! A teleprinter log (`cargo run --example plant_log`).
//!
//! A worker thread prints boiler readings with `writeln!`; flipping the pump switch prints from the UI thread too.
//! Scroll back with the wheel or PageUp (the view holds and counts new lines); End goes live again. Tab or the arrows
//! move the keyboard focus between the switch and the printer.

use std::fmt::Write as _;
use std::time::Duration;

use paperpulp_core::{Desk, LayoutStyle, Teleprinter, ToggleSwitch};
use paperpulp_desktop::DesktopApp;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
    let pump = desk.add_bound(ToggleSwitch::new("Pump", true));
    let printer = Teleprinter::new("Plant Log").with_waker(desk.waker());
    let mut out = printer.handle();
    desk.add(printer);

    // Any thread can print: this one reads the "boiler" twice a second.
    let mut worker_out = out.clone();
    std::thread::spawn(move || {
        for tick in 0u64.. {
            let psi = 110.0 + 30.0 * (tick as f32 * 0.07).sin();
            let note = if psi > 135.0 { "  HIGH: check relief valve" } else { "" };
            let _ = writeln!(worker_out, "{:>6}  boiler #2  {psi:6.1} psi{note}", tick);
            std::thread::sleep(Duration::from_millis(500));
        }
    });

    let mut was_on = pump.get();
    DesktopApp::new("PaperPulp — Plant Log", desk)
        .with_size(820.0, 420.0)
        .on_frame(move |_desk, _dt| {
            if pump.get() != was_on {
                was_on = pump.get();
                let _ = writeln!(out, "------  pump switched {}", if was_on { "ON" } else { "OFF" });
            }
        })
        .run()?;
    Ok(())
}
