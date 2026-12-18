//! A front for lecturner (github.com/cancellogic/lecturner): drop a paper, press Read aloud, watch the log
//! (`cargo run --example read_aloud`).
//!
//! Runs `lecturner --rip-pdf <paper>` (or `--input` for a .txt; `--rip-pdf-only` with the switch on) on plain threads:
//! one waits for it, two copy its output line by line to the teleprinter. No async. `LECTURNER` names the program
//! (default: `lecturner` on the PATH); `LECTURNER_DIR` is where it runs, so it finds its lecturner.toml and writes
//! audio_out/ there. On a Wayland desktop (the Pi), drops need `PAPERPULP_X11=1`.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use paperpulp_core::{Button, Desk, InTray, LayoutStyle, PrinterHandle, PulseVar, Teleprinter, ToggleSwitch};
use paperpulp_desktop::DesktopApp;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
    let tray = InTray::new("Paper").accept(&["pdf", "txt"]);
    let paper = tray.files();
    desk.add(tray);
    let rip_only = desk.add_bound(ToggleSwitch::new("Rip only", false));
    let go = PulseVar::new();
    desk.add(Button::new("Read aloud").with_var(go.clone()));
    let printer = Teleprinter::new("lecturner").with_waker(desk.waker());
    let out = printer.handle();
    desk.add(printer);

    let busy = Arc::new(AtomicBool::new(false));
    DesktopApp::new("Read Aloud", desk)
        .with_system_fonts() // lecturner prints ✓ ✗ ✎, which Atkinson doesn't have
        .with_size(760.0, 560.0)
        .on_frame(move |_desk, _dt| {
            if !go.take_pressed() {
                return;
            }
            let mut say = out.clone();
            match paper.first() {
                _ if busy.load(Ordering::SeqCst) => drop(writeln!(say, "Still reading the last one.")),
                None => drop(writeln!(say, "Drop a paper in the tray first.")),
                Some(p) => run(p, rip_only.get(), out.clone(), busy.clone()),
            }
        })
        .run()?;
    Ok(())
}

fn run(paper: PathBuf, rip_only: bool, mut out: PrinterHandle, busy: Arc<AtomicBool>) {
    let exe = std::env::var("LECTURNER").unwrap_or_else(|_| "lecturner".into());
    let mut cmd = Command::new(&exe);
    let is_pdf = paper.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    match (is_pdf, rip_only) {
        (true, true) => cmd.arg("--rip-pdf").arg(&paper).arg("--rip-pdf-only"),
        (true, false) => cmd.arg("--rip-pdf").arg(&paper),
        (false, _) => cmd.arg("--input").arg(&paper),
    };
    if let Ok(dir) = std::env::var("LECTURNER_DIR") {
        cmd.current_dir(dir);
    }
    out.mark(&format!("$ {exe} {}", cmd.get_args().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")));
    let mut child = match cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = writeln!(out, "Couldn't start {exe}: {e}. Set LECTURNER=/path/to/lecturner.");
            return;
        }
    };
    busy.store(true, Ordering::SeqCst);
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
    ];
    for pipe in pipes.into_iter().flatten() {
        let mut out = out.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = writeln!(out, "{line}");
            }
        });
    }
    std::thread::spawn(move || {
        let status = child.wait();
        let _ = match status {
            Ok(s) if s.success() => writeln!(out, "Done."),
            Ok(s) => writeln!(out, "lecturner stopped: {s}"),
            Err(e) => writeln!(out, "lecturner went missing: {e}"),
        };
        busy.store(false, Ordering::SeqCst);
    });
}
