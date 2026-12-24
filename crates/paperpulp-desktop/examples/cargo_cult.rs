// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Cargo with buttons (`cargo run --example cargo_cult`): pick a project, press Check / Build / Test / Clippy / Run /
//! Doc, and read cargo's output on the teleprinter. Buttons instead of remembered flags; hence the name.
//!
//! - **Project:** this folder unless you drop another project folder (or its Cargo.toml) on the tray.
//! - **Run target:** the project's examples and binaries, read from `cargo metadata`.
//! - **Prefix:** words put in front of cargo. `NAME=value` words become environment variables (`PAPERPULP_MAX_FPS=30`,
//!   `RUST_LOG=debug`), the rest wrap the command (`perf stat`, `valgrind`, `/usr/bin/time -v`). Split on spaces; no
//!   shell, so no quoting.
//! - **Args:** words after `--`, for Run and Test.
//! - **Cargo help:** the closed book at the printer's edge, our own guide to each button (cargo_cult_help.txt).
//! - **Copying:** each job starts a run on the printer (a tear-line with the command). When one fails, the printer
//!   asks whether to copy that run; the star menu's Copy takes everything on the paper any time.
//!
//! Function roadmap
//! ----------------
//! Every job is plain threads, no async: one copies cargo's stdout to the printer line by line, one its stderr, and a
//! watcher polls the child ten times a second so Stop can kill it, then prints the exit and the wall time. The UI
//! thread's frame hook only reads vars and flags, and asks the "copy it?" question when the watcher flags a failure
//! (not after Stop: you knew). `cargo metadata` runs on a thread too and comes back over a channel;
//! its JSON is scanned, not parsed (no serde here): each target object starts with `"kind":[...]` and the next
//! `"name":"..."` after it is the target's name.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use paperpulp_core::bubble::{Answer, Bubble};
use paperpulp_core::desk::Accordion;
use paperpulp_core::{
    Book, Button, CycleButton, Desk, InTray, LayoutStyle, ListVar, PieceId, PrinterHandle, PulseVar, Teleprinter, TextInput,
    Shelf, TextVar, ToggleSwitch, Var,
};
use paperpulp_desktop::DesktopApp;

/// Button label -> cargo subcommand (Run has its own row).
const VERBS: [(&str, &str); 5] = [("Check", "check"), ("Build", "build"), ("Test", "test"), ("Clippy", "clippy"), ("Doc", "doc")];

/// Stop's ink: quiet while nothing runs, alarm red while something does (the busy light lives on the button that
/// ends the job). Linear light.
const STOP_IDLE: [f32; 3] = [0.30, 0.32, 0.36];
const STOP_LIVE: [f32; 3] = [0.86, 0.12, 0.07];

/// Everything on the desk, and the handles the frame hook works with.
struct Panel {
    desk: Desk,
    project: ListVar<PathBuf>,
    presses: Vec<(&'static str, PulseVar)>,
    stop: PulseVar,
    stop_ink: Var<[f32; 3]>,
    release: Var<bool>,
    targets: ListVar<String>,
    target: Var<usize>,
    prefix_text: TextVar,
    args_text: TextVar,
    out: PrinterHandle,
    output_id: PieceId,
}

// Design notes. Cargo's output is wide and is what you read, so the printer runs the full width and takes the spare
// height; the controls are a short band above it, two rows: where and how (project, target, release, Run, Stop), then
// the everyday verbs and the two optional text fields. One accent (the theme's amber) marks the one primary action,
// Run; everything else is plain ink. Red appears only on Stop and only while there's something to stop. Text fields
// drop their plaid and mode tags: optional settings shouldn't be the loudest things on screen.
fn panel() -> Panel {
    let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
    desk.main.forced_horizontal = Some(false); // a band of controls over the printer
    let accent = desk.theme.accent;

    // Row 1: what to build and run, and the two buttons that matter most.
    let mut top = Accordion::horizontal("Project and run");
    let here = std::env::current_dir()
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "this folder".into());
    let tray = InTray::new("Project").accept(&["toml"]).folders(true).with_hint(format!("{here}  ·  drop another here"));
    let project = tray.files();
    top.add_with_share(tray, 2.0);
    let targets: ListVar<String> = ListVar::new();
    let target = top.add_bound(CycleButton::new("Run target", ["—"]).with_labels(targets.clone()));
    let release = top.add_bound(ToggleSwitch::new("Release build", true));
    let run = PulseVar::new();
    let amber = Var::new([accent[0], accent[1], accent[2]]);
    top.add(Button::new("Run").with_glyph(paperpulp_core::glyph::play).with_color(amber).with_var(run.clone()));
    let stop = PulseVar::new();
    let stop_ink = Var::new(STOP_IDLE);
    top.add(Button::new("Stop").with_glyph(paperpulp_core::glyph::stop).with_color(stop_ink.clone()).with_var(stop.clone()));

    // Row 2: the everyday verbs, then the optional extras.
    let mut verbs_row = Accordion::horizontal("Cargo");
    let mut presses: Vec<(&'static str, PulseVar)> = VERBS
        .iter()
        .map(|&(label, verb)| {
            let press = PulseVar::new();
            verbs_row.add(Button::new(label).with_var(press.clone()));
            (verb, press)
        })
        .collect();
    presses.push(("run", run));
    let prefix = TextInput::live("Prefix", "PAPERPULP_MAX_FPS=30  ·  perf stat").without_plaid().with_mode_tag(false);
    let prefix_text = prefix.var();
    verbs_row.add_with_share(prefix, 2.0);
    let args = TextInput::live("Program arguments", "after --, for Run and Test").without_plaid().with_mode_tag(false);
    let args_text = args.var();
    verbs_row.add_with_share(args, 2.0);

    let mut controls = Accordion::vertical("Controls");
    controls.add(top);
    controls.add(verbs_row);
    let controls_id = desk.add(controls);
    desk.set_share(controls_id, 0.9);

    // The printer, with the help book standing closed at its right edge: open it and it reads beside the output.
    let printer = Teleprinter::new("cargo").with_waker(desk.waker()).with_columns(110);
    let out = printer.handle();
    let mut output = Accordion::horizontal("Output");
    output.add_with_share(printer, 3.0);
    let shelf = Shelf::new();
    output.add(Book::new("Cargo help", help_text()).with_cover([0.30, 0.12, 0.04]).on_shelf(&shelf));
    let output_id = desk.add(output);
    desk.set_share(output_id, 3.0);
    Panel { desk, project, presses, stop, stop_ink, release, targets, target, prefix_text, args_text, out, output_id }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Panel { desk, project, presses, stop, stop_ink, release, targets, target, prefix_text, args_text, out, output_id } =
        panel();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()); // set when started by `cargo run`
    let busy = Arc::new(AtomicBool::new(false));
    let stopping = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let mut offer: Option<Bubble> = None;
    let (found_tx, found_rx) = mpsc::channel::<Result<Vec<String>, String>>();
    let mut seen_project = u64::MAX; // so the first frame reads this folder
    let mut dir = PathBuf::from(".");

    DesktopApp::new("Cargo Cult", desk)
        .with_size(980.0, 720.0)
        .on_frame(move |desk, _dt| {
            let mut say = out.clone();
            stop_ink.set(if busy.load(Ordering::SeqCst) { STOP_LIVE } else { STOP_IDLE });

            if failed.swap(false, Ordering::SeqCst) {
                offer = Some(desk.ask(output_id, "That one failed. Copy its output?", &[("copy", "Copy it"), ("no", "No")]));
            }
            if let Some(answer) = offer.as_ref().and_then(Bubble::answer) {
                if answer == Answer::Choice("copy".into()) {
                    out.copy_last_run();
                }
                offer = None;
            }

            if project.version() != seen_project {
                seen_project = project.version();
                dir = project_dir(project.first());
                let _ = writeln!(say, "Project: {}", dir.display());
                read_targets(cargo.clone(), dir.clone(), found_tx.clone());
            }
            if let Ok(found) = found_rx.try_recv() {
                match found {
                    Ok(list) => {
                        let _ = writeln!(say, "{} run targets", list.len());
                        targets.set(list);
                    }
                    Err(why) => {
                        let _ = writeln!(say, "cargo metadata: {why}");
                        targets.clear();
                    }
                }
            }
            if stop.take_pressed() && busy.load(Ordering::SeqCst) {
                stopping.store(true, Ordering::SeqCst);
            }
            for (verb, press) in &presses {
                if !press.take_pressed() {
                    continue;
                }
                if busy.load(Ordering::SeqCst) {
                    let _ = writeln!(say, "Still busy; Stop first.");
                    continue;
                }
                if let Some(old) = offer.take() {
                    old.dismiss(); // a new job makes the last question moot
                }
                let picked = targets.with(|t| t.get(target.get()).cloned());
                let job = Job {
                    cargo: &cargo,
                    verb,
                    release: release.get(),
                    target: picked.as_deref(),
                    prefix: &prefix_text.get(),
                    args: &args_text.get(),
                };
                start(job.command(&dir), out.clone(), busy.clone(), stopping.clone(), failed.clone());
            }
        })
        .run()?;
    Ok(())
}

/// The help book's text: our own guide to the panel (cargo_cult_help.txt beside this file; edit it freely), with its
/// `---` lines turned into page breaks.
fn help_text() -> String {
    // By line, not by "\n---\n": a Windows checkout may hand us \r\n endings.
    include_str!("cargo_cult_help.txt").lines().map(|l| if l.trim() == "---" { "\x0C" } else { l }).collect::<Vec<_>>().join("\n")
}

/// The tray's path as a project folder: a Cargo.toml means its folder; nothing means here.
fn project_dir(dropped: Option<PathBuf>) -> PathBuf {
    match dropped {
        Some(p) if p.is_file() => p.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")),
        Some(p) => p,
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    }
}

/// Ask `cargo metadata` for the examples and binaries, on a thread; the answer comes back over `tx`.
fn read_targets(cargo: String, dir: PathBuf, tx: mpsc::Sender<Result<Vec<String>, String>>) {
    std::thread::spawn(move || {
        let found = Command::new(&cargo)
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .current_dir(&dir)
            .output()
            .map_err(|e| e.to_string())
            .and_then(|o| {
                if o.status.success() {
                    Ok(scan_targets(&String::from_utf8_lossy(&o.stdout)))
                } else {
                    Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("failed").to_string())
                }
            });
        let _ = tx.send(found);
    });
}

// roadmap: find each `"kind":["example"]` / `"kind":["bin"]`, then the next `"name":"` and read to the closing quote.
// Examples first (that's what a demo runner wants) by bare name, then binaries marked "(bin)"; each list sorted.
fn scan_targets(json: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (kind, marker) in [("example", r#""kind":["example"]"#), ("bin", r#""kind":["bin"]"#)] {
        let mut names: Vec<String> = json
            .match_indices(marker)
            .filter_map(|(at, _)| {
                let rest = &json[at..];
                let start = rest.find(r#""name":""#)? + 8;
                let len = rest[start..].find('"')?;
                let name = &rest[start..start + len];
                Some(if kind == "bin" { format!("{name} (bin)") } else { name.to_string() })
            })
            .collect();
        names.sort();
        out.extend(names);
    }
    out
}

/// One press of a verb button, with the options as they were at that moment.
struct Job<'a> {
    cargo: &'a str,
    verb: &'a str,
    release: bool,
    target: Option<&'a str>,
    prefix: &'a str,
    args: &'a str,
}

impl Job<'_> {
    /// prefix env vars, prefix wrapper words, cargo, verb, --release, the run target, `--` and args.
    fn command(&self, dir: &Path) -> Command {
        let mut words = self.prefix.split_whitespace().peekable();
        let mut env = Vec::new();
        while let Some(w) = words.next_if(|w| !w.starts_with('-') && w.contains('=')) {
            env.extend(w.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())));
        }
        let wrapper: Vec<&str> = words.collect();
        let mut cmd = match wrapper.split_first() {
            Some((program, rest)) => {
                let mut c = Command::new(program);
                c.args(rest).arg(self.cargo);
                c
            }
            None => Command::new(self.cargo),
        };
        cmd.envs(env).arg(self.verb).current_dir(dir);
        if self.release {
            cmd.arg("--release");
        }
        if self.verb == "run" {
            match self.target.filter(|t| *t != "—") {
                Some(t) => match t.strip_suffix(" (bin)") {
                    Some(bin) => cmd.arg("--bin").arg(bin),
                    None => cmd.arg("--example").arg(t),
                },
                None => &mut cmd,
            };
        }
        if matches!(self.verb, "run" | "test") && !self.args.trim().is_empty() {
            cmd.arg("--").args(self.args.split_whitespace());
        }
        cmd
    }
}

/// Run `cmd` on plain threads: two copy its output to the printer, one watches for the end (or Stop).
fn start(mut cmd: Command, mut out: PrinterHandle, busy: Arc<AtomicBool>, stopping: Arc<AtomicBool>, failed: Arc<AtomicBool>) {
    let env: String = cmd.get_envs().filter_map(|(k, v)| Some(format!("{}={} ", k.to_string_lossy(), v?.to_string_lossy()))).collect();
    let words: Vec<String> = std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(|a| a.to_string_lossy().into_owned()).collect();
    out.mark(&format!("$ {env}{}", words.join(" ")));
    let mut child = match cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = writeln!(out, "Couldn't start {}: {e}", words[0]);
            return;
        }
    };
    busy.store(true, Ordering::SeqCst);
    stopping.store(false, Ordering::SeqCst);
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
        let began = Instant::now();
        let mut stopped = false;
        let status = loop {
            if stopping.swap(false, Ordering::SeqCst) {
                stopped = true;
                let _ = child.kill();
                let _ = writeln!(out, "Stopping…");
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => break Err(e),
            }
        };
        let secs = began.elapsed().as_secs_f32();
        let ok = matches!(&status, Ok(s) if s.success());
        let _ = match status {
            Ok(s) if s.success() => writeln!(out, "Finished in {secs:.1} s"),
            Ok(s) => writeln!(out, "Ended after {secs:.1} s: {s}"),
            Err(e) => writeln!(out, "Lost track of it after {secs:.1} s: {e}"),
        };
        busy.store(false, Ordering::SeqCst);
        failed.store(!ok && !stopped, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_help_book_has_its_pages() {
        let text = super::help_text();
        assert_eq!(text.matches('\x0C').count(), 11, "twelve sections, eleven page breaks");
        assert!(!text.contains("\n---"), "no break left as text");
        for button in ["Check", "Build", "Test", "Clippy", "Doc", "Run", "Release build", "Prefix"] {
            assert!(text.contains(&format!("\n{button}")), "a page for {button}");
        }
    }

    use super::*;

    /// `PAPERPULP_SAVE_RENDERS=1 cargo test -p paperpulp-desktop --example cargo_cult` draws the panel mid-job.
    #[test]
    fn render_for_a_look() {
        if std::env::var_os("PAPERPULP_SAVE_RENDERS").is_none() {
            return;
        }
        let Panel { mut desk, targets, stop_ink, mut out, .. } = panel();
        targets.set(vec!["bookshelf".into(), "cargo_cult".into()]);
        stop_ink.set(STOP_LIVE);
        out.mark("$ cargo build --release");
        for line in [
            "   Compiling paperpulp-core v0.1.0 (/home/pi/paperpulp/crates/paperpulp-core)",
            "   Compiling paperpulp-desktop v0.1.0 (/home/pi/paperpulp/crates/paperpulp-desktop)",
            "    Finished `release` profile [optimized] target(s) in 41.2s",
            "Finished in 41.3 s",
        ] {
            let _ = writeln!(out, "{line}");
        }
        out.mark("$ cargo test --release");
        let _ = writeln!(out, "error[E0308]: mismatched types");
        let _ = writeln!(out, "  --> crates/paperpulp-core/src/widgets/in_tray.rs:42:17");
        let vp = paperpulp_core::geom::Vec2::new(980.0, 720.0);
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let list = desk.frame(vp, 0.016, &[]);
        let fb = paperpulp_core::testkit::Framebuffer::rasterize(&list, 1960, 1440);
        let _ = fb.save_png(std::env::temp_dir().join("cargo_cult.png"));
    }

    #[test]
    fn metadata_targets_are_found_and_sorted() {
        let json = r#"{"targets":[{"kind":["lib"],"name":"core"},{"kind":["example"],"crate_types":["bin"],"name":"zed"},
            {"kind":["bin"],"name":"tool"},{"kind":["example"],"name":"alpha"}]}"#;
        assert_eq!(scan_targets(json), ["alpha", "zed", "tool (bin)"]);
    }

    #[test]
    fn this_workspace_lists_its_own_examples() {
        let (tx, rx) = mpsc::channel();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        read_targets(cargo, PathBuf::from(env!("CARGO_MANIFEST_DIR")), tx);
        let found = rx.recv_timeout(Duration::from_secs(60)).expect("metadata answered").expect("metadata ran");
        assert!(found.contains(&"cargo_cult".to_string()), "{found:?}");
        assert!(found.contains(&"bookshelf".to_string()));
    }

    #[test]
    fn the_prefix_splits_into_env_and_a_wrapper() {
        let job = Job {
            cargo: "cargo",
            verb: "run",
            release: true,
            target: Some("bookshelf"),
            prefix: "PAPERPULP_MAX_FPS=30 RUST_LOG=debug perf stat",
            args: "--fast  please",
        };
        let cmd = job.command(Path::new("."));
        assert_eq!(cmd.get_program(), "perf");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["stat", "cargo", "run", "--release", "--example", "bookshelf", "--", "--fast", "please"]);
        let envs: Vec<_> = cmd.get_envs().map(|(k, _)| k.to_string_lossy().into_owned()).collect();
        assert!(envs.contains(&"PAPERPULP_MAX_FPS".to_string()) && envs.contains(&"RUST_LOG".to_string()));
    }
}
