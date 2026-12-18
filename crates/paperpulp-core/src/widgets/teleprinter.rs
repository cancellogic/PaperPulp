//! `Teleprinter`: a continuous roll of greenbar paper that any thread can print to, `writeln!`-style.
//!
//! Function roadmap
//! ----------------
//! *Writing.* `PrinterHandle` is a cloneable, thread-safe `Arc<Mutex<..>>` that implements `std::fmt::Write`, so
//! `writeln!(out, "...")` works from any thread. Text collects in a partial line; every newline moves a finished line
//! to a pending queue, and each write wakes a sleeping desk (once per frame, however many writes).
//!
//! *Paper.* Fixed paper, like the book: `columns` monospace characters wide (80 by default), so wrapping is a count of
//! characters, never a measurement. The roll is drawn scaled to the card's width; its height shows as many rows as
//! fit. The piece drains the queue each step, wraps lines into rows, and keeps at most `capacity` rows (older ones
//! fall off the top, counted in `dropped` so each row keeps a stable absolute number).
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
//! *Star menu.* Copy run, Copy all, Save txt, Tear off (clear the paper), Live, Text +, Text -.
//!
//! *Runs and copying.* `PrinterHandle::mark(label)` starts a run: a tear-line across the paper with the label on it.
//! Each row remembers whether it starts a printed line or continues a wrapped one, so copied text has the line
//! breaks it was printed with, not the paper's. "Copy run" takes the last mark to the end (the label first), "Copy
//! all" everything still on the paper; either goes through `clipboard::copy`, and the title strip stamps the outcome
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

// Linear light: white paper, pale green bars, punched holes, dark ink.
const PAPER: [f32; 4] = [0.94, 0.95, 0.93, 1.0];
const GREENBAR: [f32; 4] = [0.62, 0.82, 0.62, 0.45];
const HOLE: [f32; 4] = [0.05, 0.05, 0.06, 1.0];
const INK: [f32; 4] = [0.05, 0.06, 0.07, 1.0];
/// Run marks: a faded carbon blue.
const MARK_INK: [f32; 4] = [0.05, 0.12, 0.35, 1.0];

const FONT: f32 = 9.5;
/// Row pitch as a multiple of the font's line height.
const LEADING: f32 = 1.25;
/// Tractor-feed margin either side, as a multiple of one character width.
const MARGIN_CHARS: f32 = 3.0;
/// Rows kept.
const DEFAULT_CAPACITY: usize = 4000;
/// Feed animation: per-second decay of the remaining slide.
const FEED_RATE: f32 = 14.0;
/// Row snapshots kept.
const KEEP_ROWS: usize = 160;
const PRINT_STEP: f32 = 1.15;
const PRINT_RANGE: (f32, f32) = (0.7, 2.3);

const CMD_TEAR: &str = "printer.tear";
const CMD_COPY_RUN: &str = "printer.copy_run";
const CMD_COPY_ALL: &str = "printer.copy_all";
const CMD_SAVE: &str = "printer.save";
const CMD_LIVE: &str = "printer.live";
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
            capacity: DEFAULT_CAPACITY,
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

    /// Rows kept before the oldest fall off (default 4000).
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
            self.held = None;
            self.unseen = 0;
            self.feed = 0.0;
        }
        let mut added = 0usize;
        for printed in lines {
            match printed {
                Printed::Line(line) => {
                    for (k, text) in self.wrap(&line).into_iter().enumerate() {
                        let kind = if k == 0 { RowKind::Start } else { RowKind::More };
                        self.rows.push_back(Row { text, kind });
                        added += 1;
                    }
                }
                Printed::Mark(label) => {
                    self.rows.push_back(Row { text: label, kind: RowKind::Mark });
                    added += 1;
                }
            }
        }
        while self.rows.len() > self.capacity {
            self.rows.pop_front();
            self.dropped += 1;
        }
        if self.held.is_some() {
            self.unseen += added;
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
            CMD_TEAR => self.handle.tear_off(),
            CMD_COPY_RUN => self.start_copy(CopyWhat::LastRun),
            CMD_COPY_ALL => self.start_copy(CopyWhat::All),
            CMD_SAVE => self.save_txt(),
            CMD_LIVE => self.scroll(i64::MAX / 4),
            CMD_BIGGER | CMD_SMALLER => {
                let k = if cmd == CMD_BIGGER { PRINT_STEP } else { 1.0 / PRINT_STEP };
                self.print = (self.print * k).clamp(PRINT_RANGE.0, PRINT_RANGE.1);
            }
            _ => {}
        }
    }

    fn open_menu(&mut self, at: Vec2) {
        let nodes = vec![
            RadialNode::leaf("Copy run", CMD_COPY_RUN).with_glyph(glyph::copy),
            RadialNode::leaf("Copy all", CMD_COPY_ALL).with_glyph(glyph::copy).with_glyph_state(1),
            RadialNode::leaf("Save txt", CMD_SAVE).with_glyph(glyph::save),
            RadialNode::leaf("Tear off", CMD_TEAR).with_glyph(glyph::cut),
            RadialNode::leaf("Live", CMD_LIVE).with_glyph(glyph::play),
            RadialNode::leaf("Text +", CMD_BIGGER).with_glyph(glyph::zoom).with_glyph_state(0),
            RadialNode::leaf("Text -", CMD_SMALLER).with_glyph(glyph::zoom).with_glyph_state(1),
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
            Key::Enter => self.engaged = true,
            _ => return false,
        }
        true
    }
}

impl Piece for Teleprinter {
    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(500.0, 300.0),
            Fold::Compact => Vec2::new(300.0, 180.0),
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
                    self.engaged = false;
                    return Touch::NONE;
                }
                if !open {
                    return Touch::UNFOLD;
                }
                self.engaged = true;
                let star = Self::star_at(rect);
                if (at.x - star.x).hypot(at.y - star.y) <= 13.0 {
                    self.open_menu(at);
                    return Touch::CONSUMED;
                }
                Touch::CHANGED
            }
            Event::Scroll(at, dy) if open && rect.contains(at) => {
                // Wheel up rolls the paper back to older rows.
                self.scroll(if dy > 0.0 { -3 } else { 3 });
                Touch::CHANGED
            }
            Event::Key(key) if self.engaged && open => {
                match key {
                    Key::Up => self.scroll(-1),
                    Key::Down => self.scroll(1),
                    Key::Escape => self.engaged = false,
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
    }

    fn next_frame_in(&self) -> f32 {
        // The feed slide is a cheat like a page turn: a few in-between frames are enough, not the display's full rate.
        let feed = if self.feed > 0.0 { crate::pages::FLIP_FRAME } else { f32::INFINITY };
        // A stamp needs one more frame when it runs out, to disappear.
        let stamp = self.stamp.as_ref().map_or(f32::INFINITY, |(_, left)| left.max(0.0));
        feed.min(stamp)
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        match fold {
            Fold::Pip => c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), PAPER),
            Fold::Spine => {
                // A curl of paper with a green bar.
                let r = rect.inset(rect.w * 0.2, rect.h * 0.15);
                c.fill_rect(r, PAPER);
                c.fill_rect(Rect::new(r.x, r.y + r.h * 0.35, r.w, r.h * 0.3), GREENBAR);
            }
            Fold::Open | Fold::Compact => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                if self.engaged {
                    c.stroke_rounded_rect(rect.inset(1.5, 1.5), theme.radius, 2.4, theme.accent);
                }
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), 11.5, theme.accent, Align::Left);
                let status = match self.held {
                    _ if self.stamp.is_some() => self.stamp.as_ref().map(|(s, _)| s.clone()).unwrap_or_default(),
                    None => "LIVE".to_string(),
                    Some(_) if self.unseen > 0 => format!("HOLD  +{} new", self.unseen),
                    Some(_) => "HOLD".to_string(),
                };
                c.text(FontRole::Mono, &status, Vec2::new(rect.right() - 30.0, rect.y + 15.0), 9.5, theme.ink_muted, Align::Right);
                menu_star(c, Self::star_at(rect), theme.ink);

                // Fixed paper: `columns` characters plus tractor margins, scaled to the card's width.
                let font = FONT * self.print;
                let char_w = c.measure_text(FontRole::Mono, "M", font).x.max(1.0);
                let line_h = c.measure_text(FontRole::Mono, "Mg", font).y.max(font) * LEADING;
                let paper_w = char_w * (self.columns as f32 + 2.0 * MARGIN_CHARS);
                let room = Rect::new(rect.x + 10.0, rect.y + 26.0, (rect.w - 20.0).max(10.0), (rect.h - 34.0).max(10.0));
                let s = (room.w / paper_w).max(0.05);
                let paper = Rect::new(room.x, room.y, room.w, room.h);
                let (row_h, margin) = (line_h * s, MARGIN_CHARS * char_w * s);
                let n = ((paper.h / row_h).floor() as usize).max(1);
                self.visible.set(n);

                // Rows on show, bottom-aligned when live (with the feed slide), top-aligned when held.
                let top = self.top(n);
                let shown: Vec<u64> = (top..self.end()).take(n).collect();
                let partial_shown = self.held.is_none() && !self.partial.is_empty();
                let used = shown.len() + usize::from(partial_shown);
                let base_y = if self.held.is_none() { paper.bottom() - used as f32 * row_h } else { paper.y };
                let y_of = |k: usize| base_y + (k as f32 + self.feed) * row_h;

                c.fill_rect(paper, PAPER);
                c.push_clip(paper);
                // Greenbar bands and tractor holes, placed by absolute row so they travel with the paper.
                let first_band = top.saturating_sub(3);
                for abs in first_band..top + n as u64 + 3 {
                    let k = abs as f32 - top as f32;
                    let y = base_y + (k + self.feed) * row_h;
                    if y > paper.bottom() || y + row_h < paper.y {
                        continue;
                    }
                    if (abs / 3) % 2 == 0 {
                        c.fill_rect(Rect::new(paper.x + margin, y, paper.w - 2.0 * margin, row_h), GREENBAR);
                    }
                    if abs % 3 == 1 {
                        let r = (row_h * 0.22).clamp(1.5, 5.0);
                        c.fill_circle(Vec2::new(paper.x + margin * 0.5, y + row_h * 0.5), r, HOLE);
                        c.fill_circle(Vec2::new(paper.right() - margin * 0.5, y + row_h * 0.5), r, HOLE);
                    }
                }
                // Text: each row drawn once, then replayed from its snapshot.
                let key = (font * s * 64.0).round() as u32 ^ (self.columns as u32).rotate_left(20);
                let mut cache = self.snaps.borrow_mut();
                if cache.key != key {
                    cache.key = key;
                    cache.rows.clear();
                }
                let x0 = paper.x + margin;
                for (k, &abs) in shown.iter().enumerate() {
                    let at = Vec2::new(x0, y_of(k));
                    let i = cache.rows.iter().position(|(a, _)| *a == abs);
                    let snap = match i {
                        Some(i) => cache.rows.remove(i).1,
                        None => {
                            let row = &self.rows[(abs - self.dropped) as usize];
                            let width = paper.w - 2.0 * margin;
                            let drawn = capture(c, at, |c| {
                                let mid = Vec2::new(at.x, at.y + row_h * 0.5);
                                if row.kind == RowKind::Mark {
                                    // A dashed tear-line with the run's label set into it.
                                    let dash = (char_w * s).max(2.0);
                                    let mut x = at.x;
                                    while x < at.x + width {
                                        let x1 = (x + dash).min(at.x + width);
                                        c.stroke_line(Vec2::new(x, mid.y), Vec2::new(x1, mid.y), 0.9, MARK_INK);
                                        x += dash * 2.0;
                                    }
                                    let label: String = row.text.chars().take(self.columns.saturating_sub(4)).collect();
                                    let size = font * s * 0.92;
                                    let lw = c.measure_text(FontRole::Mono, &label, size).x;
                                    let pad = dash.max(4.0);
                                    c.fill_rect(Rect::new(at.x + 2.0 * dash - pad, at.y, lw + 2.0 * pad, row_h), PAPER);
                                    c.text(FontRole::Mono, &label, Vec2::new(at.x + 2.0 * dash, mid.y), size, MARK_INK, Align::Left);
                                } else {
                                    c.text(FontRole::Mono, &row.text, mid, font * s, INK, Align::Left);
                                }
                            });
                            match drawn {
                                Some(snap) => snap,
                                None => continue, // drawn directly by a canvas that can't record
                            }
                        }
                    };
                    c.replay(&snap, &|p| Vec2::new(p.x + at.x, p.y + at.y));
                    cache.rows.push((abs, snap));
                }
                while cache.rows.len() > KEEP_ROWS {
                    cache.rows.remove(0);
                }
                drop(cache);
                if partial_shown {
                    // The line being typed: not cached, it changes as characters arrive.
                    let k = shown.len();
                    let text: String = self.partial.chars().rev().take(self.columns).collect::<Vec<_>>().into_iter().rev().collect();
                    c.text(FontRole::Mono, &text, Vec2::new(x0, y_of(k) + row_h * 0.5), font * s, INK, Align::Left);
                }
                c.pop_clip();
            }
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
}
