//! Pieces in words: what a piece is, what it's called, what it reads, and what can be done to it.
//!
//! Triangles carry no meaning, so each piece also describes itself (`Piece::describe`). Read aloud speaks it when a
//! piece is asked to read itself, and the desktop host turns it into the accessibility tree that screen readers
//! (VoiceOver, Narrator, Orca) navigate. One description serves both, so they can't disagree.
//!
//! Function roadmap
//! ----------------
//! `spoken()` orders the words the way screen readers do (name, then state, then value, then role), with an alarm
//! word ahead of the number because it matters more. Long text (a book's open pages, a log's last run) rides
//! separately in `text`, read only when asked for, never as part of the one-line summary.

/// What kind of thing a piece is, as a screen reader would call it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Role {
    /// Nothing more specific (decorative pieces, or ones that haven't described themselves).
    #[default]
    Generic,
    Button,
    /// On / off (switches, rockers).
    Switch,
    /// A number that steps (with increase / decrease).
    Number,
    /// A position along a track (sliders, rotary dials).
    Slider,
    /// A reading the user can't set (gauges, meters).
    Gauge,
    /// A light that's lit or not.
    Indicator,
    Clock,
    TextField,
    /// Pages of text to read (books, notebooks).
    Document,
    /// A running printout (the teleprinter).
    Log,
    /// A plot or chart.
    Chart,
    /// Holds other things (columns, trays).
    Group,
    /// Plain text.
    Label,
}

impl Role {
    /// The word a listener hears.
    pub fn word(self) -> &'static str {
        match self {
            Role::Generic => "",
            Role::Button => "button",
            Role::Switch => "switch",
            Role::Number => "number",
            Role::Slider => "slider",
            Role::Gauge => "gauge",
            Role::Indicator => "light",
            Role::Clock => "clock",
            Role::TextField => "text field",
            Role::Document => "document",
            Role::Log => "log",
            Role::Chart => "chart",
            Role::Group => "group",
            Role::Label => "",
        }
    }
}

/// What can be done to a piece without seeing it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct Actions {
    /// Press / toggle / open: what a click or Enter does.
    pub click: bool,
    pub increment: bool,
    pub decrement: bool,
    /// Has pages: a screen reader's scroll (and adjust) gestures turn them.
    pub pages: bool,
}

/// A number with its range, for sliders and steppers (screen readers announce "50 percent" and so on from it).
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Numeric {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Description {
    pub role: Role,
    pub name: String,
    /// The reading, in words and units: "163 PSI", "Sealed", "11:57".
    pub value: Option<String>,
    /// Something wrong that must be heard first: "alarm, not acknowledged", "caution".
    pub alarm: Option<String>,
    /// Switches: on or off.
    pub toggled: Option<bool>,
    pub numeric: Option<Numeric>,
    /// Long text, read only on request: the open pages, the last run.
    pub text: Option<String>,
    /// Everything from here to the end (a book from the open page on), for "read on". `read_out` prefers it.
    pub more_text: Option<String>,
    pub actions: Actions,
}

impl Description {
    pub fn new(role: Role, name: impl Into<String>) -> Self {
        Self { role, name: name.into(), ..Self::default() }
    }

    pub fn value(mut self, v: impl Into<String>) -> Self {
        self.value = Some(v.into());
        self
    }

    pub fn alarm(mut self, a: impl Into<String>) -> Self {
        self.alarm = Some(a.into());
        self
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn numeric(mut self, value: f64, min: f64, max: f64, step: f64) -> Self {
        self.numeric = Some(Numeric { value, min, max, step });
        self
    }

    pub fn text(mut self, t: impl Into<String>) -> Self {
        self.text = Some(t.into());
        self
    }

    pub fn more_text(mut self, t: impl Into<String>) -> Self {
        self.more_text = Some(t.into());
        self
    }

    pub fn pageable(mut self) -> Self {
        self.actions.pages = true;
        self
    }

    pub fn clickable(mut self) -> Self {
        self.actions.click = true;
        self
    }

    pub fn steppable(mut self) -> Self {
        self.actions.increment = true;
        self.actions.decrement = true;
        self
    }

    /// The one-line summary a listener hears on arriving: "Boiler #2 Pressure, alarm, 163 PSI, gauge".
    pub fn spoken(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.name.is_empty() {
            parts.push(self.name.clone());
        }
        if let Some(a) = &self.alarm {
            parts.push(a.clone());
        }
        if let Some(on) = self.toggled {
            parts.push(if on { "on".into() } else { "off".into() });
        }
        if let Some(v) = &self.value {
            if !v.is_empty() {
                parts.push(v.clone());
            }
        }
        let role = self.role.word();
        if !role.is_empty() {
            parts.push(role.into());
        }
        parts.join(", ")
    }

    /// The summary, then any long text: what "read this to me" reads. A book reads on from the open page to the
    /// end (stop it with the same key).
    pub fn read_out(&self) -> String {
        match self.more_text.as_ref().or(self.text.as_ref()) {
            Some(t) if !t.trim().is_empty() => format!("{}. {}", self.spoken(), t.trim()),
            _ => self.spoken(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_puts_the_alarm_before_the_number() {
        let d = Description::new(Role::Gauge, "Boiler #2 Pressure").value("163 PSI").alarm("alarm, not acknowledged");
        assert_eq!(d.spoken(), "Boiler #2 Pressure, alarm, not acknowledged, 163 PSI, gauge");
    }

    #[test]
    fn a_switch_says_on_or_off_and_text_waits_to_be_asked() {
        let d = Description::new(Role::Switch, "Release build").toggled(true);
        assert_eq!(d.spoken(), "Release build, on, switch");
        let book = Description::new(Role::Document, "The Fox").value("pages 3 and 4").text("Once there was a fox.");
        assert_eq!(book.spoken(), "The Fox, pages 3 and 4, document");
        assert_eq!(book.read_out(), "The Fox, pages 3 and 4, document. Once there was a fox.");
    }
}
