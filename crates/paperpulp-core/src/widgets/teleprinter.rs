//! `Teleprinter`: a continuous roll of greenbar paper that any thread can print to, `writeln!`-style.
//!
//! Function roadmap
//! ----------------
//! *Writing.* `PrinterHandle` is a cloneable, thread-safe `Arc<Mutex<..>>` that implements `std::fmt::Write`, so
//! `writeln!(out, "...")` works from any thread. Text collects in a partial line; every newline moves a finished line
//! to a pending queue, and each write wakes a sleeping desk (once per frame, however many writes).
//!
//! *Paper.* Fixed paper, like the book: `columns` monospace characters wide (80 by default), so the paper's own
//! wrapping is a count of characters, never a measurement. The piece drains the queue each step, wraps lines into
//! rows, and keeps up to `ROLL_BYTES` of text (older rows fall off the top, counted in `dropped` so each row keeps a
//! stable absolute number). Rows remember whether they start a printed line, so copies get the program's own lines.
//!
//! *Print size.* Always the reader's: Normal mono times their text size (and the Size petal), never shrunk to fit
//! the card. The paper sits at its natural width, centred, when the card is wider. When it's narrower, rows that don't
//! fit fade out at the right edge (a fade says "more this way"; a hard cut hides it), or, with Wrap on, each row is
//! re-wrapped to the visible width for display only. A window too small for the output is allowed: we do our best.
//!
//! *Wanting to be read.* A click (or Enter) says "I'm reading this": for three minutes after the last touch, or until
//! a click elsewhere or Escape, the printer asks for room like an alarming gauge does (bubbles dodge it, it's first
//! to stay open), but without the alarm's look. Its layout weight rubber-bands: it climbs while the paper shows
//! fewer than its columns and eases back once it has them, so it settles at full width if the window allows it.
//!
//! *Turned:* on a card too narrow to read upright (< 16 columns) but tall enough to show three times as much of
//! each line sideways, the paper turns a quarter clockwise (top to bottom, like the spines; newer lines to the left).
//! Clicking it still asks for width, and with enough it stands upright again.
//!
//! *Folded flat* (a spine), the newest text streams along it like ticker tape, set like a book's spine title, so a
//! glance says it's printing. Reduced motion: the text steps instead of sliding.
//!
//! *Cheap.* Each row's text is drawn once and kept as a snapshot keyed by its absolute row number, then replayed: a
//! still printout costs one vertex copy per visible row. Greenbar bands and tractor holes are a few rectangles and
//! circles placed by absolute row (bands of three rows, a hole every third row), so they travel with the paper.
//!
//! *Live and hold.* Live, the newest row sits at the bottom and new rows feed in from below: the paper slides up by
//! the number of new rows, easing out over a few frames (drawn at the page-turn pace, not the display's full rate). Scrolling back (wheel, PageUp, or Up when engaged) holds the
//! view on an absolute row; new rows then don't move it, and the title strip counts them. End, or scrolling past the
//! newest row, goes live again. Keys follow the desk's two levels: focused, PageUp / PageDown / Home / End and
//! Enter to engage; engaged, Up / Down by a row too, and Escape to let go.
//!
//! *Star menu.* Copy (everything on the paper), Save .txt, Reset (a clean sheet), Size (Larger / Smaller), and
//! WRAP / wrap (case shows the state, like a gauge's DIGITAL / digital).
//!
//! *Pause / play.* The header's right end shows ▶ while live and ⏸ with a count while paused ("⏸ 1220": that many
//! lines printed since). It shows the state, like a lamp, and is the button: click it, or press Space (a screen
//! reader's "press"), to pause where you are or play on from the newest line. Scrolling back pauses too; End or
//! scrolling past the newest line plays on.
//!
//! *Runs and copying.* `PrinterHandle::mark(label)` starts a run: a tear-line across the paper with the label on it.
//! Each row remembers whether it starts a printed line or continues a wrapped one, so copied text has the line
//! breaks it was printed with, not the paper's. `copy_last_run` takes the last mark to the end (the label first), Copy
//! everything still on the paper; either goes through `clipboard::copy`, and the title strip stamps the outcome
//! for a few seconds. With no clipboard the text lands in a temp file and the paper prints where. Copies can be asked
//! for from any thread too (`copy_last_run` / `copy_all` on the handle), which is how an app offers "copy the errors?"
//! after a failed job.
//!
//! *Saving.* "Save txt" writes everything on the paper (as "Copy all" would copy it) to
//! `<title>-<YYYY-MM-DD>-<HHMMSS>.txt` (UTC, from the system clock; a Pi without a real-time clock may be wrong until
//! it syncs) in `with_save_dir`, default the folder the app started in. A name already taken gets `-2`, `-3`... The
//! path is printed on the paper so it can be found, and copied.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::canvas::{capture, Canvas, Snapshot};
use crate::clipboard::{self, CopyTicket, Copied};
use crate::geom::{Rect, Vec2};
use crate::glyph;
use crate::pages::menu_star;
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::text::{Align, FontRole};
use crate::wake::Waker;
use crate::text_size::{fit_width, MONO_ADVANCE, TEXT_LARGE, TEXT_NORMAL, TEXT_SMALL};

// Linear light: white paper, pale green bars, punched holes, dark ink.
const PAPER: [f32; 4] = [0.94, 0.95, 0.93, 1.0];
const GREENBAR: [f32; 4] = [0.62, 0.82, 0.62, 0.45];
const HOLE: [f32; 4] = [0.05, 0.05, 0.06, 1.0];
const INK: [f32; 4] = [0.05, 0.06, 0.07, 1.0];
/// Run marks: a faded carbon blue.
const MARK_INK: [f32; 4] = [0.05, 0.12, 0.35, 1.0];

const FONT: f32 = TEXT_NORMAL; // body text at Normal print; the Size petal scales it from here
/// Row pitch as a multiple of the font's line height.
const LEADING: f32 = 1.25;
/// Tractor-feed margin either side, as a multiple of one character width.
const MARGIN_CHARS: f32 = 3.0;
/// Text kept on the paper: 1 MiB, about a third of War and Peace ("War in 3 pieces"). Oldest rows go first.
const ROLL_BYTES: usize = 1 << 20;
/// How long a click keeps the printer asking for room (seconds since the last touch).
const ATTENTION_SECS: f32 = 180.0;
/// The step `next_frame_in` probes with to ask "is the weight still moving?".
const SETTLE_PROBE: f32 = 1.0 / 30.0;
/// Feed animation: per-second decay of the remaining slide.
const FEED_RATE: f32 = 14.0;
/// Row snapshots kept.
const KEEP_ROWS: usize = 160;
const PRINT_STEP: f32 = 1.15;
const PRINT_RANGE: (f32, f32) = (0.7, 2.3);

const CMD_RESET: &str = "printer.reset";
const CMD_COPY_ALL: &str = "printer.copy_all";
const CMD_WRAP: &str = "printer.wrap";
const CMD_SAVE: &str = "printer.save";
const CMD_BIGGER: &str = "printer.bigger";
const CMD_SMALLER: &str = "printer.smaller";

/// What a handle has sent that the paper hasn't taken yet.
enum Printed {
    Line(String),
    Mark(String),
}

/// Which text a copy takes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CopyWhat {
    LastRun,
    All,
}

/// Something asked of the paper from a handle.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Ask {
    Copy(CopyWhat),
    Save,
}

#[derive(Default)]
struct Roll {
    partial: String,
    pending: Vec<Printed>,
    torn: bool,
    ask: Option<Ask>,
    waker: Option<Waker>,
}

/// One row of paper.
struct Row {
    text: String,
    kind: RowKind,
    /// Characters in `text` (the face is monospace, so this is its width in columns).
    len: usize,
}

impl Row {
    fn new(text: String, kind: RowKind) -> Self {
        let len = text.chars().count();
        Self { text, kind, len }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum RowKind {
    /// The first row of a printed line.
    Start,
    /// A wrapped continuation of the row above.
    More,
    /// A run's tear-line; `text` is its label.
    Mark,
}

/// The writing end of a teleprinter: clone it, send it to other threads, `writeln!` to it.
#[derive(Clone, Default)]
pub struct PrinterHandle {
    roll: Arc<Mutex<Roll>>,
}

impl PrinterHandle {
    /// Print text; every `\n` finishes a line.
    pub fn print(&self, text: &str) {
        let Ok(mut roll) = self.roll.lock() else { return };
        for (i, piece) in text.split('\n').enumerate() {
            if i > 0 {
                let line = std::mem::take(&mut roll.partial);
                roll.pending.push(Printed::Line(line));
            }
            roll.partial.push_str(piece);
        }
        if let Some(w) = &roll.waker {
            w.wake();
        }
    }

    /// Print a whole line.
    pub fn println(&self, line: &str) {
        self.print(line);
        self.print("\n");
    }

    /// Start a run: a tear-line across the paper, labelled (the command, say). "Copy run" copies from the last one.
    /// An unfinished line is finished first.
    pub fn mark(&self, label: &str) {
        let Ok(mut roll) = self.roll.lock() else { return };
        if !roll.partial.is_empty() {
            let line = std::mem::take(&mut roll.partial);
            roll.pending.push(Printed::Line(line));
        }
        roll.pending.push(Printed::Mark(label.to_string()));
        if let Some(w) = &roll.waker {
            w.wake();
        }
    }

    /// Copy the last run (from the last `mark`) to the clipboard, as if picked from the star menu. Any thread.
    pub fn copy_last_run(&self) {
        self.ask_copy(CopyWhat::LastRun);
    }

    /// Copy everything still on the paper. Any thread.
    pub fn copy_all(&self) {
        self.ask_copy(CopyWhat::All);
    }

    /// Save everything on the paper to a .txt file, as if picked from the star menu. Any thread.
    pub fn save_txt(&self) {
        self.ask(Ask::Save);
    }

    fn ask_copy(&self, what: CopyWhat) {
        self.ask(Ask::Copy(what));
    }

    fn ask(&self, ask: Ask) {
        if let Ok(mut roll) = self.roll.lock() {
            roll.ask = Some(ask);
            if let Some(w) = &roll.waker {
                w.wake();
            }
        }
    }

    /// Tear off the printout: the paper starts clean.
    pub fn tear_off(&self) {
        if let Ok(mut roll) = self.roll.lock() {
            roll.torn = true;
            roll.pending.clear();
            roll.partial.clear();
            if let Some(w) = &roll.waker {
                w.wake();
            }
        }
    }
}

impl std::fmt::Write for PrinterHandle {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.print(s);
        Ok(())
    }
}

pub struct Teleprinter {
    title: String,
    handle: PrinterHandle,
    columns: usize,
    capacity: usize,
    rows: VecDeque<Row>,
    /// Rows that fell off the top: `dropped + i` is row `i`'s absolute number.
    dropped: u64,
    /// The unfinished line, as last seen (drawn at the bottom, not cached).
    partial: String,
    /// `Some(top row)` while scrolled back; `None` = live.
    held: Option<u64>,
    /// Rows that arrived while held.
    unseen: usize,
    /// Rows of slide still to play (live feed animation).
    feed: f32,
    print: f32,
    engaged: bool,
    menu: RadialVar,
    menu_request: Option<RadialRequest>,
    /// Visible rows at the last draw (for PageUp / PageDown).
    visible: Cell<usize>,
    snaps: RefCell<RowCache>,
    /// Where "Save txt" writes (`None`: the current folder).
    save_dir: Option<std::path::PathBuf>,
    /// A copy on its way, and how many lines it holds.
    copying: Option<(CopyTicket, usize)>,
    /// What the title strip says about the last copy, and for how much longer.
    stamp: Option<(String, f32)>,
    /// Bytes of text on the paper (capped at `ROLL_BYTES`).
    bytes: usize,
    /// Rows longer than the visible width: re-wrap them (true) or fade them at the edge (false, the default).
    wrap: bool,
    /// Seconds left of "I'm reading this" (0 = not asking for room).
    attention: f32,
    /// The layout weight being asked for: 1 at rest; while attentive it rubber-bands toward full width.
    room_weight: f32,
    /// Last laid-out width, and the width that shows every column (both on screen, from the last layout / draw).
    laid_w: f32,
    full_w: Cell<f32>,
    /// Measured mono advance per pixel of font size (for `size_hint`, which has no canvas).
    advance: Cell<f32>,
    /// Folded flat: the ticker's text as last drawn (key, snapshot, width), how far it has yet to slide
    /// (characters), and the absolute row it has shown up to.
    ticker: RefCell<Option<(u64, Snapshot, f32)>>,
    ticker_slide: Cell<f32>,
    ticker_seen: Cell<u64>,
    /// Whether the last draw turned the paper a quarter (a card too narrow to read upright).
    turned: Cell<bool>,
    /// Where the header's ▶ / ⏸ control was last drawn (clicking it pauses or plays on).
    pause_at: Cell<Rect>,
}

#[derive(Default)]
struct RowCache {
    key: u32,
    rows: Vec<(u64, Snapshot)>,
}

impl Teleprinter {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            handle: PrinterHandle::default(),
            columns: 80,
            capacity: usize::MAX,
            rows: VecDeque::new(),
            dropped: 0,
            partial: String::new(),
            held: None,
            unseen: 0,
            feed: 0.0,
            print: 1.0,
            engaged: false,
            menu: RadialVar::new(),
            menu_request: None,
            visible: Cell::new(1),
            snaps: RefCell::new(RowCache::default()),
            save_dir: None,
            copying: None,
            stamp: None,
            bytes: 0,
            wrap: false,
            attention: 0.0,
            room_weight: 1.0,
            laid_w: 0.0,
            full_w: Cell::new(f32::INFINITY),
            advance: Cell::new(MONO_ADVANCE),
            ticker: RefCell::new(None),
            ticker_slide: Cell::new(0.0),
            ticker_seen: Cell::new(0),
            turned: Cell::new(false),
            pause_at: Cell::new(Rect::new(0.0, 0.0, 0.0, 0.0)),
        }
    }

    /// The writing end. Clone it freely; it works from any thread.
    pub fn handle(&self) -> PrinterHandle {
        self.handle.clone()
    }

    /// Wake the desk when something is printed (pass `desk.waker()`), so a sleeping window shows new lines at once.
    pub fn with_waker(self, waker: Waker) -> Self {
        if let Ok(mut roll) = self.handle.roll.lock() {
            roll.waker = Some(waker);
        }
        self
    }

    /// Paper width in characters (default 80).
    pub fn with_columns(mut self, columns: usize) -> Self {
        self.columns = columns.max(8);
        self
    }

    /// The folder "Save txt" writes to (default: the folder the app was started in).
    pub fn with_save_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.save_dir = Some(dir.into());
        self
    }

    /// Rows kept before the oldest fall off (default: as many as fit in 1 MiB of text).
    pub fn with_capacity(mut self, rows: usize) -> Self {
        self.capacity = rows.max(16);
        self
    }

    /// Rows printed so far that are still on the paper.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Is the view live (following new rows)?
    pub fn is_live(&self) -> bool {
        self.held.is_none()
    }

    /// Live → paused where the paper is now (new lines are counted, not shown); paused → live at the newest line.
    fn toggle_pause(&mut self) {
        if self.held.is_some() {
            self.scroll(i64::MAX / 4);
        } else {
            let n = self.visible.get().max(1);
            self.held = Some(self.top(n));
            self.unseen = 0;
        }
    }

    fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 16.0, rect.y + 14.0)
    }

    /// Wrap one line to the paper's width (by characters: the face is monospace).
    // roadmap: rows back into printed lines: a Start row (or a Mark) begins a line, a More row is glued onto the one
    // before; "last run" begins at the newest Mark (all rows if there's none). The unfinished line rides along.
    fn copy_text(&self, what: CopyWhat) -> (String, usize) {
        let from = match what {
            CopyWhat::All => 0,
            CopyWhat::LastRun => self.rows.iter().rposition(|r| r.kind == RowKind::Mark).unwrap_or(0),
        };
        let mut lines: Vec<String> = Vec::new();
        for row in self.rows.iter().skip(from) {
            match (row.kind, lines.last_mut()) {
                (RowKind::More, Some(last)) => last.push_str(&row.text),
                _ => lines.push(row.text.clone()),
            }
        }
        if !self.partial.is_empty() {
            lines.push(self.partial.clone());
        }
        let n = lines.len();
        let mut text = lines.join("\n");
        if n > 0 {
            text.push('\n');
        }
        (text, n)
    }

    fn start_copy(&mut self, what: CopyWhat) {
        let (text, n) = self.copy_text(what);
        if n == 0 {
            self.stamp = Some(("Nothing to copy".into(), 3.0));
            return;
        }
        self.copying = Some((clipboard::copy(text), n));
    }

    fn save_txt(&mut self) {
        let (text, n) = self.copy_text(CopyWhat::All);
        if n == 0 {
            self.stamp = Some(("Nothing to save".into(), 3.0));
            return;
        }
        let dir = self.save_dir.clone().or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| ".".into());
        let stem = format!("{}-{}", file_safe(&self.title), utc_stamp(std::time::SystemTime::now()));
        let path = (1..1000)
            .map(|k| dir.join(if k == 1 { format!("{stem}.txt") } else { format!("{stem}-{k}.txt") }))
            .find(|p| !p.exists())
            .unwrap_or_else(|| dir.join(format!("{stem}.txt")));
        self.stamp = Some(match std::fs::write(&path, text) {
            Ok(()) => {
                self.handle.println(&format!("(saved {n} lines to {})", path.display()));
                (format!("Saved {n} lines"), 3.0)
            }
            Err(e) => (format!("Couldn't save: {e}"), 6.0),
        });
    }

    fn wrap(&self, line: &str) -> Vec<String> {
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            return vec![String::new()];
        }
        chars.chunks(self.columns).map(|c| c.iter().collect()).collect()
    }

    fn take_printed(&mut self) {
        let (lines, partial, torn, copy) = {
            let Ok(mut roll) = self.handle.roll.lock() else { return };
            (std::mem::take(&mut roll.pending), roll.partial.clone(), std::mem::replace(&mut roll.torn, false), roll.ask.take())
        };
        if torn {
            self.dropped += self.rows.len() as u64;
            self.rows.clear();
            self.bytes = 0;
            self.held = None;
            self.unseen = 0;
            self.feed = 0.0;
        }
        let mut added = 0usize;
        let mut printed_lines = 0usize;
        for printed in lines {
            match printed {
                Printed::Line(line) => {
                    printed_lines += 1;
                    for (k, text) in self.wrap(&line).into_iter().enumerate() {
                        let kind = if k == 0 { RowKind::Start } else { RowKind::More };
                        self.bytes += text.len();
                        self.rows.push_back(Row::new(text, kind));
                        added += 1;
                    }
                }
                Printed::Mark(label) => {
                    self.bytes += label.len();
                    self.rows.push_back(Row::new(label, RowKind::Mark));
                    added += 1;
                }
            }
        }
        while self.rows.len() > self.capacity || (self.bytes > ROLL_BYTES && self.rows.len() > 1) {
            if let Some(gone) = self.rows.pop_front() {
                self.bytes -= gone.text.len();
            }
            self.dropped += 1;
        }
        if self.held.is_some() {
            self.unseen += printed_lines; // lines as the program printed them, not rows of paper
            // Held rows that fell off the top: hold the oldest remaining one instead.
            if let Some(top) = self.held {
                self.held = Some(top.max(self.dropped));
            }
        } else if added > 0 {
            self.feed = (self.feed + added as f32).min(self.visible.get() as f32);
        }
        self.partial = partial;
        match copy {
            Some(Ask::Copy(what)) => self.start_copy(what),
            Some(Ask::Save) => self.save_txt(),
            None => {}
        }
    }

    /// Absolute number of the newest finished row + 1.
    fn end(&self) -> u64 {
        self.dropped + self.rows.len() as u64
    }

    /// Top visible row (absolute) for `n` visible rows.
    fn top(&self, n: usize) -> u64 {
        let live_rows = n.saturating_sub(usize::from(!self.partial.is_empty()));
        match self.held {
            Some(t) => t,
            None => self.end().saturating_sub(live_rows as u64).max(self.dropped),
        }
    }

    /// Scroll by `rows` (negative = back toward older rows). Past the newest row goes live.
    fn scroll(&mut self, rows: i64) {
        let n = self.visible.get().max(1);
        let top = self.top(n) as i64 + rows;
        let live_top = self.end().saturating_sub(n as u64) as i64;
        if top >= live_top {
            self.held = None;
            self.unseen = 0;
        } else {
            self.held = Some(top.max(self.dropped as i64) as u64);
        }
        self.feed = 0.0;
    }

    fn act(&mut self, cmd: &str) {
        match cmd {
            CMD_RESET => self.handle.tear_off(),
            CMD_COPY_ALL => self.start_copy(CopyWhat::All),
            CMD_WRAP => self.wrap = !self.wrap,
            CMD_SAVE => self.save_txt(),
            CMD_BIGGER | CMD_SMALLER => {
                let k = if cmd == CMD_BIGGER { PRINT_STEP } else { 1.0 / PRINT_STEP };
                self.print = (self.print * k).clamp(PRINT_RANGE.0, PRINT_RANGE.1);
            }
            _ => {}
        }
    }

    // roadmap: a rubber band, not a formula. The desk shares spare room in proportion to weight × wanted width, which
    // the printer can't solve for directly (it doesn't see its neighbours), so it steers instead: while attentive and
    // narrower than full width, the weight climbs (up to the desk's 4); once wider than it needs by 8 %, it eases down
    // (never below 1.02, so it stays "urgent": first to keep its room, and bubbles dodge it). In between it holds,
    // which is the dead band that stops it hunting. Not attentive: back to 1 at the same pace.
    fn next_room_weight(&self, dt: f32) -> f32 {
        let w = self.room_weight;
        let rate = 2.5 * dt;
        if self.attention <= 0.0 {
            return if w > 1.0 { (w - rate).max(1.0) } else { 1.0 };
        }
        let need = self.full_w.get();
        if self.laid_w < need * 0.98 {
            (w + rate).min(4.0)
        } else if self.laid_w > need * 1.08 {
            (w - rate).max(1.02)
        } else {
            w.max(1.02)
        }
    }

    fn open_menu(&mut self, at: Vec2) {
        let nodes = vec![
            RadialNode::leaf("Copy", CMD_COPY_ALL).with_glyph(glyph::copy).with_glyph_state(1),
            RadialNode::leaf("Save .txt", CMD_SAVE).with_glyph(glyph::save),
            RadialNode::leaf("Reset", CMD_RESET).with_glyph(glyph::cut),
            RadialNode::branch(
                "Size",
                vec![
                    RadialNode::leaf("Larger", CMD_BIGGER).with_glyph(glyph::zoom).with_glyph_state(0),
                    RadialNode::leaf("Smaller", CMD_SMALLER).with_glyph(glyph::zoom).with_glyph_state(1),
                ],
            )
            .with_glyph(glyph::zoom),
            // Case is the state, as on a gauge's DIGITAL / digital: WRAP = wrapping long rows.
            RadialNode::leaf(if self.wrap { "WRAP" } else { "wrap" }, CMD_WRAP),
        ];
        self.menu_request = Some(RadialRequest { anchor: at, title: self.title.clone(), nodes, target: self.menu.clone() });
    }

    /// Focus-level keys (no arrows: those move the desk's focus).
    fn focus_key(&mut self, key: Key) -> bool {
        let page = self.visible.get().max(2) as i64 - 1;
        match key {
            Key::PageUp => self.scroll(-page),
            Key::PageDown => self.scroll(page),
            Key::Home => self.scroll(i64::MIN / 4),
            Key::End => self.scroll(i64::MAX / 4),
            // Space (and a screen reader's "press") pauses where you are, or plays on from the newest line.
            Key::Space => self.toggle_pause(),
            Key::Enter => {
                self.engaged = true;
                self.attention = ATTENTION_SECS;
            }
            _ => return false,
        }
        true
    }
}

impl Piece for Teleprinter {
    fn describe(&self) -> crate::describe::Description {
        let (last_run, n) = self.copy_text(CopyWhat::LastRun);
        let lines = if n == 1 { "1 line".to_string() } else { format!("{n} lines") };
        let value = match (self.held, self.unseen) {
            (None, _) => lines,
            (Some(_), 0) => format!("{lines}, paused"),
            (Some(_), 1) => format!("{lines}, paused, 1 new line"),
            (Some(_), k) => format!("{lines}, paused, {k} new lines"),
        };
        // Press (Space) pauses or plays on.
        crate::describe::Description::new(crate::describe::Role::Log, self.title.clone())
            .value(value)
            .text(last_run)
            .pageable()
            .clickable()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        // At 1× (the desk scales hints by the reader's text size): Open shows every column, Compact about half.
        let col = self.advance.get() * FONT * self.print;
        let paper = |cols: f32| (cols + 2.0 * MARGIN_CHARS) * col + 20.0;
        match fold {
            Fold::Open => Vec2::new(paper(self.columns as f32).max(300.0), 300.0),
            // Compact is "still useful": the title and about three lines of print, so a short, wide window shows
            // a few lines rather than folding the printer flat while its neighbours take the room.
            Fold::Compact => Vec2::new(paper(self.columns as f32 * 0.5).clamp(200.0, 300.0), 26.0 + 8.0 + 3.0 * FONT * self.print * LEADING + 8.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn wants_keyboard(&self) -> bool {
        self.engaged
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.menu_request.take()
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        let open = matches!(fold, Fold::Open | Fold::Compact);
        match *ev {
            Event::PointerDown(at) => {
                if !rect.contains(at) {
                    // A click elsewhere: no longer reading.
                    self.engaged = false;
                    self.attention = 0.0;
                    return Touch::NONE;
                }
                self.attention = ATTENTION_SECS;
                if !open {
                    return Touch::UNFOLD;
                }
                self.engaged = true;
                let star = Self::star_at(rect);
                if (at.x - star.x).hypot(at.y - star.y) <= 13.0 {
                    self.open_menu(at);
                    return Touch::CONSUMED;
                }
                if self.pause_at.get().contains(at) {
                    self.toggle_pause();
                    return Touch::CONSUMED;
                }
                Touch::CHANGED
            }
            Event::Scroll(at, dy) if open && rect.contains(at) => {
                // Wheel up rolls the paper back to older rows. Reading keeps the attention fresh.
                if self.attention > 0.0 {
                    self.attention = ATTENTION_SECS;
                }
                self.scroll(if dy > 0.0 { -3 } else { 3 });
                Touch::CHANGED
            }
            Event::Key(key) if self.engaged && open => {
                if self.attention > 0.0 {
                    self.attention = ATTENTION_SECS;
                }
                match key {
                    Key::Up => self.scroll(-1),
                    Key::Down => self.scroll(1),
                    Key::Escape => {
                        self.engaged = false;
                        self.attention = 0.0;
                    }
                    other => {
                        if !self.focus_key(other) {
                            return Touch::NONE;
                        }
                    }
                }
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    fn key(&mut self, key: Key, _rect: Rect, fold: Fold) -> Touch {
        if !matches!(fold, Fold::Open | Fold::Compact) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        if self.focus_key(key) { Touch::CHANGED } else { Touch::NONE }
    }

    fn step(&mut self, dt: f32) {
        while let Some(cmd) = self.menu.take() {
            self.act(&cmd);
        }
        self.take_printed();
        if let Some((ticket, n)) = self.copying {
            if let Some(outcome) = ticket.outcome() {
                self.copying = None;
                let lines = if n == 1 { "1 line".to_string() } else { format!("{n} lines") };
                self.stamp = Some(match outcome {
                    Copied::Clipboard => (format!("Copied {lines}"), 3.0),
                    Copied::File(path) => {
                        self.handle.println(&format!("(no clipboard: {lines} saved to {})", path.display()));
                        ("Saved to a file".into(), 5.0)
                    }
                    Copied::Failed(why) => (format!("Couldn't copy: {why}"), 6.0),
                });
            }
        }
        if let Some((_, left)) = &mut self.stamp {
            *left -= dt.max(0.0);
            if *left <= 0.0 {
                self.stamp = None;
            }
        }
        if self.feed > 0.0 {
            self.feed *= (-FEED_RATE * dt.max(0.0)).exp();
            if self.feed < 0.02 {
                self.feed = 0.0;
            }
        }
        self.attention = (self.attention - dt.max(0.0)).max(0.0);
        self.room_weight = self.next_room_weight(dt.max(0.0));
        let slide = self.ticker_slide.get();
        if slide > 0.0 {
            let left = if crate::motion::reduce_motion() { 0.0 } else { slide * (-6.0 * dt.max(0.0)).exp() };
            self.ticker_slide.set(if left < 0.05 { 0.0 } else { left });
        }
    }

    fn layout_weight(&self) -> f32 {
        self.room_weight
    }

    fn on_layout(&mut self, rect: Rect, _fold: Fold) {
        self.laid_w = rect.w;
    }

    fn next_frame_in(&self) -> f32 {
        // The feed slide is a cheat like a page turn: a few in-between frames are enough, not the display's full rate.
        let feed = if self.feed > 0.0 { crate::pages::FLIP_FRAME } else { f32::INFINITY };
        // A stamp needs one more frame when it runs out, to disappear.
        let stamp = self.stamp.as_ref().map_or(f32::INFINITY, |(_, left)| left.max(0.0));
        // While the weight is still stretching (or relaxing), frames; then one when the attention runs out.
        let settling = if (self.next_room_weight(SETTLE_PROBE) - self.room_weight).abs() > 1e-3 { 0.0 } else { f32::INFINITY };
        let attention = if self.attention > 0.0 { self.attention } else { f32::INFINITY };
        let ticker = if self.ticker_slide.get() > 0.0 { crate::pages::FLIP_FRAME } else { f32::INFINITY };
        feed.min(stamp).min(settling).min(attention).min(ticker)
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        match fold {
            Fold::Pip => c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), PAPER),
            Fold::Spine => self.draw_ticker(c, rect),
            Fold::Open | Fold::Compact => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                if self.engaged {
                    c.stroke_rounded_rect(rect.inset(1.5, 1.5), theme.radius, 2.4, theme.accent);
                }
                // The header grows with the title's line (18 px at 1×, so 26 px to the paper as before).
                let head = c.measure_text(FontRole::Ui, "Mg", TEXT_LARGE).y.max(18.0);
                let title_y = rect.y + 6.0 + head * 0.5;
                let status_w = self.draw_status(c, Vec2::new(rect.right() - 30.0, title_y), head, theme);
                let title = fit_width(c, FontRole::Ui, &self.title, TEXT_LARGE, rect.w - 54.0 - status_w);
                c.text(FontRole::Ui, &title, Vec2::new(rect.x + 12.0, title_y), TEXT_LARGE, theme.accent, Align::Left);
                menu_star(c, Self::star_at(rect), theme.ink);
                self.draw_paper(c, rect, head + 8.0);
            }
        }
    }
}

impl Teleprinter {
    /// The header's right end, finishing at `right`: a copy stamp while one shows; otherwise ▶ (live: click to pause
    /// where you are) or ⏸ and the count of lines printed since (paused: click to play on). The glyph shows the
    /// state, like a lamp, and is the button too. Returns its width, for the title to keep clear of.
    fn draw_status(&self, c: &mut dyn Canvas, right: Vec2, head: f32, theme: &Theme) -> f32 {
        if let Some((stamp, _)) = &self.stamp {
            self.pause_at.set(Rect::new(0.0, 0.0, 0.0, 0.0));
            c.text(FontRole::Mono, stamp, right, TEXT_SMALL, theme.ink_muted, Align::Right);
            return c.measure_text(FontRole::Mono, stamp, TEXT_SMALL).x;
        }
        let paused = self.held.is_some();
        let count = if paused && self.unseen > 0 { self.unseen.to_string() } else { String::new() };
        let count_w = if count.is_empty() { 0.0 } else { c.measure_text(FontRole::Mono, &count, TEXT_SMALL).x + 4.0 };
        if !count.is_empty() {
            c.text(FontRole::Mono, &count, right, TEXT_SMALL, theme.accent, Align::Right);
        }
        let side = (head * 0.9).max(14.0); // about the title's cap height, so it reads as part of the header
        let glyph_box = Rect::new(right.x - count_w - side, right.y - side * 0.5, side, side);
        let ctx = crate::glyph::GlyphCtx {
            rect: glyph_box,
            state: usize::from(paused),
            states: 2,
            smooth: 0.0,
            t: 0.0,
            flash: 0.0,
            theme,
            accent: theme.accent,
        };
        if paused { glyph::pause(c, &ctx) } else { glyph::play(c, &ctx) }
        // A forgiving target: the glyph and its count, padded.
        self.pause_at.set(Rect::new(glyph_box.x - 4.0, glyph_box.y - 4.0, side + count_w + 8.0, side + 8.0));
        side + count_w
    }

    // roadmap: the paper at the reader's print size. Its natural width is `columns` characters plus the tractor
    // margins; narrower cards get a paper as wide as the card, and `vis` (the columns that fit) falls below `columns`.
    // Each stored row (already cut at `columns`) then takes `sub` display lines: 1, or with Wrap on, ceil(len / vis).
    // Live, rows are gathered backwards from the newest until the paper is full; held, forwards from the held row.
    // Bands and holes follow stored rows, so a wrapped row keeps one band (it is one row of paper). Rows longer than
    // `vis`, unwrapped, fade out at the text edge: strips of the row's own background colour at rising alpha.
    //
    // Turned: on a card so narrow that hardly anything fits upright (< 16 columns) but tall enough to show at least
    // three times as much of each line on its side, the paper turns a quarter clockwise (reads top to bottom, like
    // the spines; newer lines to the left). Everything is laid out in paper coordinates (x along a line, y down the
    // paper) and sent through `Sheet`, which is a plain offset upright and a quarter turn otherwise. A quarter turn
    // keeps rectangles rectangles, so clipping still works on screen; rows are recorded once and replayed turned.
    fn draw_paper(&self, c: &mut dyn Canvas, rect: Rect, top: f32) {
        let font = FONT * self.print;
        let char_w = c.measure_text(FontRole::Mono, "M", font).x.max(1.0);
        self.advance.set(char_w / (font * c.text_scale()).max(0.01));
        let row_h = c.measure_text(FontRole::Mono, "Mg", font).y.max(font) * LEADING;
        let natural_w = char_w * (self.columns as f32 + 2.0 * MARGIN_CHARS);
        self.full_w.set(natural_w + 20.0);
        let room = Rect::new(rect.x + 10.0, rect.y + top, (rect.w - 20.0).max(10.0), (rect.h - top - 8.0).max(10.0));
        // Tractor margins: three characters on full paper, narrowing on a cramped card so words keep the room.
        let margin_for = |len: f32| (MARGIN_CHARS * char_w).min(len * 0.09).max(char_w);
        let fits = |len: f32| (((len - 2.0 * margin_for(len)) / char_w).floor().max(0.0) as usize).min(self.columns);
        let upright_len = natural_w.min(room.w);
        let turned_len = natural_w.min(room.h);
        let turned = fits(upright_len) < 16 && fits(turned_len) >= 3 * fits(upright_len).max(1) && room.w >= 2.0 * row_h;
        self.turned.set(turned);
        let (paper_len, cross) = if turned { (turned_len, room.w) } else { (upright_len, room.h) };
        let sheet = Sheet {
            screen: if turned {
                Rect::new(room.x, room.y + (room.h - paper_len) * 0.5, room.w, paper_len)
            } else {
                Rect::new(room.x + (room.w - paper_len) * 0.5, room.y, paper_len, room.h)
            },
            turned,
        };
        // From here on: paper coordinates.
        let paper = Rect::new(0.0, 0.0, paper_len, cross);
        let margin = margin_for(paper_len);
        let text_area = Rect::new(margin, 0.0, (paper_len - 2.0 * margin).max(char_w), cross);
        let vis = ((text_area.w / char_w).floor() as usize).clamp(4, self.columns);
        let sub = |row: &Row| if self.wrap && row.kind != RowKind::Mark { row.len.div_ceil(vis).max(1) } else { 1 };
        let fit = ((paper.h / row_h).floor() as usize).max(1);

        // Which stored rows show, and how many display lines they take.
        let partial_shown = self.held.is_none() && !self.partial.is_empty();
        let room_lines = fit.saturating_sub(usize::from(partial_shown)).max(1);
        let mut shown: Vec<(u64, usize)> = Vec::new();
        let mut used = 0usize;
        match self.held {
            Some(top) => {
                for abs in top.max(self.dropped)..self.end() {
                    let h = sub(&self.rows[(abs - self.dropped) as usize]);
                    if used + h > fit && !shown.is_empty() {
                        break;
                    }
                    shown.push((abs, h));
                    used += h;
                }
            }
            None => {
                for abs in (self.dropped..self.end()).rev() {
                    let h = sub(&self.rows[(abs - self.dropped) as usize]);
                    if used + h > room_lines && !shown.is_empty() {
                        break;
                    }
                    shown.push((abs, h));
                    used += h;
                }
                shown.reverse();
            }
        }
        self.visible.set(shown.len().max(1));
        let lines = used + usize::from(partial_shown);
        let base_y = if self.held.is_none() { paper.bottom() - lines as f32 * row_h } else { 0.0 } + self.feed * row_h;

        c.fill_rect(sheet.rect(paper), PAPER);
        c.push_clip(sheet.rect(paper));
        // Bands and holes: one per stored row; rows above the first shown (the feed slide uncovers them) as 1 line.
        let band = |c: &mut dyn Canvas, abs: u64, y: f32, h: usize| {
            if (abs / 3).is_multiple_of(2) {
                c.fill_rect(sheet.rect(Rect::new(margin, y, paper.w - 2.0 * margin, h as f32 * row_h)), GREENBAR);
            }
            if abs % 3 == 1 {
                let r = (row_h * 0.22).clamp(1.5, 5.0).min(margin * 0.3); // holes shrink with a narrow margin
                c.fill_circle(sheet.pt(Vec2::new(margin * 0.5, y + row_h * 0.5)), r, HOLE);
                c.fill_circle(sheet.pt(Vec2::new(paper.right() - margin * 0.5, y + row_h * 0.5)), r, HOLE);
            }
        };
        let first = shown.first().map_or(self.end(), |&(a, _)| a);
        let mut y = base_y;
        for k in 1..=(self.feed.ceil() as u64 + 3) {
            if let Some(abs) = first.checked_sub(k) {
                band(c, abs, base_y - k as f32 * row_h, 1);
            }
        }
        let mut tops = Vec::with_capacity(shown.len());
        for &(abs, h) in &shown {
            band(c, abs, y, h);
            tops.push(y);
            y += h as f32 * row_h;
        }
        let partial_y = y;
        let mut below = shown.last().map_or(self.end(), |&(a, _)| a + 1) + u64::from(partial_shown);
        y += if partial_shown { row_h } else { 0.0 };
        while y < paper.bottom() {
            band(c, below, y, 1);
            below += 1;
            y += row_h;
        }
        c.pop_clip();

        // Text, clipped to the space between the tractor margins. Each stored row is recorded once (at the paper
        // origin) and replayed where it goes, upright or turned.
        c.push_clip(sheet.rect(text_area));
        let key = (font * c.text_scale() * 64.0).round() as u32
            ^ (self.columns as u32).rotate_left(20)
            ^ if self.wrap { (vis as u32).rotate_left(9) | 1 } else { 0 };
        let mut cache = self.snaps.borrow_mut();
        if cache.key != key {
            cache.key = key;
            cache.rows.clear();
        }
        let width = text_area.w;
        let origin = Vec2::new(0.0, 0.0);
        let place = |c: &mut dyn Canvas, snap: &Snapshot, at: Vec2| {
            c.replay(snap, &|p| sheet.pt(Vec2::new(p.x + at.x, p.y + at.y)));
        };
        // A canvas that can't record gets the rows drawn directly, upright (it can't turn them).
        let can_record = c.mark().is_some();
        for (&(abs, _), &top_y) in shown.iter().zip(&tops) {
            let at = Vec2::new(text_area.x, top_y);
            if !can_record {
                let row = &self.rows[(abs - self.dropped) as usize];
                self.draw_row(c, row, sheet.pt(at), width, vis, char_w, row_h, font);
                continue;
            }
            let snap = match cache.rows.iter().position(|(a, _)| *a == abs) {
                Some(i) => cache.rows.remove(i).1,
                None => {
                    let row = &self.rows[(abs - self.dropped) as usize];
                    match capture(c, origin, |c| self.draw_row(c, row, origin, width, vis, char_w, row_h, font)) {
                        Some(snap) => snap,
                        None => continue,
                    }
                }
            };
            place(c, &snap, at);
            cache.rows.push((abs, snap));
        }
        while cache.rows.len() > KEEP_ROWS {
            cache.rows.remove(0);
        }
        drop(cache);
        if partial_shown {
            // The line being typed: not cached, it changes as characters arrive. Its newest characters show.
            let text: String = self.partial.chars().rev().take(vis).collect::<Vec<_>>().into_iter().rev().collect();
            let line = |c: &mut dyn Canvas| {
                c.text(FontRole::Mono, &text, Vec2::new(0.0, row_h * 0.5), font, INK, Align::Left);
            };
            if let Some(snap) = capture(c, origin, line) {
                place(c, &snap, Vec2::new(text_area.x, partial_y));
            }
        }
        // Rows that run past the edge fade out (only those: rows that fit stay crisp).
        if !self.wrap {
            let fade_w = (2.5 * char_w).min(text_area.w * 0.3);
            for (&(abs, _), &top_y) in shown.iter().zip(&tops) {
                let row = &self.rows[(abs - self.dropped) as usize];
                if row.kind == RowKind::Mark || row.len <= vis {
                    continue;
                }
                let bg = if (abs / 3).is_multiple_of(2) { over(PAPER, GREENBAR) } else { PAPER };
                fade_edge(c, Rect::new(text_area.right() - fade_w, top_y, fade_w, row_h), bg, &sheet);
            }
        }
        c.pop_clip();
    }

    /// One stored row: a run's tear-line, or text (with Wrap on, cut into `vis`-column display lines).
    #[allow(clippy::too_many_arguments)]
    fn draw_row(&self, c: &mut dyn Canvas, row: &Row, at: Vec2, width: f32, vis: usize, char_w: f32, row_h: f32, font: f32) {
        let mid = Vec2::new(at.x, at.y + row_h * 0.5);
        if row.kind == RowKind::Mark {
            // A dashed tear-line with the run's label set into it.
            let dash = char_w.max(2.0);
            let mut x = at.x;
            while x < at.x + width {
                let x1 = (x + dash).min(at.x + width);
                c.stroke_line(Vec2::new(x, mid.y), Vec2::new(x1, mid.y), 0.9, MARK_INK);
                x += dash * 2.0;
            }
            let label: String = row.text.chars().take(vis.saturating_sub(4)).collect();
            let size = font * 0.92;
            let lw = c.measure_text(FontRole::Mono, &label, size).x;
            let pad = dash.max(4.0);
            c.fill_rect(Rect::new(at.x + 2.0 * dash - pad, at.y, lw + 2.0 * pad, row_h), PAPER);
            c.text(FontRole::Mono, &label, Vec2::new(at.x + 2.0 * dash, mid.y), size, MARK_INK, Align::Left);
        } else if self.wrap && row.len > vis {
            let chars: Vec<char> = row.text.chars().collect();
            for (k, piece) in chars.chunks(vis).enumerate() {
                let line: String = piece.iter().collect();
                c.text(FontRole::Mono, &line, Vec2::new(mid.x, mid.y + k as f32 * row_h), font, INK, Align::Left);
            }
        } else {
            c.text(FontRole::Mono, &row.text, mid, font, INK, Align::Left);
        }
    }

    // roadmap: ticker tape. The newest text (last few lines, joined by " · ") is drawn once, flat, as a snapshot,
    // then replayed along the spine: a quarter turn clockwise on a tall spine (reads top to bottom, like a book
    // spine), flat on a wide one. Its end sits at the spine's far end, so newer text pushes older text along; when
    // new rows arrive, the text starts that many characters further on and slides home (`ticker_slide`, eased in
    // `step`; reduced motion jumps). Clipped to the paper strip.
    fn draw_ticker(&self, c: &mut dyn Canvas, rect: Rect) {
        let tall = rect.h >= rect.w;
        let strip = if tall { rect.inset(rect.w * 0.16, 3.0) } else { rect.inset(3.0, rect.h * 0.16) };
        c.fill_rounded_rect(strip, 2.0, PAPER);
        c.fill_rect(
            if tall { Rect::new(strip.x, strip.y, strip.w * 0.22, strip.h) } else { Rect::new(strip.x, strip.y, strip.w, strip.h * 0.22) },
            GREENBAR,
        );
        // The newest few lines, newest last.
        let mut words: Vec<&str> = self.rows.iter().rev().filter(|r| !r.text.trim().is_empty()).take(4).map(|r| r.text.trim()).collect();
        words.reverse();
        let mut text = words.join("  ·  ");
        if !self.partial.trim().is_empty() {
            text = format!("{text}  ·  {}", self.partial.trim());
        }
        if text.is_empty() {
            return;
        }
        let end = self.end();
        let seen = self.ticker_seen.get();
        if end > seen {
            if seen > 0 {
                let added: usize = self.rows.iter().rev().take((end - seen) as usize).map(|r| r.len + 5).sum();
                self.ticker_slide.set((self.ticker_slide.get() + added as f32).min(60.0));
            }
            self.ticker_seen.set(end);
        }
        let across = if tall { strip.w } else { strip.h };
        let size = (across * 0.62).clamp(6.0, 13.0) / c.text_scale().max(0.01); // fits the strip whatever the reader's size
        let probe = c.measure_text(FontRole::Mono, &text, size);
        let char_w = probe.x / text.chars().count().max(1) as f32;
        let key = probe.x.to_bits() as u64 ^ (text.len() as u64).rotate_left(32) ^ text.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
        let mut cache = self.ticker.borrow_mut();
        if cache.as_ref().is_none_or(|(k, _, _)| *k != key) {
            *cache = capture(c, Vec2::new(0.0, 0.0), |c| {
                c.text(FontRole::Mono, &text, Vec2::new(0.0, 0.0), size, INK, Align::Left);
            })
            .map(|snap| (key, snap, probe.x));
        }
        if let Some((_, snap, w)) = cache.as_ref() {
            let shift = self.ticker_slide.get() * char_w;
            c.push_clip(strip);
            if tall {
                let (cx, start) = (strip.center().x + across * 0.08, strip.bottom() - 4.0 - w + shift);
                c.replay(snap, &|p| Vec2::new(cx - p.y, start + p.x));
            } else {
                let (cy, start) = (strip.center().y + across * 0.08, strip.right() - 4.0 - w + shift);
                c.replay(snap, &|p| Vec2::new(start + p.x, cy + p.y));
            }
            c.pop_clip();
        }
    }
}

/// `top` drawn over `under` (straight alpha): the colour a translucent band makes on paper.
fn over(under: [f32; 4], top: [f32; 4]) -> [f32; 4] {
    let a = top[3];
    [under[0] * (1.0 - a) + top[0] * a, under[1] * (1.0 - a) + top[1] * a, under[2] * (1.0 - a) + top[2] * a, 1.0]
}

/// Fade whatever is in `r` (paper coordinates) into `bg`, along the line (clear) to its end (solid), in thin strips.
fn fade_edge(c: &mut dyn Canvas, r: Rect, bg: [f32; 4], sheet: &Sheet) {
    const STRIPS: usize = 10;
    let w = r.w / STRIPS as f32;
    for i in 0..STRIPS {
        let a = (i as f32 + 1.0) / STRIPS as f32;
        c.fill_rect(sheet.rect(Rect::new(r.x + i as f32 * w, r.y, w + 0.5, r.h)), [bg[0], bg[1], bg[2], a * a.sqrt()]);
    }
}

/// Where the paper is on screen, and whether it's turned a quarter clockwise. Paper coordinates: x along a printed
/// line, y down the paper, origin at the paper's top-left corner (upright) / top-right corner (turned).
struct Sheet {
    screen: Rect,
    turned: bool,
}

impl Sheet {
    fn pt(&self, p: Vec2) -> Vec2 {
        if self.turned {
            Vec2::new(self.screen.right() - p.y, self.screen.y + p.x)
        } else {
            Vec2::new(self.screen.x + p.x, self.screen.y + p.y)
        }
    }

    fn rect(&self, r: Rect) -> Rect {
        if self.turned {
            Rect::new(self.screen.right() - (r.y + r.h), self.screen.y + r.x, r.h, r.w)
        } else {
            Rect::new(self.screen.x + r.x, self.screen.y + r.y, r.w, r.h)
        }
    }
}

/// A title made safe for a file name: letters, digits, `-` and `_` kept, everything else a `_`.
fn file_safe(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.trim_matches('_').is_empty() { "printout".into() } else { s }
}

// roadmap: seconds since 1970 (UTC) -> civil date by Howard Hinnant's days-from-civil inverse: shift the epoch to
// 0000-03-01 so leap days fall at the end of each 400-year era, split into era / day-of-era / year-of-era, then
// month from a 153-day five-month cycle. Exact for every date after 1970; no time-zone data, so UTC.
fn utc_stamp(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Desk;
    use std::fmt::Write as _;

    fn frames(desk: &mut Desk, vp: Vec2, n: usize) {
        for _ in 0..n {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    /// A desk with one printer and a pretend clipboard that keeps what it's given.
    fn desk_with_clipboard() -> (Desk, PrinterHandle, std::rc::Rc<RefCell<Vec<String>>>) {
        let mut desk = Desk::new();
        let printer = Teleprinter::new("Log").with_columns(20);
        let out = printer.handle();
        desk.add(printer);
        let board = std::rc::Rc::new(RefCell::new(Vec::new()));
        let keep = board.clone();
        desk.set_clipboard(move |t: &str| {
            keep.borrow_mut().push(t.to_string());
            Ok(())
        });
        (desk, out, board)
    }

    #[test]
    fn copy_run_takes_the_last_mark_on_and_keeps_long_lines_whole() {
        let (mut desk, mut out, board) = desk_with_clipboard();
        let vp = Vec2::new(500.0, 400.0);
        writeln!(out, "old news").unwrap();
        out.mark("$ cargo build");
        let long = "error[E0308]: mismatched types, expected u32 found f32";
        writeln!(out, "{long}").unwrap();
        writeln!(out, "  --> src/main.rs:3:5").unwrap();
        frames(&mut desk, vp, 3);
        out.copy_last_run();
        frames(&mut desk, vp, 3);
        assert_eq!(
            board.borrow().last().map(String::as_str),
            Some(format!("$ cargo build\n{long}\n  --> src/main.rs:3:5\n").as_str()),
            "from the mark, the 55-character line unbroken though the paper is 20 wide"
        );
        out.copy_all();
        frames(&mut desk, vp, 3);
        assert!(board.borrow().last().unwrap().starts_with("old news\n$ cargo build\n"));
    }

    #[test]
    fn utc_stamps_are_calendar_dates() {
        let at = |s: u64| utc_stamp(std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
        assert_eq!(at(0), "1970-01-01-000000");
        assert_eq!(at(951_782_400), "2000-02-29-000000", "a leap day in a 400-year leap century");
        assert_eq!(at(1_797_521_532), "2026-12-17-153212", "checked against Python's datetime");
    }

    #[test]
    fn save_txt_writes_the_paper_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("paperpulp_save_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut printer = Teleprinter::new("cargo: build/log").with_save_dir(&dir).with_columns(20);
        let mut out = printer.handle();
        out.mark("$ cargo build");
        writeln!(out, "a line long enough to wrap twice on twenty columns").unwrap();
        printer.step(0.016);
        out.save_txt();
        printer.step(0.016);
        out.save_txt();
        printer.step(0.016);
        let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(files.len(), 2, "the second save took a -2 name: {files:?}");
        let first_file = files.iter().find(|p| !p.to_string_lossy().ends_with("-2.txt")).unwrap();
        let name = first_file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("cargo__build_log-") && name.ends_with(".txt"), "{name}");
        let first = std::fs::read_to_string(first_file).unwrap();
        assert_eq!(first, "$ cargo build\na line long enough to wrap twice on twenty columns\n");
        assert_eq!(printer.stamp.as_ref().map(|(s, _)| s.as_str()), Some("Saved 3 lines"), "second save includes the first's note");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_title_strip_stamps_the_copy_and_then_forgets() {
        let mut printer = Teleprinter::new("Log");
        let mut out = printer.handle();
        writeln!(out, "one").unwrap();
        writeln!(out, "two").unwrap();
        printer.step(0.016);
        printer.act(CMD_COPY_ALL);
        let mut sink: Option<crate::clipboard::ClipboardSink> = Some(Box::new(|_: &str| Ok(())));
        crate::clipboard::deliver(&mut sink);
        printer.step(0.016);
        assert_eq!(printer.stamp.as_ref().map(|(s, _)| s.as_str()), Some("Copied 2 lines"));
        assert!(printer.next_frame_in() <= 3.0, "asks for a frame when the stamp runs out");
        printer.step(3.1);
        assert!(printer.stamp.is_none());
        assert_eq!(printer.next_frame_in(), f32::INFINITY, "then sleeps");
    }

    #[test]
    fn without_a_clipboard_the_copy_lands_in_a_file_and_the_paper_says_where() {
        let mut printer = Teleprinter::new("Log");
        let mut out = printer.handle();
        writeln!(out, "warning: unused variable").unwrap();
        printer.step(0.016);
        printer.start_copy(CopyWhat::All);
        let mut sink = None;
        crate::clipboard::deliver(&mut sink);
        printer.step(0.016);
        printer.step(0.016);
        assert_eq!(printer.stamp.as_ref().map(|(s, _)| s.as_str()), Some("Saved to a file"));
        let said = printer.rows.back().map(|r| r.text.clone()).unwrap_or_default();
        assert!(said.starts_with("(no clipboard: 1 line saved to"), "{said}");
    }

    #[test]
    fn writeln_from_another_thread_prints_and_wakes_the_desk() {
        let mut desk = Desk::new();
        let tp = Teleprinter::new("Log").with_waker(desk.waker());
        let out = tp.handle();
        desk.add(tp);
        let vp = Vec2::new(600.0, 320.0);
        frames(&mut desk, vp, 2);
        desk.waker().clear();
        let worker = std::thread::spawn(move || {
            let mut out = out;
            for i in 0..5 {
                writeln!(out, "boiler #2: {} psi", 110 + i).unwrap();
            }
        });
        worker.join().unwrap();
        assert!(desk.waker().is_pending(), "a sleeping desk was woken");
        let before = desk.frame(vp, 0.016, &[]).vertices.len();
        frames(&mut desk, vp, 30);
        let after = desk.frame(vp, 0.016, &[]).vertices.len();
        assert!(after >= before && after > 500, "five lines of text on the paper");
    }

    #[test]
    fn long_lines_wrap_at_the_paper_width() {
        let tp = Teleprinter::new("Log").with_columns(80);
        assert_eq!(tp.wrap(&"x".repeat(200)).len(), 3);
        assert_eq!(tp.wrap("").len(), 1, "an empty line is still a row");
    }

    #[test]
    fn holding_keeps_the_view_still_and_end_goes_live() {
        let mut tp = Teleprinter::new("Log");
        let out = tp.handle();
        for i in 0..100 {
            out.println(&format!("line {i}"));
        }
        tp.take_printed();
        tp.visible.set(10);
        assert!(tp.is_live());
        tp.scroll(-20);
        let held = tp.held;
        assert!(held.is_some());
        for i in 0..5 {
            out.println(&format!("more {i}"));
        }
        tp.take_printed();
        assert_eq!(tp.held, held, "new lines don't move a held view");
        assert_eq!(tp.unseen, 5);
        assert!(tp.focus_key(Key::End));
        assert!(tp.is_live());
        assert_eq!(tp.unseen, 0);
    }

    #[test]
    fn tear_off_clears_and_capacity_drops_the_oldest() {
        let mut tp = Teleprinter::new("Log").with_capacity(50);
        let out = tp.handle();
        for i in 0..120 {
            out.println(&format!("{i}"));
        }
        tp.take_printed();
        assert_eq!(tp.row_count(), 50);
        assert_eq!(tp.rows.front().map(|r| r.text.as_str()), Some("70"));
        out.tear_off();
        tp.take_printed();
        assert_eq!(tp.row_count(), 0);
    }

    #[test]
    fn a_still_printout_replays_rows_instead_of_laying_them_out() {
        let mut desk = Desk::new();
        let tp = Teleprinter::new("Log");
        let out = tp.handle();
        desk.add(tp);
        for i in 0..40 {
            out.println(&format!("reading {i}: all quiet"));
        }
        let vp = Vec2::new(700.0, 360.0);
        frames(&mut desk, vp, 40); // let the feed settle
        let counts: Vec<usize> = (0..10).map(|_| desk.frame(vp, 0.016, &[]).vertices.len()).collect();
        assert!(counts.windows(2).all(|w| w[0] == w[1]), "steady: {counts:?}");
        assert!(desk.next_frame_in().is_infinite(), "and asleep");
    }

    #[test]
    fn a_click_asks_for_room_until_a_click_elsewhere() {
        let mut desk = Desk::new().with_layout(crate::desk::LayoutStyle::Shelf);
        let printer = desk.add(Teleprinter::new("Log"));
        let other = desk.add(crate::widgets::notebook::Notebook::new("Notes", "Some notes."));
        let vp = Vec2::new(900.0, 400.0); // too narrow for 80 columns and a notebook both
        frames(&mut desk, vp, 60);
        let before = desk.main.placements()[printer].rect;
        let mid = before.center();
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(mid)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(mid)]);
        frames(&mut desk, vp, 180);
        let reading = desk.main.placements()[printer].rect;
        assert!(reading.w > before.w + 40.0, "grew toward 80 columns: {before:?} -> {reading:?}");
        assert!(desk.main.urgent_rects().contains(&reading), "bubbles dodge it while it's being read");
        let away = desk.main.placements()[other].rect.center();
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(away)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(away)]);
        frames(&mut desk, vp, 180);
        let after = desk.main.placements()[printer].rect;
        assert!((after.w - before.w).abs() < 20.0, "gave the room back: {before:?} vs {after:?}");
    }

    #[test]
    fn the_paper_keeps_a_megabyte_and_reset_clears_it() {
        let mut tp = Teleprinter::new("Log");
        let out = tp.handle();
        let line = "x".repeat(79);
        for _ in 0..20_000 {
            out.println(&line); // 1.6 MB printed
        }
        tp.take_printed();
        assert!(tp.bytes <= ROLL_BYTES && tp.bytes > ROLL_BYTES - 200, "about 1 MiB kept: {}", tp.bytes);
        assert_eq!(tp.bytes, tp.rows.iter().map(|r| r.text.len()).sum::<usize>());
        tp.act(CMD_RESET);
        tp.take_printed();
        assert_eq!((tp.rows.len(), tp.bytes), (0, 0), "a clean sheet");
    }

    #[test]
    fn the_menu_is_copy_save_reset_live_size_wrap() {
        let mut tp = Teleprinter::new("Log");
        tp.open_menu(Vec2::new(0.0, 0.0));
        let labels: Vec<String> = tp.menu_request.take().unwrap().nodes.iter().map(|n| n.label.clone()).collect();
        assert_eq!(labels, ["Copy", "Save .txt", "Reset", "Size", "wrap"]);
        tp.act(CMD_WRAP);
        tp.open_menu(Vec2::new(0.0, 0.0));
        assert_eq!(tp.menu_request.take().unwrap().nodes[4].label, "WRAP", "case shows it's on");
    }

    #[test]
    fn a_narrow_tall_card_turns_its_paper_and_a_roomy_one_does_not() {
        let mut tp = Teleprinter::new("Log");
        tp.handle().println("07:10 boiler #2 110.0 psi, pump on, all quiet");
        tp.take_printed();
        let mut text = crate::text::TextEngine::new();
        let theme = Theme::default();
        for (card, want) in [(Rect::new(0.0, 0.0, 140.0, 480.0), true), (Rect::new(0.0, 0.0, 300.0, 580.0), false), (Rect::new(0.0, 0.0, 880.0, 380.0), false)] {
            let mut c = crate::canvas::MeshCanvas::with_text_scale(Vec2::new(1000.0, 1000.0), &mut text, 1.0);
            tp.draw(&mut c, card, Fold::Compact, &theme);
            assert_eq!(tp.turned.get(), want, "card {card:?}");
        }
    }

    #[test]
    fn space_pauses_and_plays_and_counts_printed_lines_not_rows() {
        let mut tp = Teleprinter::new("Log");
        let out = tp.handle();
        out.println("first");
        tp.take_printed();
        assert!(tp.focus_key(Key::Space));
        assert!(!tp.is_live(), "paused where it was");
        out.println(&"x".repeat(200)); // three rows of paper, one printed line
        out.println("short");
        tp.take_printed();
        assert_eq!(tp.unseen, 2, "two lines arrived");
        assert!(tp.describe().value.unwrap_or_default().contains("paused, 2 new lines"));
        assert!(tp.focus_key(Key::Space));
        assert!(tp.is_live() && tp.unseen == 0, "plays on from the newest");
    }
}
