//! A keyboard of glyphs: the wordless settings screen that pumpkin patch and tinsel each grew, made general (it
//! replaces `KeyDeck`).
//!
//! *Grammar.* Both apps spoke the same keyboard language, so the board speaks it directly. You say what the keys
//! mean; the board draws them:
//! - `toggle`: a key that turns something on or off (pumpkin patch's cultivars, tinsel's cast on the number row).
//! - `knob`: a letter column (Q-A-Z, W-S-X, …) is one setting. The top key heads for one end, the bottom key for the
//!   other, the home-row key snaps back to the default.
//! - `cycle`: one key stepping through a series (0, .25, .5, .75, 1 → 0; Shift steps back). Its outline is the
//!   gauge: a glowing LED that runs clockwise from the top centre as far as the value's place in the series (half
//!   the series: the right half lit). A toggle is a two-step cycle: lit, its whole outline glows.
//! - `pair`: two keys side by side (R T, H J) as one setting: the left heads for one end, the right for the other,
//!   and a bar along their feet shows where it sits (the default marked).
//! - `cap`: a loose key that sends the app a command (faster, slower, wind, weather).
//! - `standard_exits`: Escape closes without keeping (every knob and toggle goes back to how it was when the board
//!   opened), Delete (Backspace) asks for a fresh start, Enter keeps and closes.
//!
//! *One setting, one shape.* A knob's three keys are joined, outline to outline, by short concave necks (two cells
//! dividing; kissing rounded rectangles), and its meter is a tab budding off the top key; a pair's two keys are joined
//! the same way, side by side, with their bar running through the neck. Each key keeps its own face (the necks are
//! narrow), and pressing any of them brightens the whole figure's outline for a moment.
//!
//! *Show the ends.* A knob's top and bottom keys draw its glyph *at* their ends (the tall pumpkin on top, the squat
//! one below) and its home key draws the live value. Above the column, a meter (tinsel's): one tick per step from
//! the bottom end (left) to the top end (right), the default standing taller, only the current step lit. So what a key does is
//! visible before it is pressed, whichever way the numbers run underneath. The ends are named in code, not implied
//! by a range's order, and the names are the keys' spoken names.
//!
//! *Physical keys.* Keys are bound by position (`KeyPos`, US-layout names): `knob('Q', …)` is the column left of W
//! on any layout. While the board is engaged (clicked) or open as the desk's overlay, pressing a real key presses
//! its cap, and the desk drops the character it would have typed.
//!
//! *Glyphs.* Any of PaperPulp's glyphs (`glyph::save`), or the app's own drawing function, which also gets the
//! value it should show and returns how soon it wants to be drawn again (`None` = still; `Some(1/30)` = a flickering
//! candle). A board of still keys costs no frames. With Reduce motion on, the board freezes the clock it gives its
//! glyphs (a press still flashes: that's feedback, not decoration).
//!
//! *Words.* None on the keys. Every key still has a name: hovering shows it in a small bubble, a press shows it
//! briefly (with a knob's new value), and Read aloud speaks it.
//!
//! *Every key drawn.* On the full board, keys with nothing bound are still there (it reads as a keyboard) and
//! answer a press with a dull pulse: plainly there, plainly waiting.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::glyph::{self, GlyphCtx};
use crate::motion::Impulse;
use crate::piece::{Event, Fold, Key, KeyPos, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};
use crate::var::Var;

/// How a glyph is drawn on a cap: canvas, context (rect, lit state, clock, flash, theme), the value it shows.
/// Returns seconds until it changes on its own (`None` when it doesn't).
pub type CapGlyph = Rc<dyn Fn(&mut dyn Canvas, &GlyphCtx<'_>, f32) -> Option<f32>>;

/// Marker: a plain library-style glyph, `fn(&mut dyn Canvas, &GlyphCtx)`.
pub struct StillGlyph;
/// Marker: a full glyph, `fn(&mut dyn Canvas, &GlyphCtx, value) -> Option<f32>`.
pub struct LiveGlyph;

/// Anything `.glyph(…)` takes: PaperPulp's own glyphs, or a drawing function that sees the value and can animate.
pub trait IntoCapGlyph<M> {
    fn into_cap_glyph(self) -> CapGlyph;
}

impl<F: Fn(&mut dyn Canvas, &GlyphCtx<'_>) + 'static> IntoCapGlyph<StillGlyph> for F {
    fn into_cap_glyph(self) -> CapGlyph {
        Rc::new(move |c, g, _| {
            self(c, g);
            None
        })
    }
}

impl<F: Fn(&mut dyn Canvas, &GlyphCtx<'_>, f32) -> Option<f32> + 'static> IntoCapGlyph<LiveGlyph> for F {
    fn into_cap_glyph(self) -> CapGlyph {
        Rc::new(self)
    }
}

/// How the caps are arranged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Only the bound keys, in the order they were added, this many to a row (a macro pad).
    Grid { cols: usize },
    /// The whole keyboard (US ANSI shape: F row, number row, three letter rows, space bar), every key drawn.
    Ansi,
    /// The whole keyboard, ISO shape (most of Europe): an inverted-L Enter over two rows, the key left of Enter on the
    /// home row (`Char('\\')`), and a short left Shift with `IntlBackslash` beside it.
    Iso,
}

/// What a keyboard tells its app (read them with `KeyboardHandle::take`).
#[derive(Clone, Debug, PartialEq)]
pub enum KeyboardMsg {
    /// A `cap`'s command.
    Command(String),
    /// Delete: start fresh (the board stays open; settings are untouched).
    Fresh,
    /// Enter: keep the settings (save them) and close.
    Kept,
    /// Escape: every knob and toggle went back to how it was when the board opened, and it closed.
    Discarded,
}

/// The app's end of a keyboard: what was pressed, in order. Cheap to clone; read it from anywhere on the UI thread.
#[derive(Clone, Default)]
pub struct KeyboardHandle(Rc<RefCell<VecDeque<KeyboardMsg>>>);

impl KeyboardHandle {
    /// The oldest message not yet read.
    pub fn take(&self) -> Option<KeyboardMsg> {
        self.0.borrow_mut().pop_front()
    }

    fn send(&self, msg: KeyboardMsg) {
        self.0.borrow_mut().push_back(msg);
        crate::var::note_change();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exit {
    Discard,
    Fresh,
    Keep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KnobKey {
    Top,
    Home,
    Bottom,
}

enum Role {
    Command(String),
    Toggle(Var<bool>),
    Cycle(Var<f32>, Vec<f32>),
    Knob(usize, KnobKey),
    Exit(Exit),
}

struct Bind {
    pos: KeyPos,
    name: String,
    role: Role,
    glyph: Option<CapGlyph>,
    /// One glyph per step (a cycle) or per state (a toggle: off, on); else `glyph`.
    glyphs: Vec<CapGlyph>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KnobKind {
    /// A letter column: top, home, bottom; a meter above it.
    Column,
    /// Two keys side by side: left (bottom end), right (top end); a bar along their feet.
    Pair,
}

struct Knob {
    name: String,
    kind: KnobKind,
    var: Var<f32>,
    top: (String, f32),
    bottom: (String, f32),
    home: f32,
    steps: u32,
    glyph: Option<CapGlyph>,
    /// Brightens the shared channel when any of its keys is pressed.
    pulse: Impulse,
}

impl Knob {
    fn step(&self) -> f32 {
        ((self.top.1 - self.bottom.1) / self.steps.max(1) as f32).abs().max(f32::EPSILON)
    }

    /// Which of `n` evenly spaced marks (bottom end = 0) a value sits on.
    fn mark_of(&self, v: f32, n: usize) -> usize {
        let span = self.top.1 - self.bottom.1;
        let f = if span.abs() < f32::EPSILON { 0.5 } else { ((v - self.bottom.1) / span).clamp(0.0, 1.0) };
        (f * (n.max(2) - 1) as f32).round() as usize
    }
}

/// Where in `series` a value sits: the nearest entry.
fn place_in(series: &[f32], v: f32) -> usize {
    series
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs()))
        .map_or(0, |(i, _)| i)
}

/// A key on the board, in key units (a plain key is 1 × 1).
#[derive(Clone, Copy, Debug)]
struct Slot {
    pos: Option<KeyPos>,
    x: f32,
    y: f32,
    w: f32,
    /// F and J: the home-row ridges.
    ridge: bool,
    /// A second part one row down, `(x, w)` in key units: ISO's inverted-L Enter. The cap is the top part (its face
    /// and glyph live there); the outline is the L.
    foot: Option<(f32, f32)>,
}

#[derive(Clone, Copy)]
struct Fx {
    flash: Impulse,
    dull: Impulse,
    /// How much of the outline glows (0..1), easing toward the key's value.
    ring: f32,
}

impl Default for Fx {
    fn default() -> Self {
        Self { flash: Impulse::new(7.0), dull: Impulse::new(5.0), ring: 0.0 }
    }
}

/// A keyboard of glyph keys. Build it by saying what keys mean; add it to the desk as a piece, or give it to the
/// desk as its overlay (`Desk::set_keyboard`).
pub struct Keyboard {
    title: String,
    layout: Layout,
    binds: Vec<Bind>,
    knobs: Vec<Knob>,
    slots: Vec<Slot>,
    fx: Vec<Fx>,
    handle: KeyboardHandle,
    opens_with: Option<KeyPos>,
    /// Values when the board opened (Escape restores them): per bind (toggles, cycles), per knob.
    was_binds: Vec<Option<f32>>,
    was_knobs: Vec<f32>,
    engaged: bool,
    close_asked: bool,
    hover: Option<(usize, f32)>,
    told: Option<(usize, f32)>,
    clock: f32,
    glyph_due: Cell<f32>,
    last: Option<Last>,
}

#[derive(Clone, Copy)]
enum Last {
    Bind(usize),
    Knob(usize),
}

// ---- look (key units are scaled to the board) ----
const BOARD_W: f32 = 15.0;
/// Room between the number row and the letter rows, for the knobs' meters.
const METER_GAP: f32 = 0.4;
const BOARD_H: f32 = 6.25 + METER_GAP;
const CAP_FILL: f32 = 0.9;
const C_FACE: [f32; 4] = [0.04, 0.05, 0.08, 0.88];
const C_RIM: [f32; 4] = [0.26, 0.32, 0.40, 0.95];
const C_IDLE_RIM: [f32; 4] = [0.18, 0.21, 0.26, 0.7];
const C_DULL: [f32; 3] = [0.46, 0.48, 0.54];
const C_RIDGE: [f32; 4] = [0.46, 0.52, 0.60, 1.0];
const C_TICK: [f32; 4] = [0.30, 0.34, 0.40, 0.9];
/// A figure's outline at the height of its press glow.
const C_FIGURE: [f32; 4] = [0.78, 0.84, 0.94, 1.0];
const HOVER_WAIT: f32 = 0.35;
const TOLD_FOR: f32 = 1.4;

/// The letter columns a knob can take, by their top key: top, home, bottom.
const COLUMNS: [[char; 3]; 10] = [
    ['q', 'a', 'z'],
    ['w', 's', 'x'],
    ['e', 'd', 'c'],
    ['r', 'f', 'v'],
    ['t', 'g', 'b'],
    ['y', 'h', 'n'],
    ['u', 'j', 'm'],
    ['i', 'k', ','],
    ['o', 'l', '.'],
    ['p', ';', '/'],
];

impl Keyboard {
    /// The whole keyboard, every key drawn (bound or waiting).
    pub fn ansi(title: impl Into<String>) -> Self {
        Self::with_layout(title, Layout::Ansi)
    }

    /// The whole keyboard in ISO shape (most of Europe): an inverted-L Enter, the extra key beside left Shift.
    /// Bindings are by physical place, as on `ansi`, so the same `.knob('Q', …)` lands on the same key.
    pub fn iso(title: impl Into<String>) -> Self {
        Self::with_layout(title, Layout::Iso)
    }

    /// Only the bound keys, `cols` to a row: a macro pad.
    pub fn grid(title: impl Into<String>, cols: usize) -> Self {
        Self::with_layout(title, Layout::Grid { cols: cols.max(1) })
    }

    fn with_layout(title: impl Into<String>, layout: Layout) -> Self {
        let mut k = Self {
            title: title.into(),
            layout,
            binds: Vec::new(),
            knobs: Vec::new(),
            slots: Vec::new(),
            fx: Vec::new(),
            handle: KeyboardHandle::default(),
            opens_with: None,
            was_binds: Vec::new(),
            was_knobs: Vec::new(),
            engaged: false,
            close_asked: false,
            hover: None,
            told: None,
            clock: 0.0,
            glyph_due: Cell::new(f32::INFINITY),
            last: None,
        };
        k.relayout();
        k
    }

    /// The app's end: commands, fresh, kept, discarded.
    pub fn handle(&self) -> KeyboardHandle {
        self.handle.clone()
    }

    /// A key that sends `command` to the app.
    pub fn cap(mut self, key: impl Into<KeyPosArg>, name: impl Into<String>, command: impl Into<String>) -> Self {
        self.bind(key.into().0, name.into(), Role::Command(command.into()));
        self
    }

    /// A key that turns `on` on and off (lit while on: its whole outline glows).
    pub fn toggle(mut self, key: impl Into<KeyPosArg>, name: impl Into<String>, on: Var<bool>) -> Self {
        self.bind(key.into().0, name.into(), Role::Toggle(on));
        self
    }

    /// A key that steps `value` through `series` (wrapping round; Shift + key steps back). Its outline glows
    /// clockwise from the top centre as far as the value's place in the series. Give it a look per step with
    /// `.glyphs([…])`, or one glyph that draws the value.
    pub fn cycle(mut self, key: impl Into<KeyPosArg>, name: impl Into<String>, value: Var<f32>, series: &[f32]) -> Self {
        assert!(!series.is_empty(), "cycle(): needs at least one value");
        self.bind(key.into().0, name.into(), Role::Cycle(value, series.to_vec()));
        self
    }

    /// Two keys side by side on one row (R T, H J …) as one setting: the left key heads for the left end, the right
    /// for the right end, each showing its end; a bar along their feet shows where the value sits. Name the ends with
    /// `.left(…)` and `.right(…)`, mark a default with `.home(…)`.
    pub fn pair(mut self, left: impl Into<KeyPosArg>, right: impl Into<KeyPosArg>, name: impl Into<String>, value: Var<f32>) -> Self {
        let (l, r) = (left.into().0, right.into().0);
        if self.full_board() {
            let at = |p: KeyPos| self.slots.iter().find(|s| s.pos == Some(p)).copied();
            let side_by_side = matches!((at(l), at(r)), (Some(a), Some(b)) if a.y == b.y && (a.x + a.w - b.x).abs() < 1e-3);
            assert!(side_by_side, "pair({l:?}, {r:?}): a pair is two keys side by side on one row, left then right");
        }
        let home = value.get();
        let k = self.knobs.len();
        self.knobs.push(Knob {
            name: name.into(),
            kind: KnobKind::Pair,
            var: value,
            top: ("more".into(), 1.0),
            bottom: ("less".into(), 0.0),
            home,
            steps: 10,
            glyph: None,
            pulse: Impulse::new(3.0),
        });
        self.bind(l, String::new(), Role::Knob(k, KnobKey::Bottom));
        self.bind(r, String::new(), Role::Knob(k, KnobKey::Top));
        self.last = Some(Last::Knob(k));
        self
    }

    /// A pair's left end: its name and value (the left key heads here and draws the glyph at this value).
    pub fn left(self, name: impl Into<String>, value: f32) -> Self {
        self.bottom(name, value)
    }

    /// A pair's right end.
    pub fn right(self, name: impl Into<String>, value: f32) -> Self {
        self.top(name, value)
    }

    /// One look per step of the last `cycle` (or per state of the last `toggle`: off, on), in order. Each is one of
    /// PaperPulp's glyphs or your own; past the end of the list, the last one is used.
    pub fn glyphs<M, G: IntoCapGlyph<M>>(mut self, looks: impl IntoIterator<Item = G>) -> Self {
        let list: Vec<CapGlyph> = looks.into_iter().map(IntoCapGlyph::into_cap_glyph).collect();
        match self.last {
            Some(Last::Bind(b)) => self.binds[b].glyphs = list,
            _ => debug_assert!(false, "glyphs(): follows a cycle(…) or toggle(…)"),
        }
        self
    }

    /// A letter column as one setting, named by its top key ('Q' for Q-A-Z, 'W' for W-S-X … 'P' for P-;-/).
    /// Say where its ends are with `.top(…)` and `.bottom(…)`, its default with `.home(…)`, and how it looks with
    /// `.glyph(…)`. Until then: ends 1 ("more") and 0 ("less"), home at the value it has now, ten steps.
    pub fn knob(mut self, top_key: char, name: impl Into<String>, value: Var<f32>) -> Self {
        let top_key = top_key.to_ascii_lowercase();
        let Some(col) = COLUMNS.iter().find(|c| c[0] == top_key) else {
            panic!("knob('{top_key}'): a knob's column is named by its top key, one of Q W E R T Y U I O P");
        };
        let home = value.get();
        let k = self.knobs.len();
        self.knobs.push(Knob {
            name: name.into(),
            kind: KnobKind::Column,
            var: value,
            top: ("more".into(), 1.0),
            bottom: ("less".into(), 0.0),
            home,
            steps: 10,
            glyph: None,
            pulse: Impulse::new(3.0),
        });
        for (ch, which) in col.iter().zip([KnobKey::Top, KnobKey::Home, KnobKey::Bottom]) {
            self.bind(KeyPos::Char(*ch), String::new(), Role::Knob(k, which));
        }
        self.last = Some(Last::Knob(k));
        self
    }

    /// The knob's top end: its name ("Tall") and value. The top key heads here and draws the glyph at this value.
    pub fn top(mut self, name: impl Into<String>, value: f32) -> Self {
        if let Some(k) = self.last_knob("top") {
            self.knobs[k].top = (name.into(), value);
        }
        self
    }

    /// The knob's bottom end: its name ("Squat") and value. The bottom key heads here.
    pub fn bottom(mut self, name: impl Into<String>, value: f32) -> Self {
        if let Some(k) = self.last_knob("bottom") {
            self.knobs[k].bottom = (name.into(), value);
        }
        self
    }

    /// The knob's default: the home-row key snaps back to it.
    pub fn home(mut self, value: f32) -> Self {
        if let Some(k) = self.last_knob("home") {
            self.knobs[k].home = value;
        }
        self
    }

    /// Presses from one end to the other (default 10).
    pub fn steps(mut self, steps: u32) -> Self {
        if let Some(k) = self.last_knob("steps") {
            self.knobs[k].steps = steps.max(1);
        }
        self
    }

    /// How the last key (or knob) added looks: one of PaperPulp's glyphs, or your own drawing function
    /// `fn(&mut dyn Canvas, &GlyphCtx, value) -> Option<f32>`, which can animate (see the module notes).
    pub fn glyph<M>(mut self, glyph: impl IntoCapGlyph<M>) -> Self {
        let g = glyph.into_cap_glyph();
        match self.last {
            Some(Last::Knob(k)) => self.knobs[k].glyph = Some(g),
            Some(Last::Bind(b)) => self.binds[b].glyph = Some(g),
            None => debug_assert!(false, "glyph(): add a key first"),
        }
        self
    }

    /// Escape (close without keeping), Delete / Backspace (start fresh), Enter (keep and close).
    pub fn standard_exits(mut self) -> Self {
        self.bind(KeyPos::Escape, "Close without keeping".into(), Role::Exit(Exit::Discard));
        self.last = None;
        self.bind(KeyPos::Backspace, "Start fresh".into(), Role::Exit(Exit::Fresh));
        self.bind(KeyPos::Enter, "Keep and close".into(), Role::Exit(Exit::Keep));
        self.last = None;
        self
    }

    /// The key that opens this board when it is the desk's overlay (`Desk::set_keyboard`). No default: the app
    /// chooses, so it never collides with the desk's own keys.
    pub fn opens_with(mut self, key: impl Into<KeyPosArg>) -> Self {
        self.opens_with = Some(key.into().0);
        self
    }

    pub(crate) fn opener(&self) -> Option<KeyPos> {
        self.opens_with
    }

    fn last_knob(&self, what: &str) -> Option<usize> {
        match self.last {
            Some(Last::Knob(k)) => Some(k),
            _ => {
                debug_assert!(false, "{what}(): follows a knob(…)");
                None
            }
        }
    }

    fn bind(&mut self, pos: KeyPos, name: String, role: Role) {
        if let Some(old) = self.binds.iter().position(|b| b.pos == pos) {
            #[cfg(debug_assertions)]
            eprintln!("PaperPulp: Keyboard \"{}\": {pos:?} bound twice; the later binding wins.", self.title);
            self.binds.remove(old);
        }
        self.binds.push(Bind { pos, name, role, glyph: None, glyphs: Vec::new() });
        self.last = Some(Last::Bind(self.binds.len() - 1));
        self.relayout();
    }

    // roadmap: the slots (key outlines, in key units) for the layout. ANSI is fixed data: Esc and F1-F12 above a
    // gap, the number row ending in a 2-wide Backspace, a slim gap for the knobs' meters, Tab (1.5) to \ (1.5),
    // Caps (1.75) to Enter (2.25), Shift (2.25) to Shift (2.75), a 6.25 space bar; 15 × 6.65 units. Modifier keys
    // are drawn but never bound.
    // A grid is just the bound keys in order.
    fn relayout(&mut self) {
        let mut slots = Vec::new();
        match self.layout {
            Layout::Grid { cols } => {
                for (i, b) in self.binds.iter().enumerate() {
                    let (col, row) = (i % cols, i / cols);
                    slots.push(Slot { pos: Some(b.pos), x: col as f32 * 1.1, y: row as f32 * 1.1, w: 1.0, ridge: false, foot: None });
                }
            }
            Layout::Ansi | Layout::Iso => {
                let iso = self.layout == Layout::Iso;
                let mut put = |pos: Option<KeyPos>, x: f32, y: f32, w: f32| {
                    let ridge = matches!(pos, Some(KeyPos::Char('f' | 'j')));
                    slots.push(Slot { pos, x, y, w, ridge, foot: None });
                };
                put(Some(KeyPos::Escape), 0.0, 0.0, 1.0);
                for f in 1..=12u8 {
                    let group = f32::from((f - 1) / 4);
                    put(Some(KeyPos::F(f)), 2.0 + f32::from(f - 1) + group * 0.5, 0.0, 1.0);
                }
                let y = 1.25;
                for (i, ch) in "`1234567890-=".chars().enumerate() {
                    put(Some(KeyPos::Char(ch)), i as f32, y, 1.0);
                }
                put(Some(KeyPos::Backspace), 13.0, y, 2.0);
                let top = 2.25 + METER_GAP;
                put(Some(KeyPos::Tab), 0.0, top, 1.5);
                for (i, ch) in "qwertyuiop[]".chars().enumerate() {
                    put(Some(KeyPos::Char(ch)), 1.5 + i as f32, top, 1.0);
                }
                if !iso {
                    put(Some(KeyPos::Char('\\')), 13.5, top, 1.5);
                }
                let y = 3.25 + METER_GAP;
                put(None, 0.0, y, 1.75);
                for (i, ch) in "asdfghjkl;'".chars().enumerate() {
                    put(Some(KeyPos::Char(ch)), 1.75 + i as f32, y, 1.0);
                }
                if iso {
                    put(Some(KeyPos::Char('\\')), 12.75, y, 1.0);
                } else {
                    put(Some(KeyPos::Enter), 12.75, y, 2.25);
                }
                let y = 4.25 + METER_GAP;
                let shift_w = if iso { 1.25 } else { 2.25 };
                put(None, 0.0, y, shift_w);
                if iso {
                    put(Some(KeyPos::IntlBackslash), 1.25, y, 1.0);
                }
                for (i, ch) in "zxcvbnm,./".chars().enumerate() {
                    put(Some(KeyPos::Char(ch)), 2.25 + i as f32, y, 1.0);
                }
                put(None, 12.25, y, 2.75);
                put(Some(KeyPos::Space), (BOARD_W - 6.25) * 0.5, 5.25 + METER_GAP, 6.25);
                if iso {
                    // Last, so the keys it wraps around (the one left of its foot) take their own clicks first.
                    slots.push(Slot { pos: Some(KeyPos::Enter), x: 13.5, y: top, w: 1.5, ridge: false, foot: Some((13.75, 1.25)) });
                }
            }
        }
        self.fx = vec![Fx::default(); slots.len()];
        self.slots = slots;
    }

    /// Whether every key of a real keyboard is drawn (ANSI or ISO), rather than only the bound ones.
    fn full_board(&self) -> bool {
        matches!(self.layout, Layout::Ansi | Layout::Iso)
    }

    /// The board's extent in key units.
    fn extent(&self) -> Vec2 {
        match self.layout {
            Layout::Ansi | Layout::Iso => Vec2::new(BOARD_W, BOARD_H),
            Layout::Grid { cols } => {
                let n = self.slots.len().max(1);
                let cols = cols.min(n);
                Vec2::new(cols as f32 * 1.1 - 0.1, n.div_ceil(cols) as f32 * 1.1 - 0.1)
            }
        }
    }

    /// The board inside `area`: (origin, pixels per key unit).
    fn fit(&self, area: Rect) -> (Vec2, f32) {
        let e = self.extent();
        let unit = (area.w / e.x).min(area.h / e.y).max(1.0);
        (Vec2::new(area.x + (area.w - e.x * unit) * 0.5, area.y + (area.h - e.y * unit) * 0.5), unit)
    }

    fn cap_rect(&self, s: &Slot, origin: Vec2, unit: f32) -> Rect {
        let pad = unit * (1.0 - CAP_FILL) * 0.5;
        Rect::new(origin.x + s.x * unit + pad, origin.y + s.y * unit + pad, s.w * unit - 2.0 * pad, unit - 2.0 * pad)
    }

    /// The lower part of an L-shaped cap (ISO Enter), if it has one.
    fn foot_rect(&self, s: &Slot, origin: Vec2, unit: f32) -> Option<Rect> {
        let (fx, fw) = s.foot?;
        let pad = unit * (1.0 - CAP_FILL) * 0.5;
        // It reaches up into the top part, so the two read as one key with no seam.
        Some(Rect::new(origin.x + fx * unit + pad, origin.y + (s.y + 1.0) * unit - pad, fw * unit - 2.0 * pad, unit))
    }

    fn slot_at(&self, area: Rect, p: Vec2) -> Option<usize> {
        let (origin, unit) = self.fit(area);
        self.slots.iter().position(|s| {
            self.cap_rect(s, origin, unit).contains(p) || self.foot_rect(s, origin, unit).is_some_and(|f| f.contains(p))
        })
    }

    fn bind_of(&self, slot: usize) -> Option<usize> {
        let pos = self.slots[slot].pos?;
        self.binds.iter().position(|b| b.pos == pos)
    }

    /// The board opened (as the overlay) or was engaged: remember every setting, for Escape.
    pub(crate) fn on_open(&mut self) {
        self.was_binds = self.binds.iter().map(|b| bind_value(&b.role)).collect();
        self.was_knobs = self.knobs.iter().map(|k| k.var.get()).collect();
        self.close_asked = false;
    }

    fn restore(&mut self) {
        for (b, was) in self.binds.iter().zip(&self.was_binds) {
            match (&b.role, was) {
                (Role::Toggle(v), Some(x)) => v.set(*x > 0.5),
                (Role::Cycle(v, _), Some(x)) => v.set(*x),
                _ => {}
            }
        }
        for (k, x) in self.knobs.iter().zip(&self.was_knobs) {
            k.var.set(*x);
        }
    }

    /// Settings differ from when the board opened (the keep key's floppy blinks).
    fn changed(&self) -> bool {
        let binds = self.binds.iter().zip(&self.was_binds).any(|(b, was)| match (bind_value(&b.role), was) {
            (Some(now), Some(then)) => (now - then).abs() > 1e-6,
            _ => false,
        });
        binds || self.knobs.iter().zip(&self.was_knobs).any(|(k, then)| (k.var.get() - then).abs() > 1e-6)
    }

    /// Whether the board asked to close (Escape, Enter); the desk reads it once.
    pub(crate) fn take_close(&mut self) -> bool {
        std::mem::take(&mut self.close_asked)
    }

    /// A key's spoken name, with its value where it has one.
    fn spoken(&self, b: usize) -> String {
        let bind = &self.binds[b];
        match &bind.role {
            Role::Knob(k, which) => {
                let knob = &self.knobs[*k];
                let now = trim(knob.var.get());
                match which {
                    KnobKey::Top => format!("{}, {}: {now}", knob.name, knob.top.0),
                    KnobKey::Bottom => format!("{}, {}: {now}", knob.name, knob.bottom.0),
                    KnobKey::Home => format!("{}: {now} (back to {})", knob.name, trim(knob.home)),
                }
            }
            Role::Toggle(v) => format!("{}: {}", bind.name, if v.get() { "on" } else { "off" }),
            Role::Cycle(v, series) => {
                let i = place_in(series, v.get());
                format!("{}: {} ({} of {})", bind.name, trim(series[i]), i + 1, series.len())
            }
            _ => bind.name.clone(),
        }
    }

    // roadmap: one press. A command goes to the app; a toggle flips; a cycle steps to the next entry of its series
    // from wherever the value sits now (Shift: the one before), wrapping round; a knob's or pair's end key moves one
    // step toward its end (refused with a dull pulse if it's already there); home snaps back; the exits restore /
    // ask / keep. Then the key flashes, a knob's channel brightens, its name shows for a moment, and Read aloud may
    // speak it.
    fn press_slot(&mut self, slot: usize) -> Touch {
        self.press_slot_shifted(slot, false)
    }

    fn press_slot_shifted(&mut self, slot: usize, shift: bool) -> Touch {
        let Some(b) = self.bind_of(slot) else {
            self.fx[slot].dull.trigger();
            return Touch::CONSUMED;
        };
        let did = match &self.binds[b].role {
            Role::Command(cmd) => {
                self.handle.send(KeyboardMsg::Command(cmd.clone()));
                true
            }
            Role::Toggle(v) => {
                v.set(!v.get());
                true
            }
            Role::Cycle(v, series) => {
                let n = series.len();
                let i = place_in(series, v.get());
                v.set(series[if shift { (i + n - 1) % n } else { (i + 1) % n }]);
                n > 1
            }
            Role::Knob(k, which) => {
                self.knobs[*k].pulse.trigger();
                let knob = &self.knobs[*k];
                let v = knob.var.get();
                match which {
                    KnobKey::Home => {
                        knob.var.set(knob.home);
                        true
                    }
                    KnobKey::Top | KnobKey::Bottom => {
                        let goal = if *which == KnobKey::Top { knob.top.1 } else { knob.bottom.1 };
                        if (goal - v).abs() < knob.step() * 0.01 {
                            false
                        } else {
                            let next = if goal > v { (v + knob.step()).min(goal) } else { (v - knob.step()).max(goal) };
                            knob.var.set(next);
                            true
                        }
                    }
                }
            }
            Role::Exit(Exit::Discard) => {
                self.restore();
                self.handle.send(KeyboardMsg::Discarded);
                self.close_asked = true;
                self.engaged = false;
                true
            }
            Role::Exit(Exit::Fresh) => {
                self.handle.send(KeyboardMsg::Fresh);
                true
            }
            Role::Exit(Exit::Keep) => {
                self.handle.send(KeyboardMsg::Kept);
                self.on_open(); // what's kept is the new "as it was"
                self.close_asked = true;
                self.engaged = false;
                true
            }
        };
        if did {
            self.fx[slot].flash.trigger();
            let said = self.spoken(b);
            crate::speech::say(said, crate::speech::SpeechKind::Says);
        } else {
            self.fx[slot].dull.trigger();
        }
        self.told = Some((slot, TOLD_FOR));
        Touch::CHANGED
    }

    /// A real key, by position: its cap if the board has one (bound or waiting), else not ours.
    #[cfg(test)]
    fn press_pos(&mut self, pos: KeyPos) -> Touch {
        self.press_pos_shifted(pos, false)
    }

    fn press_pos_shifted(&mut self, pos: KeyPos, shift: bool) -> Touch {
        // Forward Delete is the same wish as the Mac's delete (Backspace) when only that one is bound.
        let pos = if pos == KeyPos::Delete && !self.slots.iter().any(|s| s.pos == Some(KeyPos::Delete)) {
            KeyPos::Backspace
        } else {
            pos
        };
        match self.slots.iter().position(|s| s.pos == Some(pos)) {
            Some(slot) => self.press_slot_shifted(slot, shift),
            None if pos == KeyPos::Escape => {
                // No Escape key on this board: Escape still lets go.
                self.engaged = false;
                self.close_asked = true;
                Touch::CONSUMED
            }
            None => Touch::NONE,
        }
    }

    /// Input for the board laid out in `area` (shared by the piece and the desk's overlay).
    pub(crate) fn board_input(&mut self, ev: &Event, area: Rect) -> Touch {
        match *ev {
            Event::PointerDown(p) => match self.slot_at(area, p) {
                Some(slot) => self.press_slot(slot),
                None => Touch::CONSUMED,
            },
            Event::PointerMove(p) => {
                let now = self.slot_at(area, p);
                if now != self.hover.map(|(s, _)| s) {
                    self.hover = now.map(|s| (s, 0.0));
                }
                Touch::NONE
            }
            Event::KeyAt { pos, shift } => self.press_pos_shifted(pos, shift),
            _ => Touch::NONE,
        }
    }

    /// Draw the board in `area` (shared by the piece and the overlay); `alpha` fades it in and out.
    pub(crate) fn draw_board(&self, c: &mut dyn Canvas, area: Rect, theme: &Theme, alpha: f32) {
        let (origin, unit) = self.fit(area);
        let t = if crate::motion::reduce_motion() { 0.0 } else { self.clock };
        let mut due = f32::INFINITY;
        let fade = |mut col: [f32; 4]| {
            col[3] *= alpha;
            col
        };
        let changed = self.changed();
        let joins = self.joins(origin, unit);
        for (i, s) in self.slots.iter().enumerate() {
            let fx = &self.fx[i];
            let bind = self.bind_of(i);
            // A joined key (a knob's, a pair's) can't shake without tearing its necks: its figure's outline pulses.
            let figure = bind.and_then(|b| match self.binds[b].role {
                Role::Knob(k, _) => Some(k),
                _ => None,
            });
            let shake = figure.is_none() && fx.dull.level > 0.02;
            let wiggle = if shake { (fx.dull.level * 30.0).sin() * fx.dull.level * unit * 0.05 } else { 0.0 };
            let r = self.cap_rect(s, origin, unit);
            let r = Rect::new(r.x + wiggle, r.y, r.w, r.h);
            let round = unit * 0.14;
            // ISO's Enter: an inverted L, drawn as one outline (its face and glyph still live in the top part, `r`).
            let ell = self.foot_rect(s, origin, unit).map(|f| {
                let f = Rect::new(f.x + wiggle, f.y, f.w, f.h);
                glyph::poly_path(&rounded_corners(&ell_outline(r, f), round), true)
            });
            // A press that did something glows; one that couldn't, a dull pulse on the rim.
            if fx.flash.level > 0.02 {
                let grow = unit * 0.08 * fx.flash.level;
                let col = fade([theme.accent[0], theme.accent[1], theme.accent[2], 0.35 * fx.flash.level]);
                match &ell {
                    Some(path) => c.stroke_path(path, grow * 2.0, col),
                    None => c.fill_rounded_rect(r.inset(-grow, -grow), round * 1.3, col),
                }
            }
            let lit = fx.ring;
            let mut face = C_FACE;
            if s.pos.is_none() || (bind.is_none() && self.full_board()) {
                face[3] *= 0.82; // modifiers and waiting keys sit back (but solid enough to keep the scene out)
            }
            match &ell {
                Some(path) => c.fill_path(path, lyon::tessellation::FillRule::NonZero, fade(face)),
                None => c.fill_rounded_rect(r, round, fade(face)),
            }
            let mut rim = if bind.is_some() { C_RIM } else { C_IDLE_RIM };
            let glow = figure.map_or(0.0, |k| self.knobs[k].pulse.level);
            for k in 0..3 {
                rim[k] += (C_DULL[k] - rim[k]) * fx.dull.level + (C_FIGURE[k] - rim[k]) * glow;
            }
            let rim_w = (unit * 0.035).max(1.0);
            if let Some(path) = &ell {
                c.stroke_path(path, rim_w, fade(rim));
            } else if figure.is_some() {
                open_rim(c, r, round, rim_w, fade(rim), &joins); // open where its necks join it
            } else {
                c.stroke_rounded_rect(r, round, rim_w, fade(rim));
            }
            // The outline as a gauge: an LED glowing clockwise from the top centre, as far as the value goes.
            if lit > 0.01 {
                let arc = ring_points(r, round, lit);
                let a = theme.accent;
                c.stroke_polyline(&arc, rim_w * 4.0, fade([a[0], a[1], a[2], 0.22]));
                c.stroke_polyline(&arc, rim_w * 1.8, fade([a[0], a[1], a[2], 1.0]));
            }
            if s.ridge {
                let rr = Rect::new(r.center().x - r.w * 0.16, r.bottom() - r.h * 0.16, r.w * 0.32, (unit * 0.04).max(1.5));
                c.fill_rounded_rect(rr, rr.h * 0.5, fade(C_RIDGE));
            }
            let Some(b) = bind else { continue };
            let face_r = r.inset(r.h * 0.12, r.h * 0.12);
            let face_r = match figure.map(|k| self.knobs[k].kind) {
                Some(KnobKind::Pair) => Rect::new(face_r.x, face_r.y, face_r.w, face_r.h - r.h * 0.12), // above the bar
                _ => face_r,
            };
            let ctx = |value_lit: bool| GlyphCtx {
                rect: face_r,
                state: usize::from(value_lit),
                states: 2,
                smooth: lit,
                t,
                flash: fx.flash.level,
                theme,
                accent: theme.accent,
            };
            match &self.binds[b].role {
                Role::Knob(k, which) => {
                    let knob = &self.knobs[*k];
                    let value = match which {
                        KnobKey::Top => knob.top.1,
                        KnobKey::Bottom => knob.bottom.1,
                        KnobKey::Home => knob.var.get(),
                    };
                    let g = ctx(false);
                    match (&knob.glyph, which) {
                        (Some(draw), _) => due = due.min(draw(c, &g, value).unwrap_or(f32::INFINITY)),
                        (None, KnobKey::Top) => chevron(c, face_r, true, fade(theme.ink)),
                        (None, KnobKey::Bottom) => chevron(c, face_r, false, fade(theme.ink)),
                        (None, KnobKey::Home) => {}
                    }
                }
                Role::Toggle(v) => {
                    let g = ctx(v.get());
                    let bind = &self.binds[b];
                    let look = bind.glyphs.get(usize::from(v.get()).min(bind.glyphs.len().saturating_sub(1))).or(bind.glyph.as_ref());
                    match look {
                        Some(draw) => due = due.min(draw(c, &g, if v.get() { 1.0 } else { 0.0 }).unwrap_or(f32::INFINITY)),
                        None => c.fill_circle(face_r.center(), face_r.min_dim() * 0.22, fade(if v.get() { theme.accent } else { C_TICK })),
                    }
                }
                Role::Cycle(v, series) => {
                    let i = place_in(series, v.get());
                    let g = GlyphCtx { state: i, states: series.len().max(1), ..ctx(false) };
                    let bind = &self.binds[b];
                    let look = bind.glyphs.get(i.min(bind.glyphs.len().saturating_sub(1))).or(bind.glyph.as_ref());
                    match look {
                        Some(draw) => due = due.min(draw(c, &g, series[i]).unwrap_or(f32::INFINITY)),
                        None => {
                            let label = trim(series[i]);
                            c.text(FontRole::Mono, &label, face_r.center(), TEXT_NORMAL, fade(theme.ink), Align::Center);
                        }
                    }
                }
                Role::Command(_) => {
                    let g = ctx(false);
                    match &self.binds[b].glyph {
                        Some(draw) => due = due.min(draw(c, &g, 0.0).unwrap_or(f32::INFINITY)),
                        None => c.fill_circle(face_r.center(), face_r.min_dim() * 0.12, fade(theme.ink_muted)),
                    }
                }
                Role::Exit(exit) => {
                    // The keep key blinks while settings differ from when the board opened.
                    let blink = *exit == Exit::Keep && changed && (t * 4.0).sin() > 0.0;
                    let g = GlyphCtx { flash: fx.flash.level.max(if blink { 1.0 } else { 0.0 }), ..ctx(false) };
                    match (&self.binds[b].glyph, exit) {
                        (Some(draw), _) => due = due.min(draw(c, &g, 0.0).unwrap_or(f32::INFINITY)),
                        (None, Exit::Discard) => glyph::close(c, &g),
                        (None, Exit::Fresh) => glyph::undo(c, &g),
                        (None, Exit::Keep) => glyph::save(c, &g),
                    }
                    if *exit == Exit::Keep && changed && !crate::motion::reduce_motion() {
                        due = due.min(0.125);
                    }
                }
            }
        }
        // The figures: meter tabs, then the necks that join tab to key and key to key.
        let rim_w = (unit * 0.035).max(1.0);
        for (k, tab) in self.meter_tabs(origin, unit) {
            let glow = self.knobs[k].pulse.level;
            c.fill_rounded_rect(tab, tab.h * 0.45, fade(C_FACE));
            open_rim(c, tab, tab.h * 0.45, rim_w, fade(figure_rim(glow)), &joins);
        }
        for join in &joins {
            let glow = self.knobs[join.knob].pulse.level;
            neck(c, join, rim_w, fade(C_FACE), fade(figure_rim(glow)));
        }
        for (tick, lit) in self.meter_ticks(origin, unit) {
            c.fill_rect(tick, fade(if lit { theme.accent } else { C_TICK }));
        }
        for bar in self.pair_bars(origin, unit) {
            c.fill_rounded_rect(bar.track, bar.track.h * 0.5, fade(C_TICK));
            c.fill_rect(bar.home, fade(C_RIDGE));
            c.fill_rounded_rect(bar.marker, bar.marker.h * 0.5, fade(theme.accent));
        }
        // The name: after a press, or a moment's hover.
        let named = self.told.map(|(s, _)| s).or(self.hover.and_then(|(s, held)| (held >= HOVER_WAIT).then_some(s)));
        if let Some(slot) = named {
            if let Some(b) = self.bind_of(slot) {
                let r = self.cap_rect(&self.slots[slot], origin, unit);
                name_bubble(c, &self.spoken(b), r, area, theme, alpha);
            }
        }
        self.glyph_due.set(if crate::motion::reduce_motion() { f32::INFINITY } else { due });
    }

    // roadmap: each knob's meter, tinsel's way: one tick per step from the bottom end (left) to the top end (right),
    // spread across the top key's width; the default's tick stands taller; only the current step is lit (a pointer,
    // not a fill, so the default stays visible). On the full board they sit in the gap above the column's top key;
    // on a grid (no columns, no gap) along the home key's foot, short.
    fn meter_ticks(&self, origin: Vec2, unit: f32) -> Vec<(Rect, bool)> {
        let mut out = Vec::new();
        for b in &self.binds {
            let Role::Knob(k, which) = b.role else { continue };
            let want = if self.full_board() { KnobKey::Top } else { KnobKey::Home };
            if which != want || self.knobs[k].kind != KnobKind::Column {
                continue;
            }
            let Some(slot) = self.slots.iter().find(|s| s.pos == Some(b.pos)) else { continue };
            let knob = &self.knobs[k];
            let cap = self.cap_rect(slot, origin, unit);
            let n = knob.steps.min(24) as usize + 1;
            let (now, home) = (knob.mark_of(knob.var.get(), n), knob.mark_of(knob.home, n));
            let span = cap.w * 0.92;
            let pitch = span / n as f32;
            let (base, short, tall) = if self.full_board() {
                (cap.y - unit * 0.14, unit * 0.08, unit * 0.15) // inside the meter's tab
            } else {
                (cap.bottom() - cap.h * 0.06, cap.h * 0.06, cap.h * 0.11)
            };
            for i in 0..n {
                let h = if i == home { tall } else { short };
                let x = cap.center().x - span * 0.5 + pitch * (i as f32 + 0.5);
                out.push((Rect::new(x - pitch * 0.18, base - h, (pitch * 0.36).max(1.0), h), i == now));
            }
        }
        out
    }

    fn cap_of(&self, pos: KeyPos, origin: Vec2, unit: f32) -> Option<Rect> {
        self.slots.iter().find(|s| s.pos == Some(pos)).map(|s| self.cap_rect(s, origin, unit))
    }

    /// A knob's keys in their order (a column top to bottom, a pair left to right), as cap rects.
    fn figure_caps(&self, k: usize, origin: Vec2, unit: f32) -> Vec<Rect> {
        let order: &[KnobKey] = match self.knobs[k].kind {
            KnobKind::Column => &[KnobKey::Top, KnobKey::Home, KnobKey::Bottom],
            KnobKind::Pair => &[KnobKey::Bottom, KnobKey::Top],
        };
        order
            .iter()
            .filter_map(|w| self.binds.iter().find(|b| matches!(b.role, Role::Knob(kk, ww) if kk == k && ww == *w)))
            .filter_map(|b| self.cap_of(b.pos, origin, unit))
            .collect()
    }

    /// Each column knob's meter tab on the full board: a small rounded tab above its top key, holding the ticks.
    fn meter_tabs(&self, origin: Vec2, unit: f32) -> Vec<(usize, Rect)> {
        if !self.full_board() {
            return Vec::new();
        }
        (0..self.knobs.len())
            .filter(|&k| self.knobs[k].kind == KnobKind::Column)
            .filter_map(|k| {
                let top = *self.figure_caps(k, origin, unit).first()?;
                Some((k, Rect::new(top.x + top.w * 0.02, top.y - unit * 0.36, top.w * 0.96, unit * 0.26)))
            })
            .collect()
    }

    // roadmap: the necks. Within a figure, every two keys that meet across one gap (a column's rows, a pair's
    // neighbours, a tab and its key) are joined; keys a grid happens to place far apart are not (no neck could span
    // them honestly). `across`: the neck runs left-right (side-by-side keys) rather than up-down.
    fn joins(&self, origin: Vec2, unit: f32) -> Vec<Join> {
        let mut out = Vec::new();
        let tabs = self.meter_tabs(origin, unit);
        for k in 0..self.knobs.len() {
            let mut chain = self.figure_caps(k, origin, unit);
            if let Some((_, tab)) = tabs.iter().find(|(kk, _)| *kk == k) {
                chain.insert(0, *tab);
            }
            for w in chain.windows(2) {
                let (a, b) = (w[0], w[1]);
                let gap_down = b.y - a.bottom();
                let gap_across = b.x - a.right();
                let overlap_x = a.right().min(b.right()) - a.x.max(b.x);
                let overlap_y = a.bottom().min(b.bottom()) - a.y.max(b.y);
                let narrow = a.w.min(b.w).min(a.h).min(b.h);
                if (0.0..=unit * 0.2).contains(&gap_down) && overlap_x > unit * 0.3 {
                    let mid = (a.x.max(b.x) + a.right().min(b.right())) * 0.5;
                    out.push(Join::new(k, a, b, false, mid, narrow, gap_down, overlap_x, unit * 0.14));
                } else if (0.0..=unit * 0.2).contains(&gap_across) && overlap_y > unit * 0.3 {
                    if self.knobs[k].kind == KnobKind::Pair && a.bottom() == b.bottom() {
                        out.push(Join::floored(k, a, b, gap_across, unit * 0.14));
                    } else {
                        let mid = (a.y.max(b.y) + a.bottom().min(b.bottom())) * 0.5;
                        out.push(Join::new(k, a, b, true, mid, narrow, gap_across, overlap_y, unit * 0.14));
                    }
                }
            }
        }
        out
    }

    // roadmap: a pair's bar: a thin track along the feet of both keys (crossing the gap between them, which is what
    // makes them read as one), the default as a small upright tick, the value as a lit marker. The bar is
    // continuous (left end = left key's outer edge, right end = right key's).
    fn pair_bars(&self, origin: Vec2, unit: f32) -> Vec<PairBar> {
        let mut out = Vec::new();
        for (k, knob) in self.knobs.iter().enumerate() {
            if knob.kind != KnobKind::Pair {
                continue;
            }
            let key = |which: KnobKey| {
                self.binds.iter().find(|b| matches!(b.role, Role::Knob(kk, w) if kk == k && w == which)).map(|b| b.pos)
            };
            let (Some(l), Some(r)) = (key(KnobKey::Bottom).and_then(|p| self.cap_of(p, origin, unit)), key(KnobKey::Top).and_then(|p| self.cap_of(p, origin, unit))) else {
                continue;
            };
            let (x0, x1) = (l.x + l.w * 0.12, r.right() - r.w * 0.12);
            let y = l.bottom() - l.h * 0.17; // at the keys' feet, through the neck that joins them
            let th = (unit * 0.045).max(1.5);
            let span = knob.top.1 - knob.bottom.1;
            let at = |v: f32| x0 + (x1 - x0) * if span.abs() < f32::EPSILON { 0.5 } else { ((v - knob.bottom.1) / span).clamp(0.0, 1.0) };
            let (mw, mh) = (unit * 0.18, th * 2.4);
            out.push(PairBar {
                track: Rect::new(x0, y - th * 0.5, x1 - x0, th),
                home: Rect::new(at(knob.home) - th * 0.5, y - mh * 0.9, th, mh * 1.8),
                marker: Rect::new(at(knob.var.get()) - mw * 0.5, y - mh * 0.5, mw, mh),
            });
        }
        out
    }

    /// A tidy size for the overlay inside `viewport`: as wide as reads well, centred.
    pub(crate) fn overlay_rect(&self, viewport: Vec2) -> Rect {
        let e = self.extent();
        let max_w = (viewport.x - 48.0).max(80.0).min(68.0 * e.x * crate::text_size::hint_factor());
        let unit = (max_w / e.x).min((viewport.y - 48.0).max(60.0) / e.y);
        let (w, h) = (unit * e.x, unit * e.y);
        Rect::new((viewport.x - w) * 0.5, (viewport.y - h) * 0.5, w, h)
    }

    pub(crate) fn board_frame_in(&self) -> f32 {
        let moving = self.fx.iter().any(|f| !f.flash.is_settled() || !f.dull.is_settled())
            || self.knobs.iter().any(|k| !k.pulse.is_settled());
        let lit_moving = self.fx.iter().enumerate().any(|(i, f)| (f.ring - self.ring_target(i)).abs() > 0.01);
        let told = self.told.map_or(f32::INFINITY, |(_, left)| left);
        let hover = self.hover.map_or(f32::INFINITY, |(_, held)| if held < HOVER_WAIT { HOVER_WAIT - held } else { f32::INFINITY });
        if moving || lit_moving { 0.0 } else { told.min(hover).min(self.glyph_due.get()) }
    }

    /// How much of a key's outline should glow: a lit toggle all of it, a cycle its place in the series.
    fn ring_target(&self, slot: usize) -> f32 {
        match self.bind_of(slot).map(|b| &self.binds[b].role) {
            Some(Role::Toggle(v)) if v.get() => 1.0,
            Some(Role::Cycle(v, series)) if series.len() > 1 => place_in(series, v.get()) as f32 / (series.len() - 1) as f32,
            _ => 0.0,
        }
    }

    pub(crate) fn board_step(&mut self, dt: f32) {
        self.clock += dt;
        let ease = if crate::motion::reduce_motion() { 1.0 } else { 1.0 - (-12.0 * dt).exp() };
        for i in 0..self.fx.len() {
            let target = self.ring_target(i);
            let fx = &mut self.fx[i];
            fx.flash.step(dt);
            fx.dull.step(dt);
            fx.ring += (target - fx.ring) * ease;
        }
        for k in &mut self.knobs {
            k.pulse.step(dt);
        }
        if let Some((_, held)) = &mut self.hover {
            *held += dt;
        }
        if let Some((_, left)) = &mut self.told {
            *left -= dt;
            if *left <= 0.0 {
                self.told = None;
            }
        }
    }
}

/// A toggle's or cycle's value as a number (for Escape's snapshot); `None` for keys without one.
fn bind_value(role: &Role) -> Option<f32> {
    match role {
        Role::Toggle(v) => Some(if v.get() { 1.0 } else { 0.0 }),
        Role::Cycle(v, _) => Some(v.get()),
        _ => None,
    }
}

/// `.cap('T', …)`, `.cap(KeyPos::F(5), …)`: a key by its US-layout character or its position.
pub struct KeyPosArg(KeyPos);

impl From<char> for KeyPosArg {
    fn from(c: char) -> Self {
        KeyPosArg(KeyPos::of(c))
    }
}

impl From<KeyPos> for KeyPosArg {
    fn from(p: KeyPos) -> Self {
        KeyPosArg(p)
    }
}

/// Two keys of one figure meeting across a gap: the neck between them and the opening it makes in each rim.
struct Join {
    knob: usize,
    a: Rect,
    b: Rect,
    /// Side by side (the neck runs left-right) rather than one above the other.
    across: bool,
    /// The neck's axis, on the coordinate that runs along the gap.
    mid: f32,
    /// Half the neck's narrowest width.
    waist: f32,
    /// The fillet radius: half the gap, so the two fillets meet at the waist.
    fillet: f32,
    /// A pair's neck: flush with the keys' feet, so the floor runs straight across and the bar's bead slides
    /// through. Holds the keys' corner radius (their facing bottom corners are opened, squared off by the fill).
    floor: Option<f32>,
}

impl Join {
    // roadmap: the waist is 40 % of the narrower key, unless the keys overlap too little for that: staggered rows
    // (A sits ¼ key right of Q, Z ½ key right of A) leave a short shared edge, and the opening must stay on its
    // straight part, clear of both keys' rounded corners, or the rims would break mid-curve. So the opening's half
    // width is capped at half the overlap less most of a corner radius; the waist is what's left after the fillet.
    #[allow(clippy::too_many_arguments)]
    fn new(knob: usize, a: Rect, b: Rect, across: bool, mid: f32, narrow: f32, gap: f32, overlap: f32, round: f32) -> Self {
        let fillet = gap * 0.5;
        let room = (overlap * 0.5 - round * 0.8 - fillet).max(fillet * 0.5);
        Join { knob, a, b, across, mid, waist: (narrow * 0.2).min(room), fillet, floor: None }
    }

    // roadmap: a floored neck runs from the bottom of the keys up to 36 % of their height, clear of the bar at 17 %
    // and its bead. Its axis sits on the floor (`mid` = bottom) so the generic fillet formula gives the upper side
    // (sign −1, opening top = bottom − waist − fillet); the lower side is the floor itself, a straight line from the
    // start of one key's corner arc to the start of the other's.
    fn floored(knob: usize, a: Rect, b: Rect, gap: f32, round: f32) -> Self {
        let fillet = gap * 0.5;
        let waist = a.h * 0.36 - fillet;
        Join { knob, a, b, across: true, mid: a.bottom(), waist, fillet, floor: Some(round) }
    }

    /// Half the opening the neck makes in each key's rim.
    fn half_open(&self) -> f32 {
        self.waist + self.fillet
    }

    /// Whether `p`, a point on `r`'s rim, lies in an opening this neck makes there.
    fn opens(&self, r: Rect, p: Vec2) -> bool {
        let near = |u: f32, v: f32| (u - v).abs() < 0.75;
        if let Some(round) = self.floor {
            // The facing side below the opening's top, the corner arc, and the corner's start along the floor.
            let top = self.mid - self.half_open();
            let facing = if r == self.a {
                p.x > r.right() - round - 0.75
            } else if r == self.b {
                p.x < r.x + round + 0.75
            } else {
                false
            };
            return facing && p.y > top;
        }
        let (edge_hit, along) = if self.across {
            ((r == self.a && near(p.x, r.right())) || (r == self.b && near(p.x, r.x)), p.y)
        } else {
            ((r == self.a && near(p.y, r.bottom())) || (r == self.b && near(p.y, r.y)), p.x)
        };
        edge_hit && (along - self.mid).abs() < self.half_open()
    }
}

/// A figure's outline colour, brightening for a moment after any of its keys is pressed.
fn figure_rim(glow: f32) -> [f32; 4] {
    let mut rim = C_RIM;
    for k in 0..3 {
        rim[k] += (C_FIGURE[k] - rim[k]) * glow;
    }
    rim
}

// roadmap: a rounded rect's rim with gaps where necks join it. Walk the full outline (from `ring_points`), cut into
// short steps so a straight edge can break mid-way, and stroke each run of points that no opening claims.
fn open_rim(c: &mut dyn Canvas, r: Rect, round: f32, w: f32, col: [f32; 4], joins: &[Join]) {
    let path = ring_points(r, round, 1.0);
    let step = 1.5_f32;
    let mut run: Vec<Vec2> = Vec::new();
    let mut flush = |run: &mut Vec<Vec2>| {
        if run.len() > 1 {
            c.stroke_polyline(run, w, col);
        }
        run.clear();
    };
    for seg in path.windows(2) {
        let (p, q) = (seg[0], seg[1]);
        let n = ((q.x - p.x).hypot(q.y - p.y) / step).ceil().max(1.0) as usize;
        for i in 0..n {
            let t = i as f32 / n as f32;
            let pt = Vec2::new(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t);
            if joins.iter().any(|j| j.opens(r, pt)) {
                flush(&mut run);
            } else {
                run.push(pt);
            }
        }
    }
    if let Some(last) = path.last() {
        run.push(*last);
    }
    flush(&mut run);
}

// roadmap: the neck between two keys, as two kissing rounded rectangles. Across the gap, `d` is the distance to the
// nearer key's edge (0 at either edge, half the gap in the middle). Each side is a quarter-circle fillet of radius
// `fillet` = half the gap, tangent to the key's edge where it leaves it and running straight across the waist:
// offset(d) = waist + fillet − √(fillet² − (fillet − d)²). The fill spans edge to edge (a hair into each key, to
// close the seam); the two sides are stroked like the rims, which are left open across the neck.
fn neck(c: &mut dyn Canvas, j: &Join, rim_w: f32, face: [f32; 4], rim: [f32; 4]) {
    let (lo, hi) = if j.across { (j.a.right(), j.b.x) } else { (j.a.bottom(), j.b.y) };
    let f = j.fillet.max(0.5);
    let point = |along: f32, side: f32| if j.across { Vec2::new(along, side) } else { Vec2::new(side, along) };
    let side = |sign: f32| -> Vec<Vec2> {
        (0..=12)
            .map(|i| {
                let along = lo + (hi - lo) * i as f32 / 12.0;
                let d = (along - lo).min(hi - along).clamp(0.0, f);
                let off = j.waist + f - (f * f - (f - d) * (f - d)).max(0.0).sqrt();
                point(along, j.mid + sign * off)
            })
            .collect()
    };
    if let Some(round) = j.floor {
        let upper = side(-1.0);
        let floor = j.a.bottom();
        let (x0, x1) = (j.a.right() - round, j.b.x + round);
        let mut outline = vec![Vec2::new(x0, upper[0].y)];
        outline.extend(upper.iter().copied());
        outline.push(Vec2::new(x1, upper[upper.len() - 1].y));
        outline.push(Vec2::new(x1, floor));
        outline.push(Vec2::new(x0, floor));
        c.fill_path(&glyph::poly_path(&outline, true), lyon::tessellation::FillRule::NonZero, face);
        c.stroke_polyline(&upper, rim_w, rim);
        c.stroke_polyline(&[Vec2::new(x0, floor), Vec2::new(x1, floor)], rim_w, rim);
        return;
    }
    let (l, r) = (side(-1.0), side(1.0));
    let seam = 0.6;
    let mut outline = vec![point(lo - seam, j.mid - j.half_open())];
    outline.extend(l.iter().copied());
    outline.push(point(hi + seam, j.mid - j.half_open()));
    outline.push(point(hi + seam, j.mid + j.half_open()));
    outline.extend(r.iter().rev().copied());
    outline.push(point(lo - seam, j.mid + j.half_open()));
    c.fill_path(&glyph::poly_path(&outline, true), lyon::tessellation::FillRule::NonZero, face);
    c.stroke_polyline(&l, rim_w, rim);
    c.stroke_polyline(&r, rim_w, rim);
}

/// A pair's bar: its track, the default's tick, the value's marker.
struct PairBar {
    track: Rect,
    home: Rect,
    marker: Rect,
}

// roadmap: the first `f` (0..1) of a rounded rectangle's outline, clockwise from the top centre: walk the
// perimeter as top-right half edge, corner arc, right edge, arc, bottom edge, arc, left edge, arc, top-left half
// edge, sampling each arc in eight steps, and stop at f × the total length. Half lit = the right half.
fn ring_points(r: Rect, round: f32, f: f32) -> Vec<Vec2> {
    let rr = round.min(r.w * 0.5).min(r.h * 0.5);
    let (cx, top, right, bottom, left) = (r.center().x, r.y, r.right(), r.bottom(), r.x);
    let mut path: Vec<Vec2> = vec![Vec2::new(cx, top), Vec2::new(right - rr, top)];
    let arc = |path: &mut Vec<Vec2>, c: Vec2, from: f32| {
        for i in 1..=8 {
            let a = (from + 90.0 * i as f32 / 8.0).to_radians();
            path.push(Vec2::new(c.x + rr * a.cos(), c.y + rr * a.sin()));
        }
    };
    arc(&mut path, Vec2::new(right - rr, top + rr), -90.0);
    path.push(Vec2::new(right, bottom - rr));
    arc(&mut path, Vec2::new(right - rr, bottom - rr), 0.0);
    path.push(Vec2::new(left + rr, bottom));
    arc(&mut path, Vec2::new(left + rr, bottom - rr), 90.0);
    path.push(Vec2::new(left, top + rr));
    arc(&mut path, Vec2::new(left + rr, top + rr), 180.0);
    path.push(Vec2::new(cx, top));
    let dist = |a: Vec2, b: Vec2| (b.x - a.x).hypot(b.y - a.y);
    let total: f32 = path.windows(2).map(|w| dist(w[0], w[1])).sum();
    let mut left_to_go = total * f.clamp(0.0, 1.0);
    let mut out = vec![path[0]];
    for w in path.windows(2) {
        let len = dist(w[0], w[1]);
        if len >= left_to_go {
            let t = left_to_go / len.max(1e-6);
            out.push(Vec2::new(w[0].x + (w[1].x - w[0].x) * t, w[0].y + (w[1].y - w[0].y) * t));
            break;
        }
        out.push(w[1]);
        left_to_go -= len;
    }
    out
}

// roadmap: the inverted-L outline. `top` spans the full width; `foot` hangs below it, flush with its right edge and
// narrower on the left. Six corners clockwise from the top left; the one where the foot steps in is concave.
fn ell_outline(top: Rect, foot: Rect) -> Vec<Vec2> {
    vec![
        Vec2::new(top.x, top.y),
        Vec2::new(top.right(), top.y),
        Vec2::new(top.right(), foot.bottom()),
        Vec2::new(foot.x, foot.bottom()),
        Vec2::new(foot.x, top.bottom()),
        Vec2::new(top.x, top.bottom()),
    ]
}

// roadmap: rounding a right-angled polygon's corners. Each corner becomes a quadratic curve from `r` before it to `r`
// after it along its two edges, with the corner itself as the control point; convex and concave corners alike (a
// quadratic isn't a true circle, but at key sizes nobody can tell). `r` is clipped to half of each edge it uses.
fn rounded_corners(pts: &[Vec2], r: f32) -> Vec<Vec2> {
    let n = pts.len();
    let mut out = Vec::with_capacity(n * 7);
    for i in 0..n {
        let (prev, p, next) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let toward = |q: Vec2| {
            let (dx, dy) = (q.x - p.x, q.y - p.y);
            let len = dx.hypot(dy).max(1e-6);
            let k = r.min(len * 0.5) / len;
            Vec2::new(p.x + dx * k, p.y + dy * k)
        };
        let (a, b) = (toward(prev), toward(next));
        for j in 0..=6 {
            let t = j as f32 / 6.0;
            let u = 1.0 - t;
            out.push(Vec2::new(u * u * a.x + 2.0 * u * t * p.x + t * t * b.x, u * u * a.y + 2.0 * u * t * p.y + t * t * b.y));
        }
    }
    out
}

/// A value as a person reads it: whole numbers plain, others to two places.
fn trim(v: f32) -> String {
    if (v - v.round()).abs() < 1e-4 { format!("{}", v.round() as i64) } else { format!("{v:.2}").trim_end_matches('0').to_string() }
}

/// A knob without a glyph of its own: a chevron toward its end.
fn chevron(c: &mut dyn Canvas, r: Rect, up: bool, col: [f32; 4]) {
    let (cx, cy, s) = (r.center().x, r.center().y, r.min_dim() * 0.28);
    let dy = if up { -s * 0.5 } else { s * 0.5 };
    let w = (r.min_dim() * 0.08).max(1.5);
    c.stroke_line(Vec2::new(cx - s, cy - dy), Vec2::new(cx, cy + dy), w, col);
    c.stroke_line(Vec2::new(cx, cy + dy), Vec2::new(cx + s, cy - dy), w, col);
}

/// A key's name in a small bubble above it (below, if there's no room above), kept inside `area`.
fn name_bubble(c: &mut dyn Canvas, text: &str, cap: Rect, area: Rect, theme: &Theme, alpha: f32) {
    let size = c.measure_text(FontRole::Ui, text, TEXT_NORMAL);
    let (w, h) = (size.x + 16.0, size.y + 10.0);
    let above = cap.y - h - 8.0 >= area.y - 40.0;
    let y = if above { cap.y - h - 8.0 } else { cap.bottom() + 8.0 };
    let x = (cap.center().x - w * 0.5).clamp(area.x - 20.0, area.right() + 20.0 - w);
    let pill = Rect::new(x, y, w, h);
    let paper = [theme.sheet[0].max(0.9), theme.sheet[1].max(0.9), theme.sheet[2].max(0.88), 0.97 * alpha];
    let ink = [0.12, 0.13, 0.16, alpha];
    c.fill_rounded_rect(pill, h * 0.5, paper);
    let tip_x = cap.center().x.clamp(pill.x + 10.0, pill.right() - 10.0);
    let (base, tip) = if above { (pill.bottom(), cap.y - 2.0) } else { (pill.y, cap.bottom() + 2.0) };
    let tail = glyph::poly_path(&[Vec2::new(tip_x - 6.0, base), Vec2::new(tip_x + 6.0, base), Vec2::new(tip_x, tip)], true);
    c.fill_path(&tail, lyon::tessellation::FillRule::NonZero, paper);
    c.text(FontRole::Ui, text, pill.center(), TEXT_NORMAL, ink, Align::Center);
}

impl Piece for Keyboard {
    fn title(&self) -> &str {
        &self.title
    }

    fn describe(&self) -> crate::describe::Description {
        let keys: Vec<String> = (0..self.binds.len()).map(|b| self.spoken(b)).collect();
        crate::describe::Description::new(crate::describe::Role::Group, self.title.clone()).value(keys.join("; "))
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        let e = self.extent();
        match fold {
            Fold::Open => Vec2::new(e.x * 40.0 + 20.0, e.y * 40.0 + 36.0),
            Fold::Compact => Vec2::new(e.x * 26.0 + 12.0, e.y * 26.0 + 12.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn wants_keyboard(&self) -> bool {
        self.engaged
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        let area = board_area(rect, fold);
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if !matches!(fold, Fold::Open | Fold::Compact) {
                    return Touch::UNFOLD;
                }
                if !self.engaged {
                    self.engaged = true;
                    self.on_open();
                }
                self.board_input(ev, area)
            }
            Event::PointerDown(_) => {
                self.engaged = false;
                Touch::NONE
            }
            Event::PointerMove(p) if rect.contains(p) => self.board_input(ev, area),
            Event::PointerMove(_) => {
                self.hover = None;
                Touch::NONE
            }
            Event::KeyAt { .. } if self.engaged => {
                let t = self.board_input(ev, area);
                self.close_asked = false; // as a piece, closing just lets go (done in press)
                t
            }
            Event::Key(Key::Escape) if self.engaged => {
                self.engaged = false;
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        self.board_frame_in()
    }

    fn step(&mut self, dt: f32) {
        self.board_step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        match fold {
            Fold::Open | Fold::Compact => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                if self.engaged {
                    c.stroke_rounded_rect(rect.inset(1.5, 1.5), theme.radius, 2.4, theme.accent);
                }
                if fold == Fold::Open {
                    let title = crate::text_size::fit_width(c, FontRole::Ui, &self.title, TEXT_LARGE, rect.w - 24.0);
                    c.text(FontRole::Ui, &title, Vec2::new(rect.x + 12.0, rect.y + 15.0), TEXT_LARGE, theme.accent, Align::Left);
                }
                self.draw_board(c, board_area(rect, fold), theme, 1.0);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                let side = rect.min_dim() * 0.62;
                let g = GlyphCtx {
                    rect: Rect::new(rect.center().x - side * 0.5, rect.center().y - side * 0.5, side, side),
                    state: 0,
                    states: 1,
                    smooth: 0.0,
                    t: 0.0,
                    flash: 0.0,
                    theme,
                    accent: theme.accent,
                };
                glyph::compute(c, &g);
            }
            Fold::Pip => c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), theme.ink_muted),
        }
    }
}

fn board_area(rect: Rect, fold: Fold) -> Rect {
    match fold {
        Fold::Open => Rect::new(rect.x + 10.0, rect.y + 28.0, (rect.w - 20.0).max(1.0), (rect.h - 38.0).max(1.0)),
        _ => rect.inset(6.0, 6.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch() -> (Keyboard, Var<f32>, Var<bool>) {
        let leaves = Var::new(5.0_f32);
        let big_max = Var::new(false);
        let k = Keyboard::ansi("Patch")
            .toggle('1', "Big Max", big_max.clone())
            .knob('Q', "Leaves", leaves.clone())
            .top("More leaves", 12.0)
            .bottom("Fewer leaves", 2.0)
            .home(5.0)
            .steps(10)
            .cap('T', "Faster", "faster")
            .standard_exits();
        (k, leaves, big_max)
    }

    #[test]
    fn a_knob_column_steps_toward_its_named_ends_and_home_snaps_back() {
        let (mut k, leaves, _) = patch();
        k.on_open();
        k.press_pos(KeyPos::of('Q'));
        assert_eq!(leaves.get(), 6.0, "the top key heads for the top end (12), a step of 1");
        k.press_pos(KeyPos::of('Z'));
        k.press_pos(KeyPos::of('Z'));
        assert_eq!(leaves.get(), 4.0);
        k.press_pos(KeyPos::of('A'));
        assert_eq!(leaves.get(), 5.0, "home");
        for _ in 0..20 {
            k.press_pos(KeyPos::of('Q'));
        }
        assert_eq!(leaves.get(), 12.0, "stops at the end");
        let slot = k.slots.iter().position(|s| s.pos == Some(KeyPos::of('q'))).unwrap();
        k.fx[slot].dull = Impulse::new(5.0);
        k.press_pos(KeyPos::of('Q'));
        assert!(k.fx[slot].dull.level > 0.9, "already at the top: a dull pulse, not a flash");
    }

    #[test]
    fn escape_puts_everything_back_and_enter_keeps() {
        let (mut k, leaves, big_max) = patch();
        let out = k.handle();
        k.on_open();
        k.press_pos(KeyPos::of('1'));
        k.press_pos(KeyPos::of('Q'));
        assert!(big_max.get() && leaves.get() == 6.0 && k.changed());
        k.press_pos(KeyPos::Escape);
        assert!(!big_max.get() && leaves.get() == 5.0, "back as it was");
        assert_eq!(out.take(), Some(KeyboardMsg::Discarded));
        assert!(k.take_close());
        k.on_open();
        k.press_pos(KeyPos::of('Q'));
        k.press_pos(KeyPos::Enter);
        assert_eq!(out.take(), Some(KeyboardMsg::Kept));
        assert_eq!(leaves.get(), 6.0, "kept");
        assert!(!k.changed(), "what's kept is the new starting point");
    }

    #[test]
    fn commands_reach_the_app_and_waiting_keys_pulse() {
        let (mut k, _, _) = patch();
        let out = k.handle();
        k.press_pos(KeyPos::of('T'));
        assert_eq!(out.take(), Some(KeyboardMsg::Command("faster".into())));
        let g = k.slots.iter().position(|s| s.pos == Some(KeyPos::of('g'))).unwrap();
        assert_eq!(k.press_pos(KeyPos::of('G')), Touch::CONSUMED, "an unbound key on the board is still the board's");
        assert!(k.fx[g].dull.level > 0.9);
        assert_eq!(out.take(), None);
        assert_eq!(k.press_pos(KeyPos::F(13)), Touch::NONE, "not on the board: not ours");
        k.press_pos(KeyPos::Delete);
        assert_eq!(out.take(), Some(KeyboardMsg::Fresh), "forward Delete = the Mac's delete");
    }

    #[test]
    fn keys_have_names_that_say_their_values() {
        let (k, _, _) = patch();
        let names: Vec<String> = (0..k.binds.len()).map(|b| k.spoken(b)).collect();
        assert!(names.contains(&"Leaves, More leaves: 5".to_string()), "{names:?}");
        assert!(names.contains(&"Leaves: 5 (back to 5)".to_string()));
        assert!(names.contains(&"Big Max: off".to_string()));
    }

    #[test]
    fn animated_glyphs_ask_for_frames_and_still_ones_dont() {
        fn candle(_: &mut dyn Canvas, _: &GlyphCtx<'_>, _: f32) -> Option<f32> {
            Some(1.0 / 30.0)
        }
        let mut text = crate::text::TextEngine::new();
        let theme = Theme::default();
        let still = Keyboard::grid("Pad", 4).cap('T', "Save", "save").glyph(glyph::save);
        let lit = Keyboard::grid("Pad", 4).cap('T', "Lantern", "lantern").glyph(candle);
        for (k, want) in [(still, f32::INFINITY), (lit, 1.0 / 30.0)] {
            let mut c = crate::canvas::MeshCanvas::with_text_scale(Vec2::new(400.0, 400.0), &mut text, 1.0);
            k.draw(&mut c, Rect::new(0.0, 0.0, 300.0, 200.0), Fold::Open, &theme);
            assert_eq!(k.next_frame_in(), want);
        }
    }

    #[test]
    fn a_knobs_meter_sits_above_its_column_points_at_now_and_marks_home() {
        let (mut k, _, _) = patch();
        let (origin, unit) = k.fit(Rect::new(0.0, 0.0, 1500.0, 665.0));
        let one = k.slots.iter().find(|s| s.pos == Some(KeyPos::of('1'))).unwrap();
        let q = k.slots.iter().find(|s| s.pos == Some(KeyPos::of('q'))).unwrap();
        let (one_r, q_r) = (k.cap_rect(one, origin, unit), k.cap_rect(q, origin, unit));
        let ticks = k.meter_ticks(origin, unit);
        assert_eq!(ticks.len(), 11, "ten steps: eleven ticks");
        for (t, _) in &ticks {
            assert!(t.y > one_r.bottom() && t.bottom() < q_r.y, "in the gap, touching neither row: {t:?}");
            assert!(t.x >= q_r.x && t.right() <= q_r.right(), "across Q's width");
        }
        let lit: Vec<usize> = ticks.iter().enumerate().filter(|(_, (_, on))| *on).map(|(i, _)| i).collect();
        assert_eq!(lit, vec![3], "5 leaves on a 2..12 knob: step 3 lit, and only it");
        let tallest = ticks.iter().enumerate().max_by(|a, b| a.1 .0.h.total_cmp(&b.1 .0.h)).unwrap().0;
        assert_eq!(tallest, 3, "home (5) stands taller");
        k.press_pos(KeyPos::of('Q'));
        let ticks = k.meter_ticks(origin, unit);
        assert!(ticks[4].1 && !ticks[3].1, "the pointer moved; home still marked: {}", ticks[3].0.h > ticks[4].0.h);
    }

    #[test]
    fn a_cycle_steps_round_its_series_shift_steps_back_and_its_outline_fills() {
        let wind = Var::new(0.0_f32);
        let mut k = Keyboard::ansi("Weather").cycle('G', "Wind", wind.clone(), &[0.0, 0.25, 0.5, 0.75, 1.0]).standard_exits();
        let g = k.slots.iter().position(|s| s.pos == Some(KeyPos::of('g'))).unwrap();
        k.on_open();
        k.press_pos(KeyPos::of('G'));
        k.press_pos(KeyPos::of('G'));
        assert_eq!(wind.get(), 0.5);
        assert_eq!(k.ring_target(g), 0.5, "half way through the series: half the outline");
        k.press_pos_shifted(KeyPos::of('g'), true);
        assert_eq!(wind.get(), 0.25, "Shift steps back");
        for _ in 0..3 {
            k.press_pos(KeyPos::of('G'));
        }
        assert_eq!(wind.get(), 1.0, "0.25 → 0.5 → 0.75 → 1");
        k.press_pos(KeyPos::of('G'));
        assert_eq!(wind.get(), 0.0, "wraps round to the start");
        k.press_pos_shifted(KeyPos::of('g'), true);
        assert_eq!(wind.get(), 1.0, "and back round the other way");
        assert!(k.spoken(0).starts_with("Wind: 1 (5 of 5)"), "{}", k.spoken(0));
        k.press_pos(KeyPos::Escape);
        assert_eq!(wind.get(), 0.0, "Escape puts a cycle back too");
    }

    #[test]
    fn a_ring_runs_clockwise_from_the_top_centre() {
        let r = Rect::new(0.0, 0.0, 100.0, 100.0);
        let half = ring_points(r, 10.0, 0.5);
        let (start, end) = (half[0], *half.last().unwrap());
        assert!((start.x - 50.0).abs() < 0.01 && start.y.abs() < 0.01, "starts at the top centre: {start:?}");
        assert!((end.x - 50.0).abs() < 0.5 && (end.y - 100.0).abs() < 0.5, "half: down the right side to the bottom centre {end:?}");
        assert!(half.iter().all(|p| p.x >= 49.9), "only the right half");
        let quarter = *ring_points(r, 10.0, 0.25).last().unwrap();
        assert!((quarter.x - 100.0).abs() < 0.5 && (quarter.y - 50.0).abs() < 0.5, "a quarter: the middle of the right side {quarter:?}");
    }

    #[test]
    fn a_pair_is_two_neighbours_with_a_bar_and_named_ends() {
        let rain = Var::new(2.0_f32);
        let mut k = Keyboard::ansi("Weather").pair('H', 'J', "Rain", rain.clone()).left("Dry", 0.0).right("Wet", 10.0).steps(10);
        k.press_pos(KeyPos::of('J'));
        assert_eq!(rain.get(), 3.0);
        k.press_pos(KeyPos::of('H'));
        k.press_pos(KeyPos::of('H'));
        assert_eq!(rain.get(), 1.0);
        let (origin, unit) = k.fit(Rect::new(0.0, 0.0, 1500.0, 665.0));
        let bars = k.pair_bars(origin, unit);
        assert_eq!(bars.len(), 1);
        let (h, j) = (k.cap_of(KeyPos::of('h'), origin, unit).unwrap(), k.cap_of(KeyPos::of('j'), origin, unit).unwrap());
        assert!(bars[0].track.x < h.right() && bars[0].track.right() > j.x, "the bar crosses the gap: it links them");
        assert!(bars[0].marker.center().x < h.right(), "1 of 0..10: the marker sits under the left key");
        assert!(k.meter_ticks(origin, unit).is_empty(), "a pair has a bar, not a column meter");
        let joins = k.joins(origin, unit);
        assert_eq!(joins.len(), 1, "one neck joins them");
        assert!(joins[0].across, "side by side");
        let top = joins[0].mid - joins[0].half_open();
        assert!(joins[0].floor.is_some() && joins[0].mid == h.bottom(), "a pair's neck sits on the keys' floor");
        assert!(bars[0].marker.y > top, "so the bead slides through it, under the neck's top");
        assert!(k.spoken(0).contains("Rain, Dry: 1"), "{}", k.spoken(0));
    }

    #[test]
    #[should_panic(expected = "side by side")]
    fn a_pair_must_be_neighbours() {
        let _ = Keyboard::ansi("Weather").pair('H', 'K', "Rain", Var::new(0.0));
    }

    #[test]
    fn a_column_is_one_figure_tab_to_foot_and_glyphs_follow_the_step() {
        let (k, _, _) = patch();
        let (origin, unit) = k.fit(Rect::new(0.0, 0.0, 1500.0, 665.0));
        let q = k.cap_of(KeyPos::of('q'), origin, unit).unwrap();
        let tabs = k.meter_tabs(origin, unit);
        assert_eq!(tabs.len(), 1, "one meter tab, budding off Q");
        let tab = tabs[0].1;
        assert!(tab.bottom() < q.y && tab.bottom() > q.y - unit * 0.2, "just above Q, across one small gap");
        for (tick, _) in k.meter_ticks(origin, unit) {
            assert!(tick.y >= tab.y && tick.bottom() <= tab.bottom() + 0.5, "ticks live inside the tab");
        }
        let joins = k.joins(origin, unit);
        assert_eq!(joins.len(), 3, "tab-Q, Q-A, A-Z");
        assert!(joins.iter().all(|j| !j.across), "a column joins up and down");
        assert!(joins[0].a == tab && joins[0].b == q);
        // Grid boards have no tab; keys a grid places apart are not joined.
        let far = Keyboard::grid("Pad", 4).knob('Q', "Far", Var::new(0.5));
        let (o, u) = far.fit(Rect::new(0.0, 0.0, 400.0, 300.0));
        assert!(far.meter_tabs(o, u).is_empty());

        fn draws(n: f32) -> impl Fn(&mut dyn Canvas, &GlyphCtx<'_>, f32) -> Option<f32> {
            move |_, _, _| Some(n) // each look asks for a different frame time, so we can tell which drew
        }
        let speed = Var::new(1.0_f32);
        let k = Keyboard::grid("Pad", 4).cycle('F', "Speed", speed.clone(), &[1.0, 2.0, 4.0]).glyphs([draws(1.0), draws(2.0), draws(3.0)]);
        let mut text = crate::text::TextEngine::new();
        let theme = Theme::default();
        for (v, want) in [(1.0, 1.0), (4.0, 3.0)] {
            speed.set(v);
            let mut c = crate::canvas::MeshCanvas::with_text_scale(Vec2::new(400.0, 400.0), &mut text, 1.0);
            k.draw_board(&mut c, Rect::new(0.0, 0.0, 300.0, 100.0), &theme, 1.0);
            assert_eq!(k.glyph_due.get(), want, "speed {v}: its own look");
        }
    }

    #[test]
    fn iso_has_an_l_shaped_enter_the_hash_key_and_the_extra_key_by_shift() {
        let leaves = Var::new(5.0_f32);
        let mut k = Keyboard::iso("Patch").knob('Q', "Leaves", leaves.clone()).top("More", 12.0).bottom("Fewer", 2.0).steps(10).standard_exits().pair('H', 'J', "Rain", Var::new(2.0));
        let (origin, unit) = k.fit(Rect::new(0.0, 0.0, 1500.0, 665.0));
        let area = Rect::new(0.0, 0.0, 1500.0, 665.0);
        let at = |k: &Keyboard, p: KeyPos| k.slots.iter().find(|s| s.pos == Some(p)).copied().unwrap();
        let (enter, hash, apos, extra, z) =
            (at(&k, KeyPos::Enter), at(&k, KeyPos::Char('\\')), at(&k, KeyPos::Char('\'')), at(&k, KeyPos::IntlBackslash), at(&k, KeyPos::of('z')));
        assert!(enter.foot.is_some(), "ISO Enter spans two rows");
        assert_eq!(hash.y, apos.y, "the key left of Enter sits on the home row, after '");
        assert!((hash.x - (apos.x + apos.w)).abs() < 1e-3);
        assert!(extra.y == z.y && (extra.x + extra.w - z.x).abs() < 1e-3, "the extra key sits between short Shift and Z");
        // A click on Enter's foot (the home-row part) is Enter, and the hash key next to it keeps its own clicks.
        let foot = k.foot_rect(&enter, origin, unit).unwrap();
        let below = Vec2::new(foot.center().x, foot.bottom() - unit * 0.2);
        assert_eq!(k.slot_at(area, below).map(|i| k.slots[i].pos), Some(Some(KeyPos::Enter)));
        let hash_r = k.cap_rect(&hash, origin, unit);
        assert_eq!(k.slot_at(area, hash_r.center()).map(|i| k.slots[i].pos), Some(Some(KeyPos::Char('\\'))));
        // Bindings are by place: Q is Q, Enter still keeps.
        k.press_pos(KeyPos::of('Q'));
        assert_eq!(leaves.get(), 6.0);
        k.press_pos(KeyPos::Enter);
        assert!(k.take_close());
        assert_eq!(Keyboard::ansi("x").slots.iter().filter(|s| s.foot.is_some()).count(), 0, "ANSI's Enter is one row");
    }

}
