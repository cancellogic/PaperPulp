//! The reader's own preferences: how PaperPulp apps should read, move and speak for *this person*.
//!
//! These belong to the person, not to an app, so one small file is shared by every PaperPulp app they run:
//! `<private config root>/paperpulp/user-prefs.txt` (same private folder, permissions and atomic writes as the
//! bookmarks in `prefs`). Set text size once and every app opens at it.
//!
//! Function roadmap
//! ----------------
//! The file is plain `key = value` lines, read with a size cap; unknown keys and bad values are skipped so an old
//! or hand-edited file never stops an app from starting, and anything missing takes its default. `apply` pushes the
//! two settings every piece must honour without being told (reduced motion, bubble linger) into their UI-thread
//! switches; text size and read-aloud are the desk's to use. A desk only reads or writes the file when the host asks
//! (`Desk::load_user_prefs`), so tests and embedded desks never touch the reader's settings.

use std::path::PathBuf;

use crate::bubble::Linger;

const MAX_PREFS_BYTES: u64 = 16 * 1024;

/// What Read aloud reads.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ReadAloud {
    /// Master switch: nothing is read while this is off.
    pub on: bool,
    pub says: bool,
    pub thinks: bool,
    pub asks: bool,
    pub alarms: bool,
}

impl Default for ReadAloud {
    fn default() -> Self {
        Self { on: false, says: true, thinks: true, asks: true, alarms: true }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UserPrefs {
    pub read_aloud: ReadAloud,
    /// 1.0 = the system voice's normal pace; 0.5..2.0.
    pub speech_rate: f32,
    /// Text size, as Ctrl+ / Ctrl- set it: a multiplier on the 12 px body (`text_size`), 0.5..2.5.
    pub text_scale: f32,
    pub linger: Linger,
    pub reduce_motion: bool,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            read_aloud: ReadAloud::default(),
            speech_rate: 1.0,
            text_scale: 1.0,
            linger: Linger::Normal,
            reduce_motion: false,
        }
    }
}

impl UserPrefs {
    /// Where the reader's preferences live, if this system has a private config folder.
    pub fn path() -> Option<PathBuf> {
        crate::prefs::private_config_root().map(|root| root.join("paperpulp").join("user-prefs.txt"))
    }

    /// The saved preferences, or the defaults if there's no file (or no private folder, or it won't read).
    pub fn load() -> Self {
        Self::path().and_then(|p| read_capped(&p)).map(|text| Self::parse(&text)).unwrap_or_default()
    }

    /// Write them back (private folder, owner-only, atomic). Quietly does nothing without a private folder.
    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::path() else { return Ok(()) };
        if let Some(dir) = path.parent() {
            crate::prefs::ensure_private_dir(dir)?;
        }
        crate::prefs::write_private_atomic(&path, self.to_text().as_bytes())
    }

    /// Hand the settings every piece honours by itself to their UI-thread switches.
    pub fn apply(&self) {
        crate::motion::set_reduce_motion(self.reduce_motion);
        crate::bubble::set_linger(self.linger);
    }

    pub fn parse(text: &str) -> Self {
        let mut p = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            let flag = matches!(value, "yes" | "true" | "on" | "1");
            let number = value.parse::<f32>().ok().filter(|v| v.is_finite());
            match key {
                "read_aloud" => p.read_aloud.on = flag,
                "read_says" => p.read_aloud.says = flag,
                "read_thinks" => p.read_aloud.thinks = flag,
                "read_asks" => p.read_aloud.asks = flag,
                "read_alarms" => p.read_aloud.alarms = flag,
                "speech_rate" => p.speech_rate = number.map_or(p.speech_rate, |v| v.clamp(0.5, 2.0)),
                "text_scale" => p.text_scale = number.map_or(p.text_scale, crate::text_size::clamp_scale),
                "reduce_motion" => p.reduce_motion = flag,
                "bubbles_linger" => {
                    p.linger = match value {
                        "short" => Linger::Short,
                        "long" => Linger::Long,
                        "until_clicked" => Linger::UntilClicked,
                        _ => Linger::Normal,
                    }
                }
                _ => {}
            }
        }
        p
    }

    pub fn to_text(&self) -> String {
        let yn = |b: bool| if b { "yes" } else { "no" };
        let linger = match self.linger {
            Linger::Short => "short",
            Linger::Normal => "normal",
            Linger::Long => "long",
            Linger::UntilClicked => "until_clicked",
        };
        let r = &self.read_aloud;
        format!(
            "# PaperPulp reader preferences, shared by every PaperPulp app. Safe to edit.\n\
             read_aloud = {}\nread_says = {}\nread_thinks = {}\nread_asks = {}\nread_alarms = {}\n\
             speech_rate = {:.2}\ntext_scale = {:.2}\nbubbles_linger = {linger}\nreduce_motion = {}\n",
            yn(r.on),
            yn(r.says),
            yn(r.thinks),
            yn(r.asks),
            yn(r.alarms),
            self.speech_rate,
            self.text_scale,
            yn(self.reduce_motion),
        )
    }
}

fn read_capped(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(MAX_PREFS_BYTES).read_to_string(&mut text).ok()?;
    Some(text)
}

// ---------------------------------------------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------------------------------------------

/// The preferences pocket's controls, bound to vars the desk reads back each frame.
pub(crate) struct PrefsPanel {
    /// Index of the pocket in `Desk::pockets`.
    pub pocket: usize,
    read: crate::var::Var<bool>,
    says: crate::var::Var<bool>,
    thinks: crate::var::Var<bool>,
    asks: crate::var::Var<bool>,
    alarms: crate::var::Var<bool>,
    rate: crate::var::Var<f32>,
    text: crate::var::Var<f32>,
    linger: crate::var::Var<usize>,
    motion: crate::var::Var<bool>,
    pub sample: crate::var::PulseVar,
}

const LINGERS: [(Linger, &str); 4] =
    [(Linger::Short, "Short"), (Linger::Normal, "Normal"), (Linger::Long, "Long"), (Linger::UntilClicked, "Until clicked")];

impl PrefsPanel {
    /// A left-edge pocket with a gear tab: Read aloud and what it reads, speech rate, text size, how long bubbles
    /// stay, reduced motion, and a "Hear a sample" button.
    pub(crate) fn build(p: &UserPrefs, pocket_index: usize) -> (crate::desk::Pocket, Self) {
        use crate::desk::{Accordion, Edge, Pocket};
        use crate::widgets::{Button, CycleButton, ScrubNumber, ToggleSwitch};
        let mut pocket = Pocket::new("Preferences", Edge::Left, 290.0).with_tab_glyph(crate::glyph::gear);
        let c = &mut pocket.contents;
        let read = c.add_bound(ToggleSwitch::new("Read aloud", p.read_aloud.on));
        // What it reads, two by two (four in a row won't fit the pocket).
        let mut speech = Accordion::horizontal("Read speech");
        let says = speech.add_bound(ToggleSwitch::new("Says", p.read_aloud.says));
        let thinks = speech.add_bound(ToggleSwitch::new("Thinks", p.read_aloud.thinks));
        let mut questions = Accordion::horizontal("Read questions and alarms");
        let asks = questions.add_bound(ToggleSwitch::new("Asks", p.read_aloud.asks));
        let alarms = questions.add_bound(ToggleSwitch::new("Alarms", p.read_aloud.alarms));
        c.add(speech);
        c.add(questions);
        let rate_piece = ScrubNumber::new("Speech rate", p.speech_rate, 0.5, 2.0, 0.1).with_unit("×");
        let rate = rate_piece.value_var();
        c.add(rate_piece);
        let sample = crate::var::PulseVar::new();
        c.add(Button::new("Hear a sample").with_var(sample.clone()));
        // Shown as the body size in pixels (what a reader can picture); saved as the multiplier.
        use crate::text_size::{BODY_PX, SCALE_MAX, SCALE_MIN};
        let text_piece =
            ScrubNumber::new("Text size", p.text_scale * BODY_PX, SCALE_MIN * BODY_PX, SCALE_MAX * BODY_PX, 0.5)
                .with_unit("px");
        let text = text_piece.value_var();
        c.add(text_piece);
        let now = LINGERS.iter().position(|(l, _)| *l == p.linger).unwrap_or(1);
        let linger = c.add_bound(CycleButton::new("Bubbles stay", LINGERS.map(|(_, name)| name)));
        linger.set(now);
        let motion = c.add_bound(ToggleSwitch::new("Reduce motion", p.reduce_motion));
        let panel = Self { pocket: pocket_index, read, says, thinks, asks, alarms, rate, text, linger, motion, sample };
        (pocket, panel)
    }

    /// The preferences as the controls now show them (`base` supplies anything the panel doesn't hold).
    pub(crate) fn read(&self, base: &UserPrefs) -> UserPrefs {
        UserPrefs {
            read_aloud: ReadAloud {
                on: self.read.get(),
                says: self.says.get(),
                thinks: self.thinks.get(),
                asks: self.asks.get(),
                alarms: self.alarms.get(),
            },
            speech_rate: self.rate.get(),
            text_scale: crate::text_size::clamp_scale(self.text.get() / crate::text_size::BODY_PX),
            linger: LINGERS.get(self.linger.get()).map_or(base.linger, |(l, _)| *l),
            reduce_motion: self.motion.get(),
        }
    }

    /// Make the controls show `p` (after loading, or Ctrl+/- changed the text size).
    pub(crate) fn show(&self, p: &UserPrefs) {
        self.read.set(p.read_aloud.on);
        self.says.set(p.read_aloud.says);
        self.thinks.set(p.read_aloud.thinks);
        self.asks.set(p.read_aloud.asks);
        self.alarms.set(p.read_aloud.alarms);
        self.rate.set(p.speech_rate);
        self.text.set(p.text_scale * crate::text_size::BODY_PX);
        self.linger.set(LINGERS.iter().position(|(l, _)| *l == p.linger).unwrap_or(1));
        self.motion.set(p.reduce_motion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip_through_text() {
        let p = UserPrefs {
            read_aloud: ReadAloud { on: true, says: false, thinks: true, asks: true, alarms: true },
            speech_rate: 1.25,
            text_scale: 1.6,
            linger: Linger::UntilClicked,
            reduce_motion: true,
        };
        assert_eq!(UserPrefs::parse(&p.to_text()), p);
    }

    #[test]
    fn junk_and_old_files_still_load() {
        let p = UserPrefs::parse("text_scale = 99\nspeech_rate = NaN\nwho = knows\nno equals sign here\nread_aloud=yes");
        assert_eq!(p.text_scale, 2.5, "clamped");
        assert_eq!(p.speech_rate, 1.0, "a bad number keeps the default");
        assert!(p.read_aloud.on);
        assert_eq!(p.linger, Linger::Normal);
    }

    #[test]
    fn apply_sets_the_ui_thread_switches() {
        let p = UserPrefs { reduce_motion: true, linger: Linger::Long, ..UserPrefs::default() };
        p.apply();
        assert!(crate::motion::reduce_motion());
        assert_eq!(crate::bubble::linger(), Linger::Long);
        UserPrefs::default().apply();
        assert!(!crate::motion::reduce_motion());
    }
}
