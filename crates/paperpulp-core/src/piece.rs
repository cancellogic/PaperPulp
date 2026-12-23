//! Core UI traits: `Fold` paper LOD, `Piece` instruments, `Event`, `Theme`, and `PulpHost`.

use crate::canvas::{Canvas, DrawList};
use crate::geom::{Rect, Vec2};
use crate::radial::RadialRequest;
use crate::var::Var;

/// Paper folding level-of-detail assigned to every `Piece` based on its actual rectangle.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Fold {
    /// Full analogue instrument with labels, ticks, and fine controls.
    Open,
    /// Slimmed-down direct control (still 100% interactive, no scrolling).
    Compact,
    /// Narrow tactile folder spine (icon/title + live value pip; click to unfold or scrub).
    Spine,
    /// Extreme scrunch fallback (e.g. 12px tall strip): live status indicator pip only.
    Pip,
}

impl Fold {
    pub fn from_rect(r: Rect, open: Vec2, compact: Vec2, spine: Vec2) -> Self {
        if r.w >= open.x && r.h >= open.y {
            Self::Open
        } else if r.w >= compact.x && r.h >= compact.y {
            Self::Compact
        } else if r.w >= spine.x && r.h >= spine.y {
            Self::Spine
        } else {
            Self::Pip
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Key {
    Enter,
    Escape,
    Space,
    Left,
    Right,
    Up,
    Down,
    Tab,
    /// Shift+Tab: focus moves backwards.
    BackTab,
    Backspace,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Open or close the reader's preferences (Cmd+, on macOS, Ctrl+, elsewhere).
    Preferences,
    /// Read the focused piece aloud, or stop reading (Cmd/Ctrl+Shift+R).
    ReadAloud,
    Char(char),
}

/// A key by where it sits, not what it types. Named after the US layout (the W3C "code" names), so
/// `KeyPos::Char('q')` is the key left of W on every layout: A on AZERTY, ' on Dvorak. A glyph keyboard binds
/// positions, so its columns and rows keep their shape whatever the reader's layout.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum KeyPos {
    /// A key that types a character on the US layout, named by that character, unshifted and lowercase:
    /// 'a'..='z', '0'..='9', and ` - = [ ] \ ; ' , . /
    Char(char),
    Escape,
    Tab,
    Enter,
    Backspace,
    Delete,
    Space,
    /// F1 to F12.
    F(u8),
    /// The ISO key between left Shift and Z (no US key there; "IntlBackslash" to the W3C). On ISO boards the key left
    /// of Enter is `Char('\\')`, the same physical code as the US backslash.
    IntlBackslash,
}

impl KeyPos {
    /// The position named by its US-layout character, any case: `KeyPos::of('Q') == KeyPos::Char('q')`.
    pub fn of(ch: char) -> Self {
        KeyPos::Char(ch.to_ascii_lowercase())
    }
}

#[derive(Copy, Clone, Debug)]
pub enum Event {
    PointerDown(Vec2),
    PointerMove(Vec2),
    PointerUp(Vec2),
    Scroll(Vec2, f32),
    Key(Key),
    /// Where the key just pressed sits (sent just before its `Key`, never with Cmd / Ctrl / Alt held). A piece that
    /// takes it (a glyph keyboard that is open or engaged) makes the desk drop the `Key` that follows, so pressing Q
    /// on the board doesn't also type a "q" elsewhere. `shift`: Shift was held (a glyph keyboard steps backward).
    /// Everything else can ignore it.
    KeyAt { pos: KeyPos, shift: bool },
}

/// Immediate same-frame return value from `Piece::input`.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct Touch {
    /// Event was handled by this piece (stop propagation).
    pub consumed: bool,
    /// Underlying value changed on this frame.
    pub changed: bool,
    /// Folded spine was tapped and wants the enclosing `Accordion` / `Pocket` to unfold it.
    pub unfold: bool,
}

impl Touch {
    pub const NONE: Self = Self { consumed: false, changed: false, unfold: false };
    pub const CONSUMED: Self = Self { consumed: true, changed: false, unfold: false };
    pub const CHANGED: Self = Self { consumed: true, changed: true, unfold: false };
    pub const UNFOLD: Self = Self { consumed: true, changed: false, unfold: true };
}

/// Warm craft-paper & studio-hardware default palette (linear RGBA).
#[derive(Copy, Clone, Debug)]
pub struct Theme {
    pub desk: [f32; 4],
    pub sheet: [f32; 4],
    pub spine: [f32; 4],
    pub pocket: [f32; 4],
    pub track: [f32; 4],
    pub rim: [f32; 4],
    pub ink: [f32; 4],
    pub ink_muted: [f32; 4],
    pub accent: [f32; 4],
    pub brass: [f32; 4],
    pub radius: f32,
    /// The reader's text size (Cmd/Ctrl + and −, 0 to reset), a multiplier on the whole type scale
    /// (`text_size`), 0.5..=2.5.
    pub text_scale: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            desk: [0.06, 0.07, 0.10, 1.0],      // deep blue-hour desk mat
            sheet: [0.13, 0.14, 0.18, 0.96],    // dark warm slate paper
            spine: [0.17, 0.19, 0.24, 0.96],    // folded spine edge
            pocket: [0.11, 0.13, 0.17, 0.98],   // tucked pocket folder
            track: [0.08, 0.09, 0.12, 1.0],     // recessed control groove
            rim: [0.30, 0.34, 0.42, 0.92],      // subtle bevel edge
            ink: [0.90, 0.89, 0.85, 1.0],       // warm paper-white ink
            ink_muted: [0.58, 0.60, 0.65, 1.0], // secondary legends
            accent: [0.98, 0.62, 0.18, 1.0],    // warm amber indicator
            brass: [0.78, 0.64, 0.36, 1.0],     // analogue dial brass
            radius: 10.0,
            text_scale: 1.0,
        }
    }
}

/// Owned, stateful analogue instrument that lives on a `Desk` or `Accordion`.
pub trait Piece {
    fn title(&self) -> &str;

    /// Preferred minimum logical `(w, h)` for each fold tier.
    fn size_hint(&self, fold: Fold) -> Vec2;

    /// Immediate event handling (runs before `draw` on the exact same frame).
    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch;

    /// Advance springs, detents, and non-blocking visual flourishes.
    fn step(&mut self, dt: f32);

    /// Emit triangles & vector text into `Canvas` for the assigned `rect` and `fold`.
    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme);

    /// Return `true` when this piece holds keyboard focus (e.g. an active `TextInput`).
    fn wants_keyboard(&self) -> bool {
        false
    }

    /// Optional live swatch color shown on folded spines/pips.
    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        theme.accent
    }

    /// Return `true` for compact controls (buttons, cycle buttons, status labels) that
    /// `LayoutStyle::Stack` and `LayoutStyle::Bookends` may stack vertically in a tidy column.
    fn is_stackable(&self) -> bool {
        false
    }

    /// A key for this piece while it has the desk's keyboard focus (the ring) but isn't engaged. Return a consumed
    /// `Touch` to keep it; anything left unconsumed moves focus (arrows, Tab) or clears it (Escape). Typical: Space or
    /// Enter presses, flips or turns; Enter engages a piece that then wants every key (`wants_keyboard`).
    fn key(&mut self, _key: Key, _rect: Rect, _fold: Fold) -> Touch {
        Touch::NONE
    }

    /// This piece in words, for Read aloud and screen readers (see `describe`). The default names it by its title;
    /// pieces with a value, a state or text to read say more.
    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Generic, self.title())
    }

    /// Does this piece take files dropped on the window (an `InTray`)?
    fn accepts_files(&self) -> bool {
        false
    }

    /// Files were dropped on this piece (`at`: where, if the host knows). Only called when `accepts_files`.
    fn drop_files(&mut self, _paths: &[std::path::PathBuf], _at: Option<Vec2>, _rect: Rect, _fold: Fold) -> Touch {
        Touch::NONE
    }

    /// Files are being dragged over the window (`true`), or the drag ended or left (`false`): a piece that takes files
    /// can show it's a place to drop them.
    fn files_hovering(&mut self, _on: bool) {}

    /// A container of pieces (a nested `Accordion`) exposes itself so keyboard focus can reach the pieces inside.
    fn as_accordion(&self) -> Option<&crate::desk::Accordion> {
        None
    }

    fn as_accordion_mut(&mut self) -> Option<&mut crate::desk::Accordion> {
        None
    }

    /// `false` asks the layout to leave this piece folded even when there's room to open it (a book back on its
    /// shelf). Default: `true`.
    fn wants_room(&self) -> bool {
        true
    }

    /// Stackable pieces only share a column with pieces of the same kind, so small switches don't get
    /// a gauge wedged under them (and vice versa). Default: `"control"`.
    fn stack_kind(&self) -> &'static str {
        "control"
    }

    /// Called after an enclosing `Accordion` assigns a rect and fold to this piece.
    /// Composite pieces (like nested `Accordion`s) override this to lay out children.
    fn on_layout(&mut self, _rect: Rect, _fold: Fold) {}

    /// The letters to show when folded to a spine, chosen by the enclosing accordion so neighbours never share one
    /// ("Ch" and "Cl" for Check and Clippy, not "C" twice). Pieces that letter their spine keep it; others ignore it.
    fn set_mark(&mut self, _mark: &str) {}

    /// Seconds until this piece next needs a fresh frame if nothing is touched.
    /// `f32::INFINITY` (the default) = still: redraw only on input or when a `Var` it shows changes (the desk
    /// notices those by itself); `0.0` = every frame, while something moves (a spring settling, a live trace);
    /// `motion::BREATH_FRAME` = decorative breathing, which the desk freezes when the window loses focus;
    /// anything else = a timed tick (a clock hand, a blinking cursor, an alarm's flash edge).
    /// Hosts sleep for the desk-wide minimum.
    fn next_frame_in(&self) -> f32 {
        f32::INFINITY
    }

    /// How much of this piece's size is words, 0..=1: how fast its `size_hint` grows with the reader's text size.
    /// 1 (the default) = all words (a switch, a button, a book): it asks for twice the room at twice the text. An
    /// instrument is mostly drawing sized to itself (a dial face, a trace), so only its title row grows: 0.2 or so.
    fn wordiness(&self) -> f32 {
        1.0
    }

    /// How much of its accordion's space this piece wants, relative to its normal share (`1.0`).
    /// Values above 1 also put the piece first in line to stay unfolded when space runs short:
    /// an alarming gauge asks for more room and must never be the one folded into a spine.
    fn layout_weight(&self) -> f32 {
        1.0
    }

    /// A radial menu this piece wants opened (e.g. from a click on a gauge's hub star). The desk polls
    /// this right after input and blooms the wheel the same frame. Default: never.
    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        None
    }
}

/// Thin boundary between `paperpulp` and any OS window, live GPU canvas, or headless test harness.
pub trait PulpHost {
    /// Physical `(width, height, dpi_scale_factor)`.
    fn viewport(&self) -> (u32, u32, f32);
    fn poll_events(&mut self) -> Vec<Event>;
    fn present(&mut self, draw_list: &DrawList);
}

/// Implemented by instruments that expose a live two-way `Var<T>` handle.
/// Lets callers write `let tint = desk.add_bound(ColorWheel::new("Tint", rgb));`.
pub trait BoundPiece: Piece + 'static {
    type Value: Copy + PartialEq;
    fn var(&self) -> Var<Self::Value>;
}

/// What a value key asks of a number-holding piece (see `ValueKeys`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Nudge {
    /// Move this many steps (a page is ten).
    By(i32),
    ToMin,
    ToMax,
}

/// The keyboard half of a piece that holds a number (ScrubNumber, Slider, Dial): one map, so they all agree.
///
/// Focused, `+` / `-` nudge a step and Enter engages. Engaged, the arrows step (Up and Right go up), Page Up / Page
/// Down go ten steps, Home / End go to the ends, and Escape or Enter let go. A click elsewhere lets go too.
#[derive(Copy, Clone, Debug, Default)]
pub struct ValueKeys {
    pub engaged: bool,
}

impl ValueKeys {
    fn plus_minus(key: Key) -> Option<Nudge> {
        match key {
            Key::Char('+' | '=') => Some(Nudge::By(1)),
            Key::Char('-' | '_') => Some(Nudge::By(-1)),
            _ => None,
        }
    }

    /// A focus key (nobody engaged): `Some(nudge)` to apply; `Err(touch)` for keys it used without a nudge (Enter
    /// engaging) or ignored (`Touch::NONE`, so arrows still move the focus).
    pub fn focus_key(&mut self, key: Key) -> Result<Nudge, Touch> {
        if let Some(n) = Self::plus_minus(key) {
            return Ok(n);
        }
        if key == Key::Enter {
            self.engaged = true;
            return Err(Touch::CHANGED);
        }
        Err(Touch::NONE)
    }

    /// An event while engaged (the desk sends every key here). Same shape as `focus_key`.
    pub fn engaged_event(&mut self, ev: &Event, rect: Rect) -> Result<Nudge, Touch> {
        match *ev {
            Event::PointerDown(p) if !rect.contains(p) => {
                self.engaged = false;
                Err(Touch::NONE)
            }
            Event::Key(key) if self.engaged => match key {
                Key::Escape | Key::Enter => {
                    self.engaged = false;
                    Err(Touch::CHANGED)
                }
                Key::Up | Key::Right => Ok(Nudge::By(1)),
                Key::Down | Key::Left => Ok(Nudge::By(-1)),
                Key::PageUp => Ok(Nudge::By(10)),
                Key::PageDown => Ok(Nudge::By(-10)),
                Key::Home => Ok(Nudge::ToMin),
                Key::End => Ok(Nudge::ToMax),
                // Tab while engaged lets go and lets the focus move on.
                Key::Tab | Key::BackTab => {
                    self.engaged = false;
                    Err(Touch::NONE)
                }
                other => Self::plus_minus(other).ok_or(Touch::CONSUMED),
            },
            _ => Err(Touch::NONE),
        }
    }

    /// Draw the "engaged" ring just inside the piece.
    pub fn draw(&self, c: &mut dyn crate::canvas::Canvas, rect: Rect, theme: &Theme) {
        if self.engaged {
            c.stroke_rounded_rect(rect.inset(1.5, 1.5), theme.radius, 2.4, theme.accent);
        }
    }
}

/// A key press that means "click me": a press and release at the centre of `rect`. Most pieces implement
/// `Piece::key` for Space and Enter with this, so the keyboard does exactly what a click does (including unfolding).
pub fn click_center<P: Piece + ?Sized>(piece: &mut P, rect: Rect, fold: Fold) -> Touch {
    let at = rect.center();
    let t = piece.input(&Event::PointerDown(at), rect, fold);
    let _ = piece.input(&Event::PointerUp(at), rect, fold);
    t
}

/// Every frame while any of these springs is still moving; still otherwise. The usual `next_frame_in` for a piece whose
/// only animation is springs.
pub fn frames_while_moving(springs: &[&crate::motion::Spring]) -> f32 {
    if springs.iter().any(|s| !s.is_settled()) { 0.0 } else { f32::INFINITY }
}

/// What a folded piece letters its spine with: the mark its accordion chose, or (alone, before the first layout)
/// its title's first letter.
pub(crate) fn spine_letters(mark: &str, title: &str) -> String {
    if mark.is_empty() { title.chars().take(1).collect() } else { mark.to_string() }
}

// roadmap: marks for neighbours. Each title has a ladder of marks: its first letter; then its words' initials (up
// to three) if it has several words, else its first two letters; then its first two, then three letters (spaces
// skipped). Every title starts on the first rung; titles whose marks collide climb one rung together, up to three
// times, so only colliding marks grow and most stay one letter. Titles still tied at the top (identical, or the same
// first three letters) take a number in order: "Log1", "Log2".
pub(crate) fn marks_for(titles: &[&str]) -> Vec<String> {
    let ladders: Vec<Vec<String>> = titles
        .iter()
        .map(|t| {
            let letters: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).collect();
            let prefix = |n: usize| letters.iter().take(n).collect::<String>();
            let words: Vec<&str> = t.split_whitespace().collect();
            let second = if words.len() > 1 {
                words.iter().take(3).filter_map(|w| w.chars().next()).collect()
            } else {
                prefix(2)
            };
            vec![prefix(1), second, prefix(2), prefix(3)]
        })
        .collect();
    let mut rung = vec![0usize; titles.len()];
    let marks_at = |rung: &[usize]| -> Vec<String> { (0..titles.len()).map(|i| ladders[i][rung[i]].clone()).collect() };
    let clash = |marks: &[String], i: usize| marks.iter().enumerate().any(|(j, m)| j != i && *m == marks[i]);
    for _ in 0..3 {
        let marks = marks_at(&rung);
        for (i, step) in rung.iter_mut().enumerate() {
            if clash(&marks, i) {
                *step = (*step + 1).min(3);
            }
        }
    }
    let mut marks = marks_at(&rung);
    let tied: Vec<bool> = (0..marks.len()).map(|i| clash(&marks, i)).collect();
    let mut count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for i in 0..marks.len() {
        if tied[i] {
            let n = count.entry(marks[i].clone()).or_insert(0);
            *n += 1;
            marks[i] = format!("{}{}", marks[i], n);
        }
    }
    marks
}

#[cfg(test)]
mod mark_tests {
    use super::marks_for;

    #[test]
    fn neighbours_never_share_a_mark_and_most_stay_one_letter() {
        assert_eq!(marks_for(&["Check", "Build", "Test", "Clippy", "Doc"]), ["Ch", "B", "T", "Cl", "D"]);
        assert_eq!(marks_for(&["Fuel", "Tach"]), ["F", "T"], "no collision, no growth");
        assert_eq!(marks_for(&["Lower Tank", "Lower Pump", "Pump"]), ["LT", "LP", "P"], "several words: initials");
        assert_eq!(marks_for(&["Log", "Log"]), ["Log1", "Log2"], "identical titles are numbered in order");
        let marks = marks_for(&["Chart", "Charm", "Chat", "Cat", "C"]);
        for (i, m) in marks.iter().enumerate() {
            assert!(marks.iter().enumerate().all(|(j, n)| i == j || m != n), "{marks:?}");
        }
    }
}
