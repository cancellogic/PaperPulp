//! Copying text out: pieces ask, the host's clipboard answers.
//!
//! Function roadmap
//! ----------------
//! Pieces have no host, so `copy(text)` drops the text in a per-thread outbox (the UI thread's, like `var::changes`)
//! and hands back a `CopyTicket`. At the end of each frame the desk empties the outbox into the host's clipboard
//! (`Desk::set_clipboard`; the desktop host installs the system one). Nothing installed, or the clipboard refused:
//! the text goes to a file in the temp folder instead, so a copy is never silently lost. Each ticket's `outcome()`
//! then says what happened, for the piece to show (the teleprinter stamps it on its title strip). Outcomes are kept
//! for the last `KEEP` copies only.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;

const KEEP: usize = 32;

/// What became of a copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Copied {
    /// On the system clipboard.
    Clipboard,
    /// No clipboard to be had (or it said no): written to this file instead.
    File(PathBuf),
    /// Neither worked.
    Failed(String),
}

/// A receipt for `copy`: ask it how things went once a frame has passed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CopyTicket(u64);

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static OUTBOX: RefCell<Vec<(u64, String)>> = const { RefCell::new(Vec::new()) };
    static OUTCOMES: RefCell<VecDeque<(u64, Copied)>> = const { RefCell::new(VecDeque::new()) };
}

/// Ask for `text` to go on the clipboard. Happens at the end of the current frame.
pub fn copy(text: impl Into<String>) -> CopyTicket {
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    OUTBOX.with(|o| o.borrow_mut().push((id, text.into())));
    crate::var::note_change();
    CopyTicket(id)
}

impl CopyTicket {
    /// `None` until the desk has handled it (the frame after `copy`).
    pub fn outcome(&self) -> Option<Copied> {
        OUTCOMES.with(|o| o.borrow().iter().find(|(id, _)| *id == self.0).map(|(_, c)| c.clone()))
    }
}

/// The host's clipboard: put this text on it, or say why not.
pub type ClipboardSink = Box<dyn FnMut(&str) -> Result<(), String>>;

/// Empty the outbox: into `sink` if there is one, else (or if it refuses) into a temp file.
pub(crate) fn deliver(sink: &mut Option<ClipboardSink>) {
    let waiting = OUTBOX.with(|o| std::mem::take(&mut *o.borrow_mut()));
    for (id, text) in waiting {
        let tried = sink.as_mut().map(|s| s(&text));
        let outcome = match tried {
            Some(Ok(())) => Copied::Clipboard,
            Some(Err(_)) | None => to_file(id, &text),
        };
        OUTCOMES.with(|o| {
            let mut o = o.borrow_mut();
            o.push_back((id, outcome));
            while o.len() > KEEP {
                o.pop_front();
            }
        });
        crate::var::note_change();
    }
}

fn to_file(id: u64, text: &str) -> Copied {
    let path = std::env::temp_dir().join(format!("paperpulp-copy-{}-{id}.txt", std::process::id()));
    match std::fs::write(&path, text) {
        Ok(()) => Copied::File(path),
        Err(e) => Copied::Failed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_reaches_the_sink_and_reports_back() {
        let got = std::rc::Rc::new(RefCell::new(String::new()));
        let seen = got.clone();
        let mut sink: Option<ClipboardSink> = Some(Box::new(move |t: &str| {
            seen.borrow_mut().push_str(t);
            Ok(())
        }));
        let ticket = copy("error[E0308]: mismatched types");
        assert_eq!(ticket.outcome(), None, "nothing until the desk delivers");
        deliver(&mut sink);
        assert_eq!(ticket.outcome(), Some(Copied::Clipboard));
        assert_eq!(*got.borrow(), "error[E0308]: mismatched types");
    }

    #[test]
    fn no_clipboard_means_a_file() {
        let mut refusing: Option<ClipboardSink> = Some(Box::new(|_: &str| Err("no display".into())));
        let ticket = copy("line one\nline two");
        deliver(&mut refusing);
        let Some(Copied::File(path)) = ticket.outcome() else { panic!("expected a file") };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "line one\nline two");
        let _ = std::fs::remove_file(path);
    }
}
