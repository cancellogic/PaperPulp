//! Words to be spoken: what PaperPulp says out loud, and to whom it hands them.
//!
//! PaperPulp makes no sound itself. It decides *what* to say (who's speaking, what kind, how urgently) and hands
//! the words to whoever can speak: the system voice for Read aloud (installed by the desktop host), or a screen
//! reader through the accessibility tree. With neither, nothing is said and nothing fails.
//!
//! Function roadmap
//! ----------------
//! Pieces (a gauge going into alarm) and the desk itself (a new bubble in the WHAT? log) put `Utterance`s in a
//! per-thread outbox, like `clipboard::copy`. At the end of each frame the desk sorts them against the reader's
//! preferences (`user_prefs::ReadAloud`): kinds they've switched off are dropped, the rest go to the narrator sink
//! with the reader's speech rate. Alarms interrupt; everything else waits its turn (the narrator keeps only the
//! newest waiting line, since WHAT? holds the history). While a screen reader is active, the same words go to it
//! instead, so the two never talk over each other.

use std::cell::RefCell;

/// What kind of thing is being said (the reader chooses which kinds Read aloud speaks).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SpeechKind {
    Says,
    Thinks,
    Asks,
    Alarm,
    /// The reader asked for it (the read-aloud key, "Hear a sample"): always spoken.
    Requested,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Utterance {
    pub text: String,
    pub kind: SpeechKind,
    /// Cut in on whatever is being said (alarms; a fresh request).
    pub interrupt: bool,
    /// The reader's pace, 1.0 = the voice's normal.
    pub rate: f32,
}

/// Whoever speaks: given one utterance at a time; queueing and interrupting are its job.
pub type NarratorSink = Box<dyn FnMut(Utterance)>;

thread_local! {
    static OUTBOX: RefCell<Vec<Utterance>> = const { RefCell::new(Vec::new()) };
}

/// Ask for something to be said (the desk decides, at the end of the frame, whether the reader wants it).
pub fn say(text: impl Into<String>, kind: SpeechKind) {
    let interrupt = matches!(kind, SpeechKind::Alarm | SpeechKind::Requested);
    OUTBOX.with(|o| o.borrow_mut().push(Utterance { text: text.into(), kind, interrupt, rate: 1.0 }));
    crate::var::note_change();
}

pub(crate) fn take() -> Vec<Utterance> {
    OUTBOX.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

/// The reader's choice for this kind.
pub(crate) fn wanted(kind: SpeechKind, r: &crate::user_prefs::ReadAloud) -> bool {
    match kind {
        SpeechKind::Requested => true,
        _ if !r.on => false,
        SpeechKind::Says => r.says,
        SpeechKind::Thinks => r.thinks,
        SpeechKind::Asks => r.asks,
        SpeechKind::Alarm => r.alarms,
    }
}

/// A WHAT? log entry as it's read: "Fred, in Accounting, asks: did anyone order the extra boiler? 1, Yes. 2, No."
pub fn spoken_entry(e: &crate::bubble::DialogueEntry) -> (String, SpeechKind) {
    let who = if e.speaker_name.trim().is_empty() { "Someone".to_string() } else { e.speaker_name.clone() };
    let (verb, kind) = if e.is_question {
        ("asks", SpeechKind::Asks)
    } else if matches!(e.kind, crate::bubble::BubbleKind::Thought) {
        ("thinks", SpeechKind::Thinks)
    } else {
        ("says", SpeechKind::Says)
    };
    let mut text = format!("{who} {verb}: {}", e.text.trim());
    if !e.choices.is_empty() {
        let answers: Vec<String> = e
            .choices
            .iter()
            .enumerate()
            .map(|(i, c)| match crate::radial::key_for_petal(i) {
                Some(k) => format!("{k}, {c}"),
                None => c.clone(),
            })
            .collect();
        text.push_str(&format!(" Answers: {}.", answers.join(". ")));
    }
    (text, kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bubble::{BubbleKind, DialogueEntry};
    use crate::desk::{PocketId, Speaker};

    fn entry(kind: BubbleKind, text: &str, choices: &[&str]) -> DialogueEntry {
        DialogueEntry {
            seq: 1,
            speaker: Speaker::Pocket(PocketId(0)),
            speaker_name: "Fred, in Accounting".into(),
            kind,
            text: text.into(),
            at_secs: 0.0,
            is_question: !choices.is_empty(),
            choices: choices.iter().map(|c| c.to_string()).collect(),
        }
    }

    #[test]
    fn says_thinks_and_asks_read_clearly() {
        assert_eq!(
            spoken_entry(&entry(BubbleKind::Speech, "Lunch!", &[])).0,
            "Fred, in Accounting says: Lunch!"
        );
        assert_eq!(spoken_entry(&entry(BubbleKind::Thought, "Hmm.", &[])).1, SpeechKind::Thinks);
        let (q, kind) = spoken_entry(&entry(BubbleKind::Speech, "Extra boiler?", &["Yes", "No"]));
        assert_eq!(kind, SpeechKind::Asks);
        assert_eq!(q, "Fred, in Accounting asks: Extra boiler? Answers: 1, Yes. 2, No.");
    }

    #[test]
    fn the_reader_decides_what_is_read() {
        let mut r = crate::user_prefs::ReadAloud::default();
        assert!(!wanted(SpeechKind::Says, &r), "off by default");
        assert!(wanted(SpeechKind::Requested, &r), "asked-for reading always speaks");
        r.on = true;
        r.thinks = false;
        assert!(wanted(SpeechKind::Says, &r) && !wanted(SpeechKind::Thinks, &r));
    }
}
