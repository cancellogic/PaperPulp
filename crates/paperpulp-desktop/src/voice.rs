//! The system's own voice, for Read aloud: `say` on macOS, `spd-say` or `espeak-ng` on Linux (Raspberry Pi OS
//! included), the built-in SAPI voice through PowerShell on Windows. Nothing is bundled, and no speech library is
//! linked: each line is spoken by running that program, so a system without one simply has no voice.
//!
//! Function roadmap
//! ----------------
//! One background thread owns the voice. Utterances arrive over a channel (no async). The thread speaks one at a
//! time, checking every 50 ms while one is running: an utterance marked `interrupt` (an alarm, a reading the user
//! just asked for) kills the current line and starts at once; any other keeps only the newest waiting line, because
//! the WHAT? log holds the history and a backlog read minutes late helps nobody. Text always goes in on the
//! program's standard input (or as a single argument after `--` for spd-say), never through a shell, so nothing in a
//! bubble can be run as a command. The rate maps the reader's 0.5..2.0 onto each program's own scale.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Duration;

use paperpulp_core::speech::Utterance;

/// A speech program found on this system.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    /// macOS `say`.
    Say,
    /// Linux speech-dispatcher's `spd-say` (talks to the user's configured voice).
    SpdSay,
    /// `espeak-ng` (or classic `espeak`) directly.
    Espeak(&'static str),
    /// Windows SAPI through PowerShell.
    PowerShell,
}

impl Engine {
    /// The first speech program available here, if any.
    pub fn find() -> Option<Engine> {
        if cfg!(target_os = "macos") {
            return on_path("say").map(|_| Engine::Say);
        }
        if cfg!(windows) {
            return on_path("powershell.exe").or_else(|| on_path("powershell")).map(|_| Engine::PowerShell);
        }
        if on_path("spd-say").is_some() {
            return Some(Engine::SpdSay);
        }
        ["espeak-ng", "espeak"].into_iter().find(|p| on_path(p).is_some()).map(Engine::Espeak)
    }

    /// The command that speaks `text` at `rate`, and the text to feed its standard input (if it reads it there).
    pub fn command(self, text: &str, rate: f32) -> (Command, Option<String>) {
        let rate = rate.clamp(0.5, 2.0);
        match self {
            Engine::Say => {
                let mut c = Command::new("say");
                c.args(["-r", &format!("{:.0}", 175.0 * rate), "-f", "-"]);
                (c, Some(text.to_string()))
            }
            Engine::SpdSay => {
                let mut c = Command::new("spd-say");
                // --wait so the child lives as long as the speech does; one argument after --, so a line starting
                // with "-" is never read as an option.
                c.args(["--wait", "-r", &format!("{:.0}", ((rate - 1.0) * 100.0).clamp(-100.0, 100.0)), "--", text]);
                (c, None)
            }
            Engine::Espeak(program) => {
                let mut c = Command::new(program);
                c.args(["-s", &format!("{:.0}", 175.0 * rate), "--stdin"]);
                (c, Some(text.to_string()))
            }
            Engine::PowerShell => {
                let mut c = Command::new("powershell");
                let script = format!(
                    "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
                     $s.Rate = {}; $s.Speak([Console]::In.ReadToEnd())",
                    ((rate - 1.0) * 10.0).round().clamp(-10.0, 10.0) as i32
                );
                c.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
                (c, Some(text.to_string()))
            }
        }
    }

    /// Stop anything the engine's own service is still saying (speech-dispatcher keeps talking after its client is
    /// killed).
    fn hush(self) {
        if self == Engine::SpdSay {
            let _ = Command::new("spd-say").arg("--cancel").stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
}

fn on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(program)).find(|p| p.is_file())
}

/// The system voice, ready to hand to `Desk::set_narrator`. `None` if this system has no speech program.
pub fn system_voice() -> Option<impl FnMut(Utterance)> {
    let engine = Engine::find()?;
    let (tx, rx) = mpsc::channel::<Utterance>();
    std::thread::Builder::new().name("paperpulp-voice".into()).spawn(move || speak_loop(engine, rx)).ok()?;
    let tx: Sender<Utterance> = tx;
    Some(move |u: Utterance| {
        let _ = tx.send(u);
    })
}

fn start(engine: Engine, u: &Utterance) -> Option<Child> {
    if u.text.trim().is_empty() {
        return None;
    }
    let (mut cmd, stdin_text) = engine.command(&u.text, u.rate);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    cmd.stdin(if stdin_text.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd.spawn().ok()?;
    if let (Some(text), Some(mut pipe)) = (stdin_text, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
        // Dropping the pipe closes it: the program sees the end of its text.
    }
    Some(child)
}

fn speak_loop(engine: Engine, rx: Receiver<Utterance>) {
    let mut speaking: Option<Child> = None;
    let mut waiting: Option<Utterance> = None;
    loop {
        // Take everything that's arrived: an interruption stops the current line; otherwise newest wins.
        loop {
            let next = if speaking.is_none() && waiting.is_none() {
                match rx.recv() {
                    Ok(u) => Some(u),
                    Err(_) => return, // the desk is gone
                }
            } else {
                match rx.try_recv() {
                    Ok(u) => Some(u),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        if let Some(mut c) = speaking.take() {
                            let _ = c.kill();
                        }
                        return;
                    }
                }
            };
            let Some(u) = next else { break };
            if u.interrupt {
                if let Some(mut c) = speaking.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                    engine.hush();
                }
            }
            waiting = Some(u);
        }
        let finished = match speaking.as_mut() {
            Some(c) => !matches!(c.try_wait(), Ok(None)),
            None => true,
        };
        if finished {
            speaking = waiting.take().and_then(|u| start(engine, &u));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(c: &Command) -> Vec<String> {
        std::iter::once(c.get_program()).chain(c.get_args()).map(|a| a.to_string_lossy().into_owned()).collect()
    }

    /// A stand-in speech program: writes each line it's given to a log, then "speaks" for a moment.
    #[cfg(unix)]
    #[test]
    fn newest_waiting_line_wins_and_alarms_cut_in() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("paperpulp_voice_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("spoken.txt");
        let script = dir.join("fake-espeak");
        let l = log.display();
        std::fs::write(&script, format!("#!/bin/sh\nt=$(cat)\necho \"start $t\" >> '{l}'\nsleep 0.6\necho \"done $t\" >> '{l}'\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let program: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());

        let (tx, rx) = mpsc::channel::<Utterance>();
        let worker = std::thread::spawn(move || speak_loop(Engine::Espeak(program), rx));
        let line = |text: &str, interrupt: bool| Utterance {
            text: text.into(),
            kind: paperpulp_core::speech::SpeechKind::Says,
            interrupt,
            rate: 1.0,
        };
        tx.send(line("first", false)).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        tx.send(line("second, never heard", false)).unwrap();
        tx.send(line("third", false)).unwrap();
        // "third" starts when "first" ends (~0.6 s) and ends ~1.2 s: wait until the voice is idle.
        std::thread::sleep(Duration::from_millis(1400));
        tx.send(line("fourth, cut off", false)).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        tx.send(line("ALARM", true)).unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        drop(tx);
        worker.join().unwrap();
        let heard = std::fs::read_to_string(&log).unwrap();
        let heard: Vec<&str> = heard.lines().filter(|l| !l.is_empty()).collect();
        let started: Vec<&str> = heard.iter().filter_map(|l| l.strip_prefix("start ")).collect();
        let done: Vec<&str> = heard.iter().filter_map(|l| l.strip_prefix("done ")).collect();
        assert_eq!(started, ["first", "third", "fourth, cut off", "ALARM"], "the second never started: newest wins");
        assert_eq!(done, ["first", "third", "ALARM"], "the alarm cut the fourth off mid-line");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_never_reaches_a_shell_and_rates_map_to_each_program() {
        let nasty = "-rf $(rm -rf ~); `reboot`";
        let (c, stdin) = Engine::Say.command(nasty, 1.0);
        assert_eq!(words(&c), ["say", "-r", "175", "-f", "-"]);
        assert_eq!(stdin.as_deref(), Some(nasty), "macOS reads the text from stdin");
        let (c, stdin) = Engine::SpdSay.command(nasty, 2.0);
        assert_eq!(words(&c), ["spd-say", "--wait", "-r", "100", "--", nasty], "one argument, after --");
        assert!(stdin.is_none());
        let (c, _) = Engine::Espeak("espeak-ng").command("hi", 0.5);
        assert_eq!(words(&c), ["espeak-ng", "-s", "88", "--stdin"]);
        let (c, stdin) = Engine::PowerShell.command(nasty, 1.5);
        assert!(words(&c).last().unwrap().contains("$s.Rate = 5"));
        assert!(!words(&c).iter().any(|w| w.contains("reboot")), "the text is not in the script");
        assert_eq!(stdin.as_deref(), Some(nasty));
    }
}
