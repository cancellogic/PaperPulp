//! Paper-folding layout engine: `Desk`, `Accordion` (with `LayoutStyle::{Shelf, Stack, Bookends}`
//! and composable nested `Piece` support), breathing `Pocket`s, and non-overlapping `Popup`s.

use std::f32::consts::TAU;

use crate::canvas::{Canvas, DrawList, MeshCanvas};
use crate::geom::{Rect, Vec2};
use crate::motion::{Spring, BREATH_FRAME};
use crate::piece::{BoundPiece, Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialTrigger, RadialVar, RadialWheel};
use crate::text::{Align, FontRole, TextEngine};
use crate::var::{PulseVar, TextVar, Var};
use crate::widgets::{Button, Popup, TextInput};
use crate::text_size::TEXT_NORMAL;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Edge {
    Left,
    Right,
    Bottom,
}

/// Simple, declarative automatic layout strategy for a `Desk` or `Accordion`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum LayoutStyle {
    /// Classic horizontal/vertical concertina row: every sibling stands side-by-side like books on a shelf.
    Shelf,
    /// Auto-stacks consecutive compact controls (`Button`, `CycleButton`, `Label`) into a tidy
    /// vertical column whenever vertical headroom allows, while full-height studio cards stand beside them.
    Stack,
    /// Places compact controls into tidy vertical **bookend columns** on the left & right edges,
    /// framing the studio cards in the center.
    Bookends,
}

/// Recorded placement of a leaf on the last frame (used for hit-testing & overlap assertions).
/// Handle to a pocket returned by `Desk::add_pocket` (distinct from piece indices so the two can't mix).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PocketId(pub usize);

/// Handle to a piece on the desk, from `Desk::add` (or `Desk::last_added`). Its own type, so it can't be mixed up
/// with a pocket, with a position inside a nested column, or with an ordinary number.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PieceId(usize);

impl PieceId {
    /// Position among the desk's pieces (the order they were added). Also indexes `Desk::main.placements()`.
    pub fn index(self) -> usize {
        self.0
    }
}

impl std::ops::Index<PieceId> for Vec<Placement> {
    type Output = Placement;
    fn index(&self, id: PieceId) -> &Placement {
        &self[id.0]
    }
}

/// Anything that can speak or think in a bubble.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Speaker {
    /// A piece on the main desk.
    Piece(PieceId),
    /// A pocket itself, speaking from its tab.
    Pocket(PocketId),
    /// A piece inside a pocket (the index `pocket.contents.add` returned); speaks through the tab when closed.
    InPocket(PocketId, usize),
    /// One part of a piece: a character drawn on a card. Tails point at the spot, not the card's middle, so several
    /// characters can share one card. When the card is folded small the spot falls back to the whole card.
    Spot(PieceId, Spot),
}

/// A region of a piece, as fractions of its rect (0..1 from the top-left), so it follows the piece through every
/// resize. Stored in thousandths so a `Speaker` stays `Copy + Eq + Hash`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}

impl Spot {
    /// `x, y, w, h` as fractions of the piece's rect, clamped into 0..1. Usable in `const` items.
    pub const fn from_fractions(x: f32, y: f32, w: f32, h: f32) -> Self {
        const fn k(v: f32) -> u16 {
            let v = if v < 0.0 { 0.0 } else if v > 1.0 { 1.0 } else { v };
            (v * 1000.0 + 0.5) as u16
        }
        Self { x: k(x), y: k(y), w: k(w), h: k(h) }
    }

    /// Same as `from_fractions`.
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self::from_fractions(x, y, w, h)
    }

    /// This spot inside `rect`.
    pub fn within(&self, rect: Rect) -> Rect {
        let f = |v: u16| v as f32 / 1000.0;
        Rect::new(rect.x + rect.w * f(self.x), rect.y + rect.h * f(self.y), rect.w * f(self.w), rect.h * f(self.h))
    }
}

impl From<(PieceId, Spot)> for Speaker {
    fn from((piece, spot): (PieceId, Spot)) -> Self {
        Speaker::Spot(piece, spot)
    }
}

impl From<PieceId> for Speaker {
    fn from(id: PieceId) -> Self {
        Speaker::Piece(id)
    }
}

impl From<PocketId> for Speaker {
    fn from(id: PocketId) -> Self {
        Speaker::Pocket(id)
    }
}

/// Combined handle to a piece on a `Desk`: holds both its `PieceId` (so it can talk via
/// `desk.say(&handle, ...)` or `desk.ask(&handle, ...)`) AND its live reactive value handle
/// (`Var<T>`, `PulseVar`, `TextVar`, `SparkVar`, etc., reachable directly via `Deref`).
#[derive(Clone, Debug)]
pub struct PieceHandle<T> {
    pub id: PieceId,
    pub var: T,
}

impl<T> PieceHandle<T> {
    pub fn new(id: PieceId, var: T) -> Self {
        Self { id, var }
    }

    pub fn id(&self) -> PieceId {
        self.id
    }

    pub fn var(&self) -> &T {
        &self.var
    }
}

impl<T> std::ops::Deref for PieceHandle<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.var
    }
}

impl<T> From<PieceHandle<T>> for Speaker {
    fn from(h: PieceHandle<T>) -> Self {
        Speaker::Piece(h.id)
    }
}

impl<T> From<&PieceHandle<T>> for Speaker {
    fn from(h: &PieceHandle<T>) -> Self {
        Speaker::Piece(h.id)
    }
}

impl<T> From<(PieceHandle<T>, Spot)> for Speaker {
    fn from((h, spot): (PieceHandle<T>, Spot)) -> Self {
        Speaker::Spot(h.id, spot)
    }
}

impl<T> From<(&PieceHandle<T>, Spot)> for Speaker {
    fn from((h, spot): (&PieceHandle<T>, Spot)) -> Self {
        Speaker::Spot(h.id, spot)
    }
}

#[derive(Copy, Clone, Debug)]
pub struct Placement {
    pub rect: Rect,
    pub fold: Fold,
}

struct AccordionLeaf {
    piece: Box<dyn Piece>,
    /// 1.0 = Open/Compact, 0.0 = Folded Spine.
    openness: Spring,
    last_touched: u64,
    placement: Placement,
    /// The app's say in how the spare room is shared (`Accordion::set_share`): 1 = an even slice.
    share: f32,
}

/// A piece's requested size at the reader's text size: Open and Compact grow with it (`text_size::hint_factor`), as
/// far as the piece is made of words (`Piece::wordiness`); folded sizes don't (a spine is a spine).
fn hint_of(piece: &dyn Piece, fold: Fold) -> Vec2 {
    let h = piece.size_hint(fold);
    match fold {
        Fold::Open | Fold::Compact => {
            let words = piece.wordiness();
            let words = if words.is_finite() { words.clamp(0.0, 1.0) } else { 1.0 };
            let k = 1.0 + (crate::text_size::hint_factor() - 1.0) * words;
            Vec2::new(h.x * k, h.y * k)
        }
        Fold::Spine | Fold::Pip => h,
    }
}

impl AccordionLeaf {
    /// The piece's requested share, sanitized (never below 1, never absurd).
    fn weight(&self) -> f32 {
        let w = self.piece.layout_weight();
        if w.is_finite() {
            w.clamp(1.0, 4.0)
        } else {
            1.0
        }
    }
}

/// Horizontal or vertical concertina of sibling instruments that automatically folds
/// inactive leaves into tactile spines as the window gets scrunched — never overlapping.
///
/// `Accordion` also implements `Piece`, so you can nest an `Accordion::vertical("Controls")`
/// or `Accordion::horizontal("Row")` inside any `Desk` or `Pocket`.
pub struct Accordion {
    /// The letters shown when folded to a spine, chosen by the enclosing accordion to be unique among neighbours.
    mark: String,
    pub title: String,
    pub style: LayoutStyle,
    /// `Some(true)` = force horizontal, `Some(false)` = force vertical, `None` = auto by aspect ratio.
    pub forced_horizontal: Option<bool>,
    leaves: Vec<AccordionLeaf>,
    gap: f32,
    touch_clock: u64,
    last_hit: Option<usize>,
    /// The window has focus. Without it, decorative breathing (`BREATH_FRAME`) doesn't ask for frames.
    awake: bool,
}

impl Default for Accordion {
    fn default() -> Self {
        Self::new()
    }
}

impl Accordion {
    pub fn new() -> Self {
        Self {
            title: String::from("Group"),
            style: LayoutStyle::Shelf,
            forced_horizontal: None,
            leaves: Vec::new(),
            gap: 8.0,
            touch_clock: 1,
            last_hit: None,
            awake: true,
            mark: String::new(),
        }
    }

    /// Create an explicit vertical stack group that can be added to a `Desk` as a single `Piece`.
    pub fn vertical(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            style: LayoutStyle::Shelf,
            forced_horizontal: Some(false),
            leaves: Vec::new(),
            gap: 8.0,
            touch_clock: 1,
            last_hit: None,
            awake: true,
            mark: String::new(),
        }
    }

    /// Create an explicit horizontal shelf group that can be added to a `Desk` as a single `Piece`.
    pub fn horizontal(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            style: LayoutStyle::Shelf,
            forced_horizontal: Some(true),
            leaves: Vec::new(),
            gap: 8.0,
            touch_clock: 1,
            last_hit: None,
            awake: true,
            mark: String::new(),
        }
    }

    pub fn with_layout(mut self, style: LayoutStyle) -> Self {
        self.style = style;
        self
    }

    pub fn add_bound<P: BoundPiece>(&mut self, piece: P) -> Var<P::Value> {
        let handle = piece.var();
        self.add(piece);
        handle
    }

    pub fn add_text(&mut self, input: TextInput) -> TextVar {
        let handle = input.var();
        self.add(input);
        handle
    }

    pub fn add_button(&mut self, button: Button) -> PulseVar {
        let handle = button.var();
        self.add(button);
        handle
    }

    pub fn add<P: Piece + 'static>(&mut self, piece: P) -> usize {
        let idx = self.leaves.len();
        self.touch_clock += 1;
        self.leaves.push(AccordionLeaf {
            piece: Box::new(piece),
            openness: Spring::snappy(1.0),
            last_touched: self.touch_clock,
            placement: Placement { rect: Rect::ZERO, fold: Fold::Open },
            share: 1.0,
        });
        idx
    }

    /// How much of the spare room leaf `idx` gets, relative to the others: 2 = twice its usual slice (a log beside
    /// its controls), 0.5 = half (a text field that only needs a line). Every piece still gets at least its folded
    /// size, and opening ones their compact size, first; only the room beyond that is shared. Unlike a piece's own
    /// `layout_weight` (an alarm asking for room), this never changes which pieces stay open. Clamped to 0.1..10.
    pub fn set_share(&mut self, idx: usize, share: f32) {
        if let Some(leaf) = self.leaves.get_mut(idx) {
            leaf.share = if share.is_finite() { share.clamp(0.1, 10.0) } else { 1.0 };
        }
    }

    /// `add`, then `set_share`.
    pub fn add_with_share<P: Piece + 'static>(&mut self, piece: P, share: f32) -> usize {
        let idx = self.add(piece);
        self.set_share(idx, share);
        idx
    }

    pub fn len(&self) -> usize {
        self.leaves.len()
    }

    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    pub fn title_at(&self, idx: usize) -> Option<&str> {
        self.leaves.get(idx).map(|l| l.piece.title())
    }

    pub fn placements(&self) -> Vec<Placement> {
        self.leaves.iter().map(|l| l.placement).collect()
    }

    /// Pack a run of stackable leaves into columns. A column takes the next piece only if it is the same
    /// `stack_kind`, the count cap allows, and every piece still fits at its *Open* height (so stacked
    /// gauges stay readable instead of shrinking to thumbnails). A column always holds at least one piece.
    fn pack_columns(&self, run: &[usize], bounds: Rect, max_per_col: usize) -> Vec<Vec<usize>> {
        const VGAP: f32 = 7.0;
        let mut cols: Vec<Vec<usize>> = Vec::new();
        let mut col: Vec<usize> = Vec::new();
        let mut used = 0.0_f32;
        for &i in run {
            let h = hint_of(&*self.leaves[i].piece, Fold::Open).y.max(44.0);
            let fits = col.is_empty()
                || (col.len() < max_per_col
                    && self.leaves[col[0]].piece.stack_kind() == self.leaves[i].piece.stack_kind()
                    && used + VGAP + h <= bounds.h + 0.5);
            if !fits {
                cols.push(std::mem::take(&mut col));
                used = 0.0;
            }
            used += if col.is_empty() { h } else { VGAP + h };
            col.push(i);
        }
        if !col.is_empty() {
            cols.push(col);
        }
        cols
    }

    /// Build column slots for `LayoutStyle::Stack` and `LayoutStyle::Bookends`.
    fn build_slots(&self, bounds: Rect) -> Vec<Vec<usize>> {
        let n = self.leaves.len();
        let max_per_col = ((bounds.h / 60.0).floor() as usize).clamp(2, 6);
        match self.style {
            LayoutStyle::Shelf => (0..n).map(|i| vec![i]).collect(),
            LayoutStyle::Stack => {
                let mut slots: Vec<Vec<usize>> = Vec::new();
                let mut i = 0;
                while i < n {
                    if self.leaves[i].piece.is_stackable() {
                        let start = i;
                        while i < n && self.leaves[i].piece.is_stackable() {
                            i += 1;
                        }
                        let run: Vec<usize> = (start..i).collect();
                        slots.extend(self.pack_columns(&run, bounds, max_per_col));
                    } else {
                        slots.push(vec![i]);
                        i += 1;
                    }
                }
                slots
            }
            LayoutStyle::Bookends => {
                let stackable: Vec<usize> = (0..n)
                    .filter(|&i| self.leaves[i].piece.is_stackable())
                    .collect();
                let studios: Vec<usize> = (0..n)
                    .filter(|&i| !self.leaves[i].piece.is_stackable())
                    .collect();
                if stackable.len() < 2 || studios.is_empty() {
                    return (0..n).map(|i| vec![i]).collect();
                }
                let mid = stackable.len().div_ceil(2);
                let mut slots: Vec<Vec<usize>> = self.pack_columns(&stackable[..mid], bounds, max_per_col);
                for idx in studios {
                    slots.push(vec![idx]);
                }
                slots.extend(self.pack_columns(&stackable[mid..], bounds, max_per_col));
                slots
            }
        }
    }

    fn notify_children(&mut self) {
        let titles: Vec<&str> = self.leaves.iter().map(|l| l.piece.title()).collect();
        let marks = crate::piece::marks_for(&titles);
        for (leaf, mark) in self.leaves.iter_mut().zip(&marks) {
            leaf.piece.set_mark(mark);
        }
        for leaf in &mut self.leaves {
            let p = leaf.placement;
            leaf.piece.on_layout(p.rect, p.fold);
        }
    }

    /// Computes non-overlapping rectangles for every leaf inside `bounds`,
    /// automatically orienting horizontally or vertically (or stacking compact controls per
    /// `self.style`) and folding least-recently-used leaves into spines when space runs tight.
    pub fn layout(&mut self, bounds: Rect) {
        let n = self.leaves.len();
        if n == 0 || bounds.w <= 0.0 || bounds.h <= 0.0 {
            for leaf in &mut self.leaves {
                leaf.placement = Placement { rect: Rect::ZERO, fold: Fold::Pip };
            }
            return;
        }

        let horizontal = self.forced_horizontal.unwrap_or(bounds.w >= bounds.h);

        // Smart vertical column packing (`Stack` / `Bookends`) when laying out a roomy horizontal strip!
        if horizontal
            && self.style != LayoutStyle::Shelf
            && bounds.h >= 240.0
            && bounds.w >= 260.0
        {
            let slots = self.build_slots(bounds);
            let m = slots.len();
            if m < n && m > 0 {
                let gap = self.gap;
                let usable = (bounds.w - gap * (m.saturating_sub(1) as f32)).max(0.0);
                let spine_w = 38.0_f32.min(usable / m as f32);

                let slot_touched: Vec<u64> = slots
                    .iter()
                    .map(|col| col.iter().map(|&i| self.leaves[i].last_touched).max().unwrap_or(0))
                    .collect();
                let slot_weight: Vec<f32> = slots
                    .iter()
                    .map(|col| col.iter().map(|&i| self.leaves[i].weight()).fold(1.0_f32, f32::max))
                    .collect();
                let mut order: Vec<usize> = (0..m).collect();
                // Pieces asking for room (alarms) first, then most recently touched.
                order.sort_by(|&a, &b| {
                    let urgent = |i: usize| slot_weight[i] > 1.001;
                    urgent(b).cmp(&urgent(a)).then(slot_touched[b].cmp(&slot_touched[a]))
                });

                let mut want_open = vec![false; m];
                let mut reserved = m as f32 * spine_w;
                let slot_wants_room = |si: usize| slots[si].iter().any(|&i| self.leaves[i].piece.wants_room());
                for &si in &order {
                    if !slot_wants_room(si) {
                        continue;
                    }
                    let need = slots[si]
                        .iter()
                        .map(|&i| hint_of(&*self.leaves[i].piece, Fold::Compact).x)
                        .fold(0.0_f32, f32::max);
                    let extra = (need - spine_w).max(0.0);
                    if reserved + extra <= usable + 0.5 {
                        want_open[si] = true;
                        reserved += extra;
                    }
                }
                if !want_open.iter().any(|&b| b) && slot_wants_room(order[0]) {
                    want_open[order[0]] = true;
                }

                // Each column claims as one: its widest piece's sizes, its strongest pull.
                let room_wanted: Vec<bool> = (0..m).map(slot_wants_room).collect();
                for (si, col) in slots.iter().enumerate() {
                    for &idx in col {
                        self.leaves[idx].openness.set_target(if want_open[si] { 1.0 } else { 0.0 });
                    }
                }
                let claims: Vec<Claim> = slots
                    .iter()
                    .enumerate()
                    .map(|(si, col)| {
                        let widest = |f: Fold| col.iter().map(|&i| hint_of(&*self.leaves[i].piece, f).x).fold(0.0_f32, f32::max);
                        Claim {
                            open: widest(Fold::Open),
                            compact: widest(Fold::Compact),
                            openness: col.iter().map(|&i| self.leaves[i].openness.value.clamp(0.0, 1.0)).fold(0.0_f32, f32::max),
                            pull: slot_weight[si] * col.iter().map(|&i| self.leaves[i].share).fold(0.1_f32, f32::max),
                            want_open: want_open[si],
                            wants_room: room_wanted[si],
                        }
                    })
                    .collect();
                let packed = !want_open.iter().any(|&b| b);
                let mut spans = split_room(&claims, usable, spine_w, packed);
                let given = if packed { vec![false; m] } else { share_room(&mut spans, &claims, spine_w) };
                let mut cursor_x = 0.0_f32;
                for (si, col) in slots.iter().enumerate() {
                    let col_w = spans[si];
                    let col_rect = Rect::new(bounds.x + cursor_x, bounds.y, col_w, bounds.h);
                    cursor_x += col_w + gap;

                    let k = col.len();
                    if k == 1 {
                        let idx = col[0];
                        let leaf = &mut self.leaves[idx];
                        let mut fold = Fold::from_rect(
                            col_rect,
                            hint_of(&*leaf.piece, Fold::Open),
                            hint_of(&*leaf.piece, Fold::Compact),
                            hint_of(&*leaf.piece, Fold::Spine),
                        );
                        if given[si] && matches!(fold, Fold::Spine | Fold::Pip) {
                            fold = Fold::Compact;
                        }
                        leaf.placement = Placement { rect: col_rect, fold };
                    } else {
                        let vgap = 7.0;
                        let usable_h = (col_rect.h - vgap * (k.saturating_sub(1) as f32)).max(0.0);
                        let h_weights: Vec<f32> = col
                            .iter()
                            .map(|&i| hint_of(&*self.leaves[i].piece, Fold::Open).y.max(44.0) * self.leaves[i].weight())
                            .collect();
                        let h_sum: f32 = h_weights.iter().sum();
                        let h_scale = if h_sum > 1e-4 { usable_h / h_sum } else { 0.0 };
                        let mut cursor_y = 0.0_f32;
                        for (ci, &idx) in col.iter().enumerate() {
                            let h = (h_weights[ci] * h_scale).max(0.0);
                            let r = Rect::new(col_rect.x, col_rect.y + cursor_y, col_rect.w, h);
                            cursor_y += h + vgap;
                            let leaf = &mut self.leaves[idx];
                            let mut fold = Fold::from_rect(
                                r,
                                hint_of(&*leaf.piece, Fold::Open),
                                hint_of(&*leaf.piece, Fold::Compact),
                                hint_of(&*leaf.piece, Fold::Spine),
                            );
                            if given[si] && matches!(fold, Fold::Spine | Fold::Pip) {
                                fold = Fold::Compact;
                            }
                            leaf.placement = Placement { rect: r, fold };
                        }
                    }
                }
                self.notify_children();
                return;
            }
        }

        // A lone piece has no neighbours to give room to: it gets the whole desk, and never folds below what it would
        // be at 1× text (its words may crowd: a window too small for them is the reader's call, not ours).
        if n == 1 {
            let leaf = &mut self.leaves[0];
            let mut fold = Fold::from_rect(
                bounds,
                hint_of(&*leaf.piece, Fold::Open),
                hint_of(&*leaf.piece, Fold::Compact),
                hint_of(&*leaf.piece, Fold::Spine),
            );
            let plain = leaf.piece.size_hint(Fold::Compact);
            if matches!(fold, Fold::Spine | Fold::Pip) && bounds.w >= plain.x && bounds.h >= plain.y {
                fold = Fold::Compact;
            }
            leaf.openness.set_target(1.0);
            leaf.placement = Placement { rect: bounds, fold };
            self.notify_children();
            return;
        }

        // Classic 1D concertina layout (Shelf, vertical stacks, or scrunched narrow strips)
        let main_total = if horizontal { bounds.w } else { bounds.h };
        let cross = if horizontal { bounds.h } else { bounds.w };
        let gap = if main_total < 60.0 || cross < 24.0 { 2.0 } else { self.gap };
        let usable = (main_total - gap * (n.saturating_sub(1) as f32)).max(0.0);

        // Extreme scrunch (e.g. 12px high × 1200px wide): every leaf becomes a live Pip.
        if cross < 24.0 || usable < n as f32 * 14.0 {
            let step = usable / n as f32;
            for (i, leaf) in self.leaves.iter_mut().enumerate() {
                let offset = i as f32 * (step + gap);
                let rect = if horizontal {
                    Rect::new(bounds.x + offset, bounds.y, step, bounds.h)
                } else {
                    Rect::new(bounds.x, bounds.y + offset, bounds.w, step)
                };
                leaf.placement = Placement { rect, fold: Fold::Pip };
            }
            self.notify_children();
            return;
        }

        let spine_main = 38.0_f32.min(usable / n as f32);
        let mut order: Vec<usize> = (0..n).collect();
        // Pieces asking for room (alarms) first, then most recently touched.
        order.sort_by(|&a, &b| {
            let urgent = |i: usize| self.leaves[i].weight() > 1.001;
            urgent(b).cmp(&urgent(a)).then(self.leaves[b].last_touched.cmp(&self.leaves[a].last_touched))
        });

        let mut want_open = vec![false; n];
        let mut reserved = n as f32 * spine_main;
        // Only a piece whose compact size fits across the strip can open; otherwise it would claim room along the
        // strip that it can't use, and squeeze its neighbours to dots for nothing.
        let fits_across = |hint: Vec2| (if horizontal { hint.y } else { hint.x }) <= cross + 0.5;
        for &idx in &order {
            let hint = hint_of(&*self.leaves[idx].piece, Fold::Compact);
            if !fits_across(hint) || !self.leaves[idx].piece.wants_room() {
                continue;
            }
            let need = if horizontal { hint.x } else { hint.y };
            let extra = (need - spine_main).max(0.0);
            if reserved + extra <= usable + 0.5 {
                want_open[idx] = true;
                reserved += extra;
            }
        }
        if !want_open.iter().any(|&b| b)
            && self.leaves[order[0]].piece.wants_room()
            && fits_across(hint_of(&*self.leaves[order[0]].piece, Fold::Compact))
        {
            want_open[order[0]] = true;
        }
        // Nothing can open: spines keep their width and pack from the start, like books on a shelf.
        let packed = !want_open.iter().any(|&b| b);

        for (i, leaf) in self.leaves.iter_mut().enumerate() {
            leaf.openness.set_target(if want_open[i] { 1.0 } else { 0.0 });
        }

        let claims: Vec<Claim> = self
            .leaves
            .iter()
            .enumerate()
            .map(|(i, leaf)| {
                let along = |h: Vec2| if horizontal { h.x } else { h.y };
                Claim {
                    open: along(hint_of(&*leaf.piece, Fold::Open)),
                    compact: along(hint_of(&*leaf.piece, Fold::Compact)),
                    openness: leaf.openness.value.clamp(0.0, 1.0),
                    pull: leaf.weight() * leaf.share,
                    want_open: want_open[i],
                    wants_room: leaf.piece.wants_room(),
                }
            })
            .collect();
        let mut spans = split_room(&claims, usable, spine_main, packed);
        let given = if packed { vec![false; n] } else { share_room(&mut spans, &claims, spine_main) };
        let mut cursor = 0.0_f32;
        for (i, leaf) in self.leaves.iter_mut().enumerate() {
            let span = spans[i];
            let rect = if horizontal {
                Rect::new(bounds.x + cursor, bounds.y, span, bounds.h)
            } else {
                Rect::new(bounds.x, bounds.y + cursor, bounds.w, span)
            };
            cursor += span + gap;
            let mut fold = Fold::from_rect(
                rect,
                hint_of(&*leaf.piece, Fold::Open),
                hint_of(&*leaf.piece, Fold::Compact),
                hint_of(&*leaf.piece, Fold::Spine),
            );
            if given[i] && matches!(fold, Fold::Spine | Fold::Pip) {
                fold = Fold::Compact; // cramped, but showing something beats a folded strip beside an empty card
            }
            leaf.placement = Placement { rect, fold };
        }
        self.notify_children();
    }

    pub fn wants_keyboard(&self) -> bool {
        self.leaves.iter().any(|l| l.piece.wants_keyboard())
    }

    /// Focusable places in order, descending into open nested accordions: `(path of leaf indices, rect)`.
    pub(crate) fn focusables(&self, prefix: &[usize], out: &mut Vec<(Vec<usize>, Rect)>) {
        for (i, leaf) in self.leaves.iter().enumerate() {
            let r = leaf.placement.rect;
            if r.w <= 1.0 || r.h <= 1.0 {
                continue;
            }
            let mut path = prefix.to_vec();
            path.push(i);
            let open = matches!(leaf.placement.fold, Fold::Open | Fold::Compact);
            if let (Some(inner), true) = (leaf.piece.as_accordion(), open) {
                if !inner.is_empty() {
                    inner.focusables(&path, out);
                    continue;
                }
            }
            out.push((path, r));
        }
    }

    /// Send a focus key down a path of leaf indices (see `focusables`).
    pub(crate) fn key_at(&mut self, path: &[usize], key: Key) -> Touch {
        match path {
            [] => Touch::NONE,
            [i] => self.key_to(*i, key),
            [i, rest @ ..] => {
                let Some(leaf) = self.leaves.get_mut(*i) else { return Touch::NONE };
                let Some(inner) = leaf.piece.as_accordion_mut() else { return Touch::NONE };
                let t = inner.key_at(rest, key);
                if t.consumed {
                    self.touch_clock += 1;
                    self.leaves[*i].last_touched = self.touch_clock;
                }
                t
            }
        }
    }

    /// Path to the leaf that took the last pointer press, through nested accordions.
    pub(crate) fn hit_path(&self) -> Option<Vec<usize>> {
        let i = self.last_hit?;
        let mut path = vec![i];
        if let Some(rest) = self.leaves.get(i).and_then(|l| l.piece.as_accordion()).and_then(|a| a.hit_path()) {
            path.extend(rest);
        }
        Some(path)
    }

    /// Where the leaf at `path` is (a column's own rect for a path into a nested column).
    pub(crate) fn rect_at(&self, path: &[usize]) -> Option<Rect> {
        match path {
            [] => None,
            [i] => self.leaves.get(*i).map(|l| l.placement.rect),
            [i, rest @ ..] => self.leaves.get(*i).and_then(|l| l.piece.as_accordion()).and_then(|a| a.rect_at(rest)),
        }
    }

    /// The piece at `path` (see `focusables`), described in words.
    pub(crate) fn describe_at(&self, path: &[usize]) -> Option<crate::describe::Description> {
        match path {
            [] => None,
            [i] => self.leaves.get(*i).map(|l| l.piece.describe()),
            [i, rest @ ..] => self.leaves.get(*i).and_then(|l| l.piece.as_accordion()).and_then(|a| a.describe_at(rest)),
        }
    }

    /// Does the place at `path` (see `focusables`) take dropped files?
    pub(crate) fn accepts_files_at(&self, path: &[usize]) -> bool {
        match path {
            [] => false,
            [i] => self.leaves.get(*i).is_some_and(|l| l.piece.accepts_files()),
            [i, rest @ ..] => self.leaves.get(*i).and_then(|l| l.piece.as_accordion()).is_some_and(|a| a.accepts_files_at(rest)),
        }
    }

    /// Hand dropped files to the place at `path`; a folded piece opens, as a click would open it.
    pub(crate) fn drop_files_at(&mut self, path: &[usize], paths: &[std::path::PathBuf], at: Option<Vec2>) -> Touch {
        let Some((&i, rest)) = path.split_first() else { return Touch::NONE };
        let Some(leaf) = self.leaves.get_mut(i) else { return Touch::NONE };
        let t = if rest.is_empty() {
            leaf.piece.drop_files(paths, at, leaf.placement.rect, leaf.placement.fold)
        } else {
            match leaf.piece.as_accordion_mut() {
                Some(inner) => inner.drop_files_at(rest, paths, at),
                None => Touch::NONE,
            }
        };
        if t.consumed {
            self.touch_clock += 1;
            self.leaves[i].last_touched = self.touch_clock;
            if t.unfold {
                self.leaves[i].openness.snap(1.0);
            }
        }
        t
    }

    /// Tell every piece (nested ones too) that files are, or no longer are, being dragged over the window.
    pub fn files_hovering(&mut self, on: bool) {
        for leaf in &mut self.leaves {
            leaf.piece.files_hovering(on);
        }
    }

    /// Send a focus key to leaf `idx` (see `Piece::key`); an unfold request opens it like a click would.
    pub fn key_to(&mut self, idx: usize, key: Key) -> Touch {
        let Some(leaf) = self.leaves.get_mut(idx) else { return Touch::NONE };
        let t = leaf.piece.key(key, leaf.placement.rect, leaf.placement.fold);
        if t.consumed {
            self.touch_clock += 1;
            self.leaves[idx].last_touched = self.touch_clock;
            if t.unfold {
                self.leaves[idx].openness.snap(1.0);
            }
        }
        t
    }

    /// The leaf that took the last pointer press (for focus).
    pub fn last_hit(&self) -> Option<usize> {
        self.last_hit
    }

    pub fn input(&mut self, ev: &Event) -> Touch {
        let mut result = Touch::NONE;
        let mut touched_idx = None;
        if matches!(ev, Event::PointerDown(_)) {
            self.last_hit = None;
        }
        if matches!(ev, Event::Key(_)) {
            for (i, leaf) in self.leaves.iter_mut().enumerate() {
                if leaf.piece.wants_keyboard() {
                    let t = leaf.piece.input(ev, leaf.placement.rect, leaf.placement.fold);
                    if t.consumed {
                        touched_idx = Some(i);
                        result = t;
                        break;
                    }
                }
            }
        }
        if !result.consumed {
            for (i, leaf) in self.leaves.iter_mut().enumerate() {
                let t = leaf.piece.input(ev, leaf.placement.rect, leaf.placement.fold);
                if t.consumed {
                    touched_idx = Some(i);
                    result = t;
                    if matches!(ev, Event::PointerDown(_)) {
                        for (j, other) in self.leaves.iter_mut().enumerate() {
                            if j != i && other.piece.wants_keyboard() {
                                other.piece.input(ev, other.placement.rect, other.placement.fold);
                            }
                        }
                    }
                    break;
                }
            }
        }
        if let Some(i) = touched_idx {
            if matches!(ev, Event::PointerDown(_)) {
                self.last_hit = Some(i);
            }
            self.touch_clock += 1;
            self.leaves[i].last_touched = self.touch_clock;
            if result.unfold {
                self.leaves[i].openness.snap(1.0);
            }
        }
        result
    }

    pub fn step(&mut self, dt: f32) {
        for leaf in &mut self.leaves {
            leaf.openness.step(dt);
            leaf.piece.step(dt);
        }
    }

    /// Rects of pieces asking for extra room (alarms): bubbles must never cover these.
    pub fn urgent_rects(&self) -> Vec<Rect> {
        self.leaves
            .iter()
            .filter(|l| l.weight() > 1.001 && l.placement.rect.w > 0.5 && l.placement.rect.h > 0.5)
            .map(|l| l.placement.rect)
            .collect()
    }

    /// Rects of compact controls (stackable pieces of kind "control": buttons, switches, cycle buttons): the
    /// things someone might be about to press, which bubbles try not to cover.
    pub fn control_rects(&self) -> Vec<Rect> {
        self.leaves
            .iter()
            .filter(|l| l.piece.is_stackable() && l.piece.stack_kind() == "control")
            .filter(|l| l.placement.rect.w > 0.5 && l.placement.rect.h > 0.5)
            .map(|l| l.placement.rect)
            .collect()
    }

    /// First pending radial-menu request from any leaf (nested accordions included).
    pub fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.leaves.iter_mut().find_map(|leaf| leaf.piece.take_radial_request())
    }

    /// First pending radial-menu request along with its leaf index in this accordion.
    pub fn take_radial_request_indexed(&mut self) -> Option<(usize, RadialRequest)> {
        self.leaves
            .iter_mut()
            .enumerate()
            .find_map(|(i, leaf)| leaf.piece.take_radial_request().map(|r| (i, r)))
    }

    /// Seconds until any leaf needs a frame (0 while a fold is still moving).
    /// Desk-wide sleep time: the nearest any leaf asks for (a folding leaf always wants frames). Per leaf, so a
    /// decorative breath frozen by focus loss can't hide a real request (an alarm's flash edge) from another leaf.
    pub fn next_frame_in(&self) -> f32 {
        self.leaves.iter().fold(f32::INFINITY, |acc, leaf| {
            let own = if leaf.openness.is_settled() { leaf.piece.next_frame_in() } else { 0.0 };
            let resting = !self.awake || crate::motion::reduce_motion();
            let own = if resting && (own - BREATH_FRAME).abs() < 1e-6 { f32::INFINITY } else { own };
            acc.min(own)
        })
    }

    /// Window focus: unfocused, decorative breathing stops asking for frames.
    pub fn set_awake(&mut self, awake: bool) {
        self.awake = awake;
    }

    pub fn draw(&self, c: &mut dyn Canvas, theme: &Theme) {
        for leaf in &self.leaves {
            let r = leaf.placement.rect;
            if r.w < 1.0 || r.h < 1.0 {
                continue;
            }
            c.push_clip(r);
            leaf.piece.draw(c, r, leaf.placement.fold, theme);
            c.pop_clip();
        }
    }
}

/// Composable nested `Accordion`: drop an `Accordion::vertical("Controls")` or
/// `Accordion::horizontal("Bar")` straight into any `Desk` or `Pocket`.
impl Piece for Accordion {
    fn title(&self) -> &str {
        &self.title
    }

    fn set_mark(&mut self, mark: &str) {
        if self.mark != mark {
            self.mark = mark.to_string();
        }
    }

    fn wants_keyboard(&self) -> bool {
        Accordion::wants_keyboard(self)
    }

    fn accepts_files(&self) -> bool {
        self.leaves.iter().any(|l| l.piece.accepts_files())
    }

    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Group, self.title.clone())
    }

    // A folded column that holds an in-tray: the first piece inside that takes files gets them, and the column opens.
    fn drop_files(&mut self, paths: &[std::path::PathBuf], at: Option<Vec2>, _rect: Rect, _fold: Fold) -> Touch {
        let Some(i) = self.leaves.iter().position(|l| l.piece.accepts_files()) else { return Touch::NONE };
        let t = self.drop_files_at(&[i], paths, at);
        Touch { unfold: t.consumed, ..t }
    }

    fn files_hovering(&mut self, on: bool) {
        Accordion::files_hovering(self, on);
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        if self.leaves.is_empty() {
            return Vec2::new(60.0, 60.0);
        }
        let horiz = self.forced_horizontal.unwrap_or(true);
        match fold {
            Fold::Open => {
                if horiz {
                    let w: f32 = self.leaves.iter().map(|l| l.piece.size_hint(Fold::Open).x).sum::<f32>()
                        + self.gap * self.leaves.len().saturating_sub(1) as f32;
                    let h = self.leaves.iter().map(|l| l.piece.size_hint(Fold::Open).y).fold(60.0_f32, f32::max);
                    Vec2::new(w, h)
                } else {
                    let w = self.leaves.iter().map(|l| l.piece.size_hint(Fold::Open).x).fold(104.0_f32, f32::max);
                    let h: f32 = self.leaves.iter().map(|l| l.piece.size_hint(Fold::Open).y).sum::<f32>()
                        + self.gap * self.leaves.len().saturating_sub(1) as f32;
                    Vec2::new(w, h)
                }
            }
            Fold::Compact => {
                if horiz {
                    Vec2::new(140.0, 60.0)
                } else {
                    Vec2::new(86.0, 140.0)
                }
            }
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            if let Event::PointerDown(p) = *ev {
                if rect.contains(p) {
                    return Touch::UNFOLD;
                }
            }
            return Touch::NONE;
        }
        self.layout(rect);
        Accordion::input(self, ev)
    }

    fn on_layout(&mut self, rect: Rect, fold: Fold) {
        if matches!(fold, Fold::Open | Fold::Compact) {
            self.layout(rect);
        }
    }

    fn as_accordion(&self) -> Option<&Accordion> {
        Some(self)
    }

    fn as_accordion_mut(&mut self) -> Option<&mut Accordion> {
        Some(self)
    }

    fn step(&mut self, dt: f32) {
        Accordion::step(self, dt);
    }

    fn next_frame_in(&self) -> f32 {
        Accordion::next_frame_in(self)
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        Accordion::take_radial_request(self)
    }

    /// A group containing an alarming piece asks for room on its behalf.
    fn layout_weight(&self) -> f32 {
        self.leaves.iter().map(|l| l.weight()).fold(1.0_f32, f32::max)
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        match fold {
            Fold::Open | Fold::Compact => {
                // Draw already-laid-out children (or fallback to quick sub-rects if never laid out)
                if self.leaves.iter().any(|l| l.placement.rect.w > 1.0 && l.placement.rect.h > 1.0) {
                    Accordion::draw(self, c, theme);
                } else {
                    let n = self.leaves.len().max(1);
                    let horiz = self.forced_horizontal.unwrap_or(rect.w >= rect.h);
                    for (i, leaf) in self.leaves.iter().enumerate() {
                        let r = if horiz {
                            let w = rect.w / n as f32;
                            Rect::new(rect.x + i as f32 * w, rect.y, w, rect.h)
                        } else {
                            let h = rect.h / n as f32;
                            Rect::new(rect.x, rect.y + i as f32 * h, rect.w, h)
                        };
                        c.push_clip(r);
                        leaf.piece.draw(c, r, Fold::Compact, theme);
                        c.pop_clip();
                    }
                }
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                let first = crate::piece::spine_letters(&self.mark, &self.title);
                c.text(FontRole::Mono, &first, rect.center(), TEXT_NORMAL, theme.brass, Align::Center);
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), theme.brass);
            }
        }
    }
}

/// Edge-tucked pocket folder that claims empty lane space beside the active desk when opened.
/// By default, its tab icon gently breathes at ~1/3 Hz in both states—stretching and bobbing `+`
/// while closed (conveying tucked contents), and smoothly shrinking/growing `×` while open.
pub struct Pocket {
    pub title: String,
    pub edge: Edge,
    pub open: bool,
    pub slide: Spring,
    pub preferred_size: f32,
    pub contents: Accordion,
    /// Window has focus: the tab breathes. Unfocused, the breath holds still (no frames for it).
    pub awake: bool,
    pub tab_rect: Rect,
    pub body_rect: Rect,
    /// Drawn on the closed tab instead of the `+` (the preferences gear, say).
    pub tab_glyph: Option<crate::glyph::GlyphFn>,
    /// No tab while closed: the pocket opens only from code or a shortcut (a kiosk's preferences).
    pub tab_hidden: bool,
    breath_clock: f32,
}

impl Pocket {
    pub fn new(title: impl Into<String>, edge: Edge, preferred_size: f32) -> Self {
        Self {
            title: title.into(),
            edge,
            open: false,
            slide: Spring::snappy(0.0),
            preferred_size,
            contents: Accordion::new(),
            awake: true,
            tab_rect: Rect::ZERO,
            body_rect: Rect::ZERO,
            tab_glyph: None,
            tab_hidden: false,
            breath_clock: 0.0,
        }
    }

    /// Show `glyph` on the closed tab instead of the `+`.
    pub fn with_tab_glyph(mut self, glyph: crate::glyph::GlyphFn) -> Self {
        self.tab_glyph = Some(glyph);
        self
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.slide.set_target(if self.open { 1.0 } else { 0.0 });
    }

    /// Current breathing phase (`-1.0..=1.0`) at ~1/3 cycle per second (3.0 s period).
    pub fn breath_wave(&self) -> f32 {
        (self.breath_clock * TAU / 3.0).sin()
    }

    /// Reserves a non-overlapping edge lane from `available` and returns the remaining desk area.
    pub fn carve_lane(&mut self, available: Rect) -> Rect {
        if self.tab_hidden && !self.open && self.slide.value < 0.01 {
            // Hidden and shut: takes no room at all.
            self.tab_rect = Rect::ZERO;
            self.body_rect = Rect::ZERO;
            self.contents.layout(Rect::ZERO);
            return available;
        }
        let tab_thick = 26.0_f32.min(available.min_dim() * 0.45);
        let open_extent = (self.preferred_size * self.slide.value)
            .min(match self.edge {
                Edge::Left | Edge::Right => available.w * 0.55,
                Edge::Bottom => available.h * 0.55,
            });
        let total = tab_thick + open_extent;
        let gap = if available.min_dim() < 24.0 { 1.0 } else { 6.0 };
        let (lane, rest) = match self.edge {
            Edge::Left => available.split_left(total, gap),
            Edge::Right => {
                let (rest, lane) = available.split_right(total, gap);
                (lane, rest)
            }
            Edge::Bottom => {
                let (rest, lane) = available.split_bottom(total, gap);
                (lane, rest)
            }
        };
        let (tab, body) = match self.edge {
            Edge::Left => {
                let (body, tab) = lane.split_right(tab_thick, 0.0);
                (tab, body)
            }
            Edge::Right => lane.split_left(tab_thick, 0.0),
            Edge::Bottom => lane.split_top(tab_thick, 0.0),
        };
        self.tab_rect = tab;
        self.body_rect = body;
        if body.w > 2.0 && body.h > 2.0 {
            self.contents.layout(body.inset(6.0, 6.0));
        } else {
            self.contents.layout(Rect::ZERO);
        }
        rest
    }

    pub fn input(&mut self, ev: &Event) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if self.tab_rect.contains(p) {
                self.toggle();
                if self.open && self.slide.value < 0.25 {
                    self.slide.value = 0.25;
                }
                return Touch::CHANGED;
            }
        }
        if self.open && self.body_rect.w > 4.0 && self.body_rect.h > 4.0 {
            return self.contents.input(ev);
        }
        Touch::NONE
    }

    pub fn step(&mut self, dt: f32) {
        if self.awake {
            self.breath_clock += dt;
        }
        self.slide.step(dt);
        self.contents.step(dt);
    }

    /// Sliding: every frame. Settled: breathe at `BREATH_FRAME` while focused (if there's anything to
    /// hint at), plus whatever the visible contents of an open pocket need.
    pub fn next_frame_in(&self) -> f32 {
        if !self.slide.is_settled() {
            return 0.0;
        }
        let breathing = self.open || !self.contents.is_empty();
        let mut wait = if breathing && self.awake && !crate::motion::reduce_motion() { BREATH_FRAME } else { f32::INFINITY };
        if self.open {
            wait = wait.min(self.contents.next_frame_in());
        }
        wait
    }

    pub fn draw(&self, c: &mut dyn Canvas, theme: &Theme) {
        if self.tab_rect.w >= 4.0 && self.tab_rect.h >= 4.0 {
            let has_items = !self.contents.is_empty();
            let should_breathe = self.open || has_items;
            let breath = if should_breathe { self.breath_wave() } else { 0.0 };
            let inhale = 0.5 + 0.5 * breath; // 0.0..=1.0 smooth breath (~1/3 Hz)

            let mut rim = if self.open { theme.accent } else { theme.rim };
            if should_breathe {
                let k = inhale * if self.open { 0.42 } else { 0.55 };
                for i in 0..3 {
                    rim[i] = rim[i] + (theme.brass[i] - rim[i]) * k;
                }
            }
            c.fill_rounded_rect(self.tab_rect, 6.0, theme.pocket);
            c.stroke_rounded_rect(self.tab_rect, 6.0, if self.open { 1.4 } else { 1.2 }, rim);

            if self.tab_rect.min_dim() >= 14.0 {
                let mut m = self.tab_rect.center();
                if self.open {
                    // Gently breathing close `×` (~1/3 cycle/sec): floats slightly & shrinks/grows smoothly
                    let bob = breath * 2.2;
                    if matches!(self.edge, Edge::Left | Edge::Right) {
                        m.y -= bob;
                    } else {
                        m.x += bob;
                    }
                    let base_arm = 3.8_f32.min(self.tab_rect.min_dim() * 0.22);
                    let arm = (base_arm + inhale * 2.1).min(self.tab_rect.min_dim() * 0.34);
                    let stroke_w = 1.7 + inhale * 0.55;
                    let mut x_col = theme.accent;
                    for i in 0..3 {
                        x_col[i] = x_col[i] + (theme.brass[i] - x_col[i]) * (inhale * 0.35);
                    }
                    c.stroke_line(
                        Vec2::new(m.x - arm, m.y - arm),
                        Vec2::new(m.x + arm, m.y + arm),
                        stroke_w,
                        x_col,
                    );
                    c.stroke_line(
                        Vec2::new(m.x - arm, m.y + arm),
                        Vec2::new(m.x + arm, m.y - arm),
                        stroke_w,
                        x_col,
                    );
                } else if let Some(g) = self.tab_glyph {
                    // The pocket's own sign (the preferences gear) instead of the `+`.
                    let r = (self.tab_rect.min_dim() * 0.42).min(11.0);
                    let ctx = crate::glyph::GlyphCtx {
                        rect: Rect::new(m.x - r, m.y - r, r * 2.0, r * 2.0),
                        state: 0,
                        states: 2,
                        smooth: 0.0,
                        t: self.breath_clock,
                        flash: 0.0,
                        theme,
                        accent: theme.accent,
                    };
                    g(c, &ctx);
                } else {
                    // Gently breathing `+` (~1/3 cycle/sec): floats a few px vertically & stretches height
                    let bob = breath * 2.8;
                    if matches!(self.edge, Edge::Left | Edge::Right) {
                        m.y -= bob;
                    } else {
                        m.x += bob;
                    }
                    let arm_x = 4.8_f32.min(self.tab_rect.min_dim() * 0.26);
                    let arm_y = (arm_x + inhale * 2.4).min(self.tab_rect.h * 0.34);
                    let mut plus_col = theme.accent;
                    for i in 0..3 {
                        plus_col[i] = plus_col[i] + (theme.brass[i] - plus_col[i]) * (inhale * 0.35);
                    }
                    c.stroke_line(
                        Vec2::new(m.x - arm_x, m.y),
                        Vec2::new(m.x + arm_x, m.y),
                        2.0,
                        plus_col,
                    );
                    c.stroke_line(
                        Vec2::new(m.x, m.y - arm_y),
                        Vec2::new(m.x, m.y + arm_y),
                        2.0,
                        plus_col,
                    );

                    // Subtle packed-item pips below the breathing `+` to convey contents tucked inside
                    if has_items && self.tab_rect.h >= 72.0 {
                        let count = self.contents.len().min(4);
                        let start_y = m.y + arm_y + 11.0;
                        let mut pip_col = theme.brass;
                        pip_col[3] = 0.42 + inhale * 0.45;
                        for k in 0..count {
                            c.fill_circle(
                                Vec2::new(self.tab_rect.center().x, start_y + k as f32 * 6.5),
                                1.8,
                                pip_col,
                            );
                        }
                    }
                }
            }
        }
        if self.body_rect.w > 4.0 && self.body_rect.h > 4.0 {
            c.fill_rounded_rect(self.body_rect, theme.radius, theme.pocket);
            c.stroke_rounded_rect(self.body_rect, theme.radius, 1.25, theme.rim);
            c.push_clip(self.body_rect);
            self.contents.draw(c, theme);
            c.pop_clip();
        }
    }
}

/// Top-level non-overlapping paper workspace: hosts an `Accordion`, edge `Pocket`s, and `Popup`s.
pub struct Desk {
    pub theme: Theme,
    pub text: TextEngine,
    pub main: Accordion,
    pub pockets: Vec<Pocket>,
    pub popups: Vec<Popup>,
    /// Blooming tree-driven wheel/spoke radial menu overlay.
    pub radial: RadialWheel,
    /// Speech and thought bubbles (see `say` / `think` / `voice`).
    pub(crate) bubbles: crate::bubble::BubbleLayer,
    /// Archival paper transcript overlay toggled by `WhatButton` (`WHAT?`).
    dialogue_sheet: crate::widgets::what::DialogueSheet,
    /// Cross-thread "please draw a frame" handle (see `waker`).
    waker: crate::wake::Waker,
    /// `var::changes()` as of the last drawn frame.
    seen_changes: u64,
    /// Where the keyboard focus ring is (see `focus` / `set_focus`).
    focus: Option<FocusAt>,
    /// The host's clipboard (`set_clipboard`); without one, copies go to temp files.
    clipboard: Option<crate::clipboard::ClipboardSink>,
    /// The reader's preferences, and whether they're saved (only once the host loaded them).
    user_prefs: crate::user_prefs::UserPrefs,
    persist_prefs: bool,
    prefs_panel: Option<crate::user_prefs::PrefsPanel>,
    /// The system voice for Read aloud (`set_narrator`), and the last WHAT? entry handed to it.
    narrator: Option<crate::speech::NarratorSink>,
    spoken_seq: u64,
    /// A screen reader is listening (the host says so): words go to it, not to Read aloud.
    screen_reader: bool,
    screen_reader_lines: Vec<(String, bool)>,
    /// Key presses standing in for a screen reader's actions, handled at the start of the next frame.
    injected: Vec<Event>,
    /// The glyph keyboard the app gave the desk (`set_keyboard`), floating over the dimmed desk while open.
    keyboard: Option<KeyboardOverlay>,
    /// A piece took the last `KeyAt`: drop the `Key` that came with it (it would type the same press twice).
    swallow_key: bool,
    /// The programmer's effort meter: shown?, smoothed load (frame work / frame budget), seconds since a sample.
    meter_shown: bool,
    meter_load: f32,
    meter_since: f32,
    popup_rect: Rect,
    viewport: Vec2,
    focused: bool,
}

/// The desk's glyph keyboard and how far it is faded in.
struct KeyboardOverlay {
    board: crate::widgets::keyboard::Keyboard,
    open: bool,
    fade: crate::motion::Spring,
}

impl Default for Desk {
    fn default() -> Self {
        Self::new()
    }
}

impl Desk {
    pub fn new() -> Self {
        let waker = crate::wake::Waker::default();
        Self {
            theme: Theme::default(),
            text: TextEngine::new(),
            main: Accordion::new(),
            pockets: Vec::new(),
            popups: Vec::new(),
            radial: RadialWheel::new(),
            bubbles: crate::bubble::BubbleLayer::new(waker.clone()),
            dialogue_sheet: crate::widgets::what::DialogueSheet::new(),
            waker,
            popup_rect: Rect::ZERO,
            seen_changes: crate::var::changes(),
            user_prefs: crate::user_prefs::UserPrefs::default(),
            persist_prefs: false,
            prefs_panel: None,
            narrator: None,
            spoken_seq: 0,
            screen_reader: false,
            screen_reader_lines: Vec::new(),
            injected: Vec::new(),
            keyboard: None,
            swallow_key: false,
            meter_shown: false,
            meter_load: 0.0,
            meter_since: 0.0,
            focus: None,
            clipboard: None,
            viewport: Vec2::new(800.0, 600.0),
            focused: true,
        }
    }

    /// Show (or hide) the effort meter: a thin bar along the window's bottom edge showing how much of each frame's time
    /// the drawing work takes (green, then amber, then red at the budget), dim while the app rests. A diagnostic for
    /// programmers: `PAPERPULP_FRAME_METER=1` turns it on for any desktop app without touching its code.
    pub fn show_frame_meter(&mut self, on: bool) {
        self.meter_shown = on;
        crate::var::note_change();
    }

    /// Whether the effort meter is showing.
    pub fn frame_meter_shown(&self) -> bool {
        self.meter_shown
    }

    /// The last frames' work as a share of a frame's time, smoothed over about half a second: 0 idle, 1 = the whole
    /// budget (more = frames are late). Measured by the host (`note_frame_work`); show it anywhere (a key, a gauge).
    pub fn frame_load(&self) -> f32 {
        self.meter_load
    }

    // roadmap: the host tells the desk what one frame cost: CPU seconds of work (layout, drawing, upload, submit; not
    // the wait for the screen) and the budget (one refresh interval). The load eases toward work / budget with a
    // half-second time constant measured in real time between samples, so a burst of frames and a lone frame after
    // a rest weigh what they lasted.
    /// Tell the desk one frame's work (seconds, not counting waits for the display) and its budget (seconds per frame).
    pub fn note_frame_work(&mut self, seconds: f32, budget: f32) {
        let sample = if budget > 0.0 { seconds / budget } else { 0.0 };
        if !sample.is_finite() {
            return;
        }
        let k = 1.0 - (-self.meter_since.max(1.0 / 240.0) / 0.5).exp();
        self.meter_load += (sample - self.meter_load) * k;
        self.meter_since = 0.0;
    }

    /// The meter: a faint track and a bar as long as the load (capped at the window), coloured by how close to the
    /// budget it runs; dim when nothing is due (the app is resting, the bar shows the last work).
    fn draw_frame_meter(canvas: &mut MeshCanvas, viewport: Vec2, load: f32, resting: bool) {
        let a = if resting { 0.4 } else { 1.0 };
        let h = 3.0;
        let y = viewport.y - h;
        canvas.fill_rect(Rect::new(0.0, viewport.y - 1.0, viewport.x, 1.0), [1.0, 1.0, 1.0, 0.12 * a]);
        let load = load.max(0.0);
        let (green, amber, red) = ([0.35, 0.85, 0.45], [0.98, 0.72, 0.20], [0.95, 0.30, 0.25]);
        let mix = |p: [f32; 3], q: [f32; 3], t: f32| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t, p[2] + (q[2] - p[2]) * t];
        let col = if load < 0.5 { green } else if load < 0.85 { mix(green, amber, (load - 0.5) / 0.35) } else { mix(amber, red, ((load - 0.85) / 0.15).min(1.0)) };
        canvas.fill_rect(Rect::new(0.0, y, viewport.x * load.min(1.0), h), [col[0], col[1], col[2], 0.9 * a]);
    }

    /// Give the desk a glyph keyboard to float over everything (dimmed) when opened: by its `opens_with` key, or
    /// `open_keyboard`. While open it takes every press and the real keyboard; Escape (or the board's own exits)
    /// closes it. One at a time: a second replaces the first.
    pub fn set_keyboard(&mut self, board: crate::widgets::keyboard::Keyboard) {
        self.keyboard = Some(KeyboardOverlay { board, open: false, fade: crate::motion::Spring::snappy(0.0) });
    }

    /// Open the keyboard (`set_keyboard`); its knobs and toggles are remembered, for Escape.
    pub fn open_keyboard(&mut self) {
        if let Some(k) = &mut self.keyboard {
            if !k.open {
                k.open = true;
                k.board.on_open();
                k.fade.set_target(1.0);
            }
        }
    }

    /// Close the keyboard, keeping its settings as they are.
    pub fn close_keyboard(&mut self) {
        if let Some(k) = &mut self.keyboard {
            k.open = false;
            k.fade.set_target(0.0);
        }
    }

    /// Whether the keyboard overlay is open.
    pub fn keyboard_open(&self) -> bool {
        self.keyboard.as_ref().is_some_and(|k| k.open)
    }

    /// Where a real key sits: the open keyboard takes it, or its opener opens it, or an engaged piece takes it.
    /// Returns whether it was taken (then the `Key` that follows is dropped).
    fn key_at(&mut self, ev: &Event, viewport: Vec2) -> bool {
        let Event::KeyAt { pos, .. } = *ev else { return false };
        if let Some(k) = &mut self.keyboard {
            if k.open {
                let area = k.board.overlay_rect(viewport);
                let _ = k.board.board_input(ev, area);
                if k.board.take_close() {
                    self.close_keyboard();
                }
                return true;
            }
            let free = !self.radial.is_open() && self.popups.is_empty() && !self.main.wants_keyboard();
            if free && k.board.opener() == Some(pos) {
                self.open_keyboard();
                return true;
            }
        }
        if self.main.wants_keyboard() && self.main.input(ev).consumed {
            return true;
        }
        self.pockets.iter_mut().any(|p| p.open && p.contents.wants_keyboard() && p.contents.input(ev).consumed)
    }

    /// Choose an automatic layout strategy (`LayoutStyle::Shelf`, `LayoutStyle::Stack`, or `LayoutStyle::Bookends`).
    pub fn with_layout(mut self, style: LayoutStyle) -> Self {
        self.main.style = style;
        self
    }

    /// Switch the automatic layout strategy at runtime (takes effect immediately on the next frame).
    pub fn set_layout(&mut self, style: LayoutStyle) {
        self.main.style = style;
    }

    /// Add a bound instrument and get back its live mutable `Var<T>` handle.
    pub fn add_bound<P: BoundPiece>(&mut self, piece: P) -> Var<P::Value> {
        self.main.add_bound(piece)
    }

    /// Add a single-line or wrapped `TextInput` and get back its live `TextVar` handle.
    pub fn add_text(&mut self, input: TextInput) -> TextVar {
        self.main.add_text(input)
    }

    /// Add a momentary `Button` and get back its live `PulseVar` handle (`take_pressed()`).
    pub fn add_button(&mut self, button: Button) -> PulseVar {
        self.main.add_button(button)
    }

    /// Add any `BoundPiece` and get back a unified `PieceHandle<Var<T>>` that works as BOTH
    /// a live reactive `Var<T>` (via `Deref`: `h.get()`, `h.set(...)`) AND a `Speaker`
    /// (`desk.say(&h, "...")`, `desk.ask(&h, ...)`).
    pub fn add_handle<P: BoundPiece>(&mut self, piece: P) -> PieceHandle<Var<P::Value>> {
        let var = piece.var();
        let id = PieceId(self.main.add(piece));
        PieceHandle::new(id, var)
    }

    /// Add a momentary `Button` and get back a unified `PieceHandle<PulseVar>`.
    pub fn add_button_handle(&mut self, button: Button) -> PieceHandle<PulseVar> {
        let var = button.var();
        let id = PieceId(self.main.add(button));
        PieceHandle::new(id, var)
    }

    /// Add a `TextInput` and get back a unified `PieceHandle<TextVar>`.
    pub fn add_text_handle(&mut self, input: TextInput) -> PieceHandle<TextVar> {
        let var = input.var();
        let id = PieceId(self.main.add(input));
        PieceHandle::new(id, var)
    }

    // ── Beginner-friendly one-liner helpers (each returns a unified `PieceHandle`) ──

    /// Add a `DialGauge` (e.g. `DialGauge::percent("Fuel", 75.0)`) and get its unified handle.
    pub fn gauge(&mut self, gauge: crate::widgets::DialGauge) -> PieceHandle<Var<f32>> {
        self.add_handle(gauge)
    }

    /// Add a `BarMeter` (e.g. `BarMeter::percent("Load", 40.0)`) and get its unified handle.
    pub fn bar(&mut self, meter: crate::widgets::BarMeter) -> PieceHandle<Var<f32>> {
        self.add_handle(meter)
    }

    /// Add a `CabinProgress` blueprint-to-log-cabin progress meter and get its unified handle.
    pub fn cabin(&mut self, progress: crate::widgets::CabinProgress) -> PieceHandle<Var<f32>> {
        self.add_handle(progress)
    }

    /// Add a `DigitalReadout` (LCD or LED tile) and get its unified handle.
    pub fn readout(&mut self, tile: crate::widgets::DigitalReadout) -> PieceHandle<Var<f32>> {
        self.add_handle(tile)
    }

    /// Add a `ToggleSwitch` in one line and get its unified handle.
    pub fn toggle(&mut self, title: impl Into<String>, initial: bool) -> PieceHandle<Var<bool>> {
        self.add_handle(crate::widgets::ToggleSwitch::new(title, initial))
    }

    /// Add a `Button` in one line and get its unified `PieceHandle<PulseVar>`.
    pub fn button(&mut self, label: impl Into<String>) -> PieceHandle<PulseVar> {
        self.add_button_handle(Button::new(label))
    }

    /// Add a multi-position rotary `WaferSwitch` in one line.
    pub fn wafer(
        &mut self,
        title: impl Into<String>,
        labels: &[&str],
        initial: usize,
    ) -> PieceHandle<Var<usize>> {
        self.add_handle(crate::widgets::WaferSwitch::new(title, labels.iter().copied()).with_initial(initial))
    }

    /// Add a guarded safety toggle (`GuardSwitch`) in one line.
    pub fn guard(&mut self, title: impl Into<String>, initial: bool) -> PieceHandle<Var<bool>> {
        self.add_handle(crate::widgets::GuardSwitch::new(title, initial))
    }

    /// Add a padlock lockout disconnect (`LockoutSwitch`) in one line.
    pub fn lockout(&mut self, title: impl Into<String>, initial: bool) -> PieceHandle<Var<bool>> {
        self.add_handle(crate::widgets::LockoutSwitch::new(title, initial))
    }

    /// Add a `Sparkline` trend meter in one line and get its unified `PieceHandle<SparkVar>`.
    pub fn sparkline(
        &mut self,
        title: impl Into<String>,
        window_secs: f64,
    ) -> PieceHandle<crate::widgets::SparkVar> {
        let var = crate::widgets::SparkVar::new(256);
        let id = self.add(crate::widgets::Sparkline::new(title, var.clone()).with_window_secs(window_secs));
        PieceHandle::new(id, var)
    }

    /// Chronological log of all speech, thought, and question bubbles spoken on this desk
    /// (retained even after bubbles fade out after 6 seconds).
    pub fn dialogue_log(&self) -> crate::bubble::DialogueLog {
        self.bubbles.voice.log()
    }

    /// Open the `WHAT?` dialogue history paper sheet over the desk.
    pub fn open_dialogue_log(&mut self) {
        self.dialogue_sheet.set_open(true);
    }

    /// Close the `WHAT?` dialogue history paper sheet.
    pub fn close_dialogue_log(&mut self) {
        self.dialogue_sheet.set_open(false);
    }

    /// Whether the `WHAT?` dialogue history paper sheet is currently open.
    pub fn is_dialogue_log_open(&self) -> bool {
        self.dialogue_sheet.is_open()
    }

    /// Default directory where the dialogue logbook's `Save` prompt writes `.txt` files.
    pub fn set_dialogue_save_dir(&mut self, dir: impl Into<std::path::PathBuf>) {
        self.dialogue_sheet.save_dir = Some(dir.into());
    }

    /// Export the current chronological dialogue log as a standalone readable/saveable [`Book`](crate::widgets::Book).
    pub fn dialogue_log_book(&self, title: impl Into<String>) -> crate::widgets::Book {
        self.bubbles.voice.log().to_book(title)
    }

    /// Add a compact stackable hand-to-ear button wired directly to this desk's dialogue logbook.
    pub fn add_what_button(&mut self) -> PieceId {
        let btn = crate::widgets::WhatButton::new(
            self.bubbles.voice.log(),
            self.dialogue_sheet.open.clone(),
        );
        self.add(btn)
    }

    /// Add a stackable `RadialTrigger` whose click blooms a tree-structured spoke wheel right beside the pointer.
    /// Poll the returned `RadialVar::take()` each frame for chosen leaf command IDs.
    pub fn add_radial(&mut self, trigger: RadialTrigger) -> RadialVar {
        let choice = trigger.choice_var();
        self.main.add(trigger);
        choice
    }

    /// Programmatically bloom a radial spoke wheel at `anchor` anywhere on the desk.
    pub fn open_radial(
        &mut self,
        title: impl Into<String>,
        anchor: Vec2,
        nodes: Vec<RadialNode>,
    ) -> RadialVar {
        let choice = RadialVar::new();
        self.open_radial_with(title, anchor, nodes, choice.clone());
        choice
    }

    /// Programmatically bloom a radial spoke wheel delivering its chosen command into an existing `RadialVar`.
    pub fn open_radial_with(
        &mut self,
        title: impl Into<String>,
        anchor: Vec2,
        nodes: Vec<RadialNode>,
        target: RadialVar,
    ) {
        self.radial.set_text_scale(self.theme.text_scale);
        self.radial.open(title, anchor, self.viewport, nodes, target);
    }

    /// Add any instrument (or nested `Accordion::vertical(...)`) onto the primary folding accordion.
    pub fn add<P: Piece + 'static>(&mut self, piece: P) -> PieceId {
        PieceId(self.main.add(piece))
    }

    /// How much of the spare room a desk piece gets (see `Accordion::set_share`).
    pub fn set_share(&mut self, id: PieceId, share: f32) {
        self.main.set_share(id.0, share);
    }

    /// Index of the piece added to the desk most recently. `add` returns the index directly; `add_bound`,
    /// `add_button`, `add_text` and `add_radial` return the piece's value handle instead, so call this right after
    /// them when that piece should also be able to `say`, `think` or `ask`.
    pub fn last_added(&self) -> PieceId {
        PieceId(self.main.len().saturating_sub(1))
    }

    /// `speaker` says `text` in a speech bubble. A speaker is a piece (the index `add` returned), a pocket
    /// (the `PocketId` `add_pocket` returned), or `Speaker::InPocket(pocket, index)`.
    /// Chain `.for_secs(n)`, `.until_clicked()` or `.choices(&[(label, id)])`; keep the handle to read the answer.
    pub fn say(&self, speaker: impl Into<Speaker>, text: impl Into<String>) -> crate::bubble::Bubble {
        let sp = speaker.into();
        let b = self.bubbles.voice.say(sp, text);
        self.bubbles.voice.log().fill_metadata(b.seq(), &self.speaker_name(sp), self.bubbles.now());
        b
    }

    /// `speaker` thinks `text` in a thought bubble (musings, hints, suspicions).
    pub fn think(&self, speaker: impl Into<Speaker>, text: impl Into<String>) -> crate::bubble::Bubble {
        let sp = speaker.into();
        let b = self.bubbles.voice.think(sp, text);
        self.bubbles.voice.log().fill_metadata(b.seq(), &self.speaker_name(sp), self.bubbles.now());
        b
    }

    /// `speaker` asks `text`, offering `choices` as `(label, id)` pairs on a star menu. Read the answer from the
    /// handle (`Answer::Choice(id)`); nothing is ever answered by default.
    pub fn ask(&self, speaker: impl Into<Speaker>, text: impl Into<String>, choices: &[(&str, &str)]) -> crate::bubble::Bubble {
        let sp = speaker.into();
        let b = self.bubbles.voice.ask(sp, text, choices);
        self.bubbles.voice.log().fill_metadata(b.seq(), &self.speaker_name(sp), self.bubbles.now());
        b
    }

    fn speaker_name(&self, speaker: Speaker) -> String {
        match speaker {
            Speaker::Piece(id) | Speaker::Spot(id, _) => {
                self.main.title_at(id.0).unwrap_or("Piece").to_string()
            }
            Speaker::Pocket(id) => {
                self.pockets.get(id.0).map(|p| p.title.clone()).unwrap_or_else(|| String::from("Pocket"))
            }
            Speaker::InPocket(id, idx) => self
                .pockets
                .get(id.0)
                .and_then(|p| p.contents.title_at(idx))
                .unwrap_or("Pocket")
                .to_string(),
        }
    }

    /// Where `clipboard::copy` sends text: the system clipboard, installed by the host (the desktop host does this
    /// itself). Return `Err` when it can't; the text then goes to a temp file instead.
    pub fn set_clipboard(&mut self, sink: impl FnMut(&str) -> Result<(), String> + 'static) {
        self.clipboard = Some(Box::new(sink));
    }

    /// Cloneable, thread-safe handle any thread can use to ask for a frame (e.g. after pushing new data).
    /// Wakes coalesce to one per frame. Hosts connect it to their event loop with `Waker::set_hook`.
    pub fn waker(&self) -> crate::wake::Waker {
        self.waker.clone()
    }

    /// A cloneable, thread-safe handle for making pieces talk from other threads (wakes the desk itself).
    pub fn voice(&self) -> crate::bubble::Voice {
        self.bubbles.voice.clone()
    }

    /// Screen rects of the balloons currently shown (for tests and overlap checks).
    pub fn bubble_rects(&self) -> Vec<Rect> {
        self.bubbles.balloon_rects()
    }

    fn layout_bubbles(&mut self, viewport: Vec2, dt: f32) {
        self.bubbles.step();
        let now = self.bubbles.now();
        let log = self.bubbles.voice.log();
        log.resolve_missing_names(|sp| self.speaker_name(sp), now);
        // Everything a bubble might cover, tagged with who it is (covering a talker costs more).
        let mut obstacles: Vec<(Speaker, Rect)> = self
            .main
            .placements()
            .into_iter()
            .enumerate()
            .filter(|(_, p)| p.rect.w > 0.5 && p.rect.h > 0.5)
            .map(|(i, p)| (Speaker::Piece(PieceId(i)), p.rect))
            .collect();
        for (i, p) in self.pockets.iter().enumerate() {
            for r in [p.tab_rect, p.body_rect] {
                if r.w > 0.5 && r.h > 0.5 {
                    obstacles.push((Speaker::Pocket(PocketId(i)), r));
                }
            }
        }
        let speakers = self.bubbles.speakers();
        let resolved: Vec<(Speaker, Rect)> =
            speakers.into_iter().filter_map(|s| self.speaker_rect(s).map(|r| (s, r))).collect();
        // Characters sharing a card are talkers in their own right: covering one costs the talker penalty.
        obstacles.extend(resolved.iter().filter(|(s, _)| matches!(s, Speaker::Spot(..))).copied());
        let mut forbidden = self.main.urgent_rects();
        if self.popup_rect.w > 0.5 && self.popup_rect.h > 0.5 {
            forbidden.push(self.popup_rect);
        }
        let controls = self.main.control_rects();
        let scale = self.theme.text_scale;
        self.bubbles.layout(&mut self.text, scale, viewport, dt, &resolved, &obstacles, &controls, &forbidden);
    }

    /// The main-desk piece holding the keyboard focus (for a piece inside a nested column, the column), if any.
    /// `None` also while the focus is on a pocket or a bubble.
    pub fn focus(&self) -> Option<PieceId> {
        match &self.focus {
            Some(FocusAt::Main(path)) => path.first().copied().map(PieceId),
            _ => None,
        }
    }

    /// Move the keyboard focus to a main-desk piece (`None` clears it).
    pub fn set_focus(&mut self, id: Option<PieceId>) {
        self.focus = id.filter(|i| i.0 < self.main.len()).map(|i| FocusAt::Main(vec![i.0]));
    }

    /// Files were dropped on the window (`at`: the pointer, if the host knows it). They go to a piece that takes files:
    /// the one under the pointer, else the focused one, else the first in Tab order. That piece takes the focus.
    /// Returns whether anyone took them. The desktop host calls this; call it yourself to feed files in from elsewhere.
    pub fn drop_files(&mut self, paths: &[std::path::PathBuf], at: Option<Vec2>) -> bool {
        self.files_hovering(false);
        if paths.is_empty() {
            return false;
        }
        let takers: Vec<(FocusAt, Rect)> = self.focusables().into_iter().filter(|(t, _)| self.accepts_files_at(t)).collect();
        let pick = at
            .and_then(|p| takers.iter().find(|(_, r)| r.contains(p)))
            .or_else(|| self.focus.as_ref().and_then(|f| takers.iter().find(|(t, _)| t.same(f))))
            .or(takers.first())
            .map(|(t, _)| t.clone());
        let Some(target) = pick else { return false };
        let took = match &target {
            FocusAt::Main(path) => self.main.drop_files_at(path, paths, at).consumed,
            FocusAt::InPocket(pi, path) => self.pockets.get_mut(*pi).is_some_and(|p| p.contents.drop_files_at(path, paths, at).consumed),
            _ => false,
        };
        if took {
            self.focus = Some(target);
            crate::var::note_change();
        }
        took
    }

    /// Files are (or stop being) dragged over the window: pieces that take files light up.
    pub fn files_hovering(&mut self, on: bool) {
        self.main.files_hovering(on);
        for pocket in &mut self.pockets {
            pocket.contents.files_hovering(on);
        }
        crate::var::note_change();
    }

    fn accepts_files_at(&self, at: &FocusAt) -> bool {
        match at {
            FocusAt::Main(path) => self.main.accepts_files_at(path),
            FocusAt::InPocket(pi, path) => self.pockets.get(*pi).is_some_and(|p| p.contents.accepts_files_at(path)),
            _ => false,
        }
    }

    /// Everything the keyboard can focus, in Tab order: the desk's pieces (into open nested columns), then each
    /// pocket's tab and, when it's open, the pieces inside, then the bubbles on screen.
    fn focusables(&self) -> Vec<(FocusAt, Rect)> {
        let mut out = Vec::new();
        let mut main = Vec::new();
        self.main.focusables(&[], &mut main);
        out.extend(main.into_iter().map(|(p, r)| (FocusAt::Main(p), r)));
        for (pi, pocket) in self.pockets.iter().enumerate() {
            if pocket.tab_rect.w > 1.0 && pocket.tab_rect.h > 1.0 {
                out.push((FocusAt::PocketTab(pi), pocket.tab_rect));
            }
            if pocket.open && pocket.body_rect.w > 4.0 && pocket.body_rect.h > 4.0 {
                let mut inner = Vec::new();
                pocket.contents.focusables(&[], &mut inner);
                out.extend(inner.into_iter().map(|(p, r)| (FocusAt::InPocket(pi, p), r)));
            }
        }
        out.extend(self.bubbles.focusables().into_iter().map(|(b, r)| (FocusAt::Bubble(b), r)));
        out
    }

    /// Give a key to whatever has the focus. Returns whether it was used.
    fn key_to_focus(&mut self, at: &FocusAt, key: Key) -> bool {
        match at {
            FocusAt::Main(path) => self.main.key_at(path, key).consumed,
            FocusAt::InPocket(pi, path) => self.pockets.get_mut(*pi).is_some_and(|p| p.contents.key_at(path, key).consumed),
            FocusAt::PocketTab(pi) => match (self.pockets.get_mut(*pi), key) {
                (Some(pocket), Key::Enter | Key::Space) => {
                    pocket.toggle();
                    if pocket.open && pocket.slide.value < 0.25 {
                        pocket.slide.value = 0.25;
                    }
                    true
                }
                _ => false,
            },
            FocusAt::Bubble(b) => matches!(key, Key::Enter | Key::Space) && self.bubbles.activate(b),
        }
    }

    /// Handle a key with nobody engaged: whatever has the focus first, then navigation. Returns whether it was used.
    fn focus_key(&mut self, key: Key) -> bool {
        if let Some(at) = self.focus.clone() {
            if self.key_to_focus(&at, key) {
                return true;
            }
        }
        let items = self.focusables();
        let n = items.len();
        let current = self.focus.as_ref().and_then(|f| items.iter().position(|(t, _)| t.same(f)));
        match key {
            Key::Escape if self.focus.is_some() => {
                self.focus = None;
                true
            }
            Key::Tab | Key::BackTab if n > 0 => {
                let next = match (current, key == Key::Tab) {
                    (None, true) => 0,
                    (None, false) => n - 1,
                    (Some(i), true) => (i + 1) % n,
                    (Some(i), false) => (i + n - 1) % n,
                };
                self.focus = Some(items[next].0.clone());
                true
            }
            Key::Left | Key::Right | Key::Up | Key::Down if n > 0 => {
                let Some(from) = current else {
                    // Nothing focused (or it went away): arrows start at the first place.
                    self.focus = Some(items[0].0.clone());
                    return true;
                };
                let dir = match key {
                    Key::Left => Vec2::new(-1.0, 0.0),
                    Key::Right => Vec2::new(1.0, 0.0),
                    Key::Up => Vec2::new(0.0, -1.0),
                    _ => Vec2::new(0.0, 1.0),
                };
                let rects: Vec<Rect> = items.iter().map(|(_, r)| *r).collect();
                if let Some(to) = nearest_in_direction(&rects, from, dir) {
                    self.focus = Some(items[to].0.clone());
                }
                true
            }
            _ => false,
        }
    }

    /// Where the focus ring goes, if the focus is on something visible.
    fn focus_rect(&self) -> Option<(Rect, bool)> {
        let at = self.focus.as_ref()?;
        self.focusables().into_iter().find(|(t, _)| t.same(at)).map(|(t, r)| (r, matches!(t, FocusAt::Bubble(_))))
    }

    /// Attach an edge pocket folder. The returned id lets the pocket (or pieces inside it) talk.
    pub fn add_pocket(&mut self, mut pocket: Pocket) -> PocketId {
        pocket.awake = self.focused;
        let idx = self.pockets.len();
        self.pockets.push(pocket);
        PocketId(idx)
    }

    pub fn pocket(&self, id: PocketId) -> Option<&Pocket> {
        self.pockets.get(id.0)
    }

    pub fn pocket_mut(&mut self, id: PocketId) -> Option<&mut Pocket> {
        self.pockets.get_mut(id.0)
    }

    /// Where `speaker` is on screen right now. A piece inside a *closed* pocket speaks through the pocket's tab
    /// (muffled, as it were), so its words are never lost behind the folder.
    fn speaker_rect(&self, speaker: Speaker) -> Option<Rect> {
        let usable = |r: Rect| (r.w > 0.5 && r.h > 0.5).then_some(r);
        match speaker {
            Speaker::Piece(id) => self.main.placements().get(id.0).and_then(|p| usable(p.rect)),
            Speaker::Spot(i, spot) => {
                let p = self.main.placements().get(i.0).copied()?;
                let drawn_in_full = matches!(p.fold, Fold::Open | Fold::Compact);
                if drawn_in_full { usable(spot.within(p.rect)).or_else(|| usable(p.rect)) } else { usable(p.rect) }
            }
            Speaker::Pocket(id) => {
                let p = self.pockets.get(id.0)?;
                usable(p.tab_rect).or_else(|| usable(p.body_rect))
            }
            Speaker::InPocket(id, i) => {
                let p = self.pockets.get(id.0)?;
                let inside = (p.open && p.body_rect.w > 0.5)
                    .then(|| p.contents.placements().get(i).and_then(|pl| usable(pl.rect)))
                    .flatten();
                inside.or_else(|| usable(p.tab_rect))
            }
        }
    }

    /// Show a non-overlapping-first paper popup notice.
    /// Show a notice banner. Newest shows first. Keep the handle to retire the notice yourself once whatever it
    /// asked for has happened, or to see whether the user closed it.
    pub fn popup(&mut self, popup: Popup) -> crate::widgets::PopupHandle {
        let handle = popup.handle();
        self.popups.push(popup);
        handle
    }

    /// Step global text readability scale (Ctrl+ / Ctrl-) immediately on the current frame.
    pub fn zoom_text(&mut self, delta: f32) {
        self.theme.text_scale = crate::text_size::clamp_scale(self.theme.text_scale + delta);
        self.remember_text_scale();
    }

    /// Reset global text readability scale back to 1.0 (Ctrl+0).
    pub fn reset_text_scale(&mut self) {
        self.theme.text_scale = 1.0;
        self.remember_text_scale();
    }

    fn remember_text_scale(&mut self) {
        let mut p = self.user_prefs.clone();
        p.text_scale = self.theme.text_scale;
        self.set_user_prefs(p);
    }

    // ----- The reader's preferences, Read aloud, screen readers ---------------------------------------------------

    /// Load the reader's saved preferences (shared by every PaperPulp app) and save changes from now on. The
    /// desktop host does this; a desk that never calls it uses defaults and never touches the file.
    pub fn load_user_prefs(&mut self) {
        self.persist_prefs = true;
        let p = crate::user_prefs::UserPrefs::load();
        self.set_user_prefs(p);
    }

    pub fn user_prefs(&self) -> &crate::user_prefs::UserPrefs {
        &self.user_prefs
    }

    /// Change the reader's preferences: applied at once, shown in the panel, saved if loaded from disk.
    pub fn set_user_prefs(&mut self, p: crate::user_prefs::UserPrefs) {
        p.apply();
        self.theme.text_scale = p.text_scale;
        if let Some(panel) = &self.prefs_panel {
            panel.show(&p);
        }
        if p != self.user_prefs {
            self.user_prefs = p;
            if self.persist_prefs {
                let _ = self.user_prefs.save();
            }
        }
    }

    /// Add the preferences pocket (a gear tab on the left edge; `show_tab: false` hides the tab and keeps only the
    /// Cmd/Ctrl+, shortcut, for kiosks). The desktop host adds it; an app can call this to place it earlier.
    pub fn add_prefs_panel(&mut self, show_tab: bool) {
        if let Some(panel) = &self.prefs_panel {
            if let Some(p) = self.pockets.get_mut(panel.pocket) {
                p.tab_hidden = !show_tab;
            }
            return;
        }
        let (mut pocket, panel) = crate::user_prefs::PrefsPanel::build(&self.user_prefs, self.pockets.len());
        pocket.tab_hidden = !show_tab;
        self.pockets.push(pocket);
        self.prefs_panel = Some(panel);
    }

    /// Open or close the preferences (what Cmd/Ctrl+, does). Opening puts the focus on its first control.
    pub fn toggle_prefs(&mut self) {
        if self.prefs_panel.is_none() {
            self.add_prefs_panel(false);
        }
        let Some(pi) = self.prefs_panel.as_ref().map(|p| p.pocket) else { return };
        let Some(pocket) = self.pockets.get_mut(pi) else { return };
        pocket.toggle();
        if pocket.open {
            pocket.slide.value = pocket.slide.value.max(0.25);
            self.focus = Some(FocusAt::InPocket(pi, vec![0]));
        } else if matches!(&self.focus, Some(FocusAt::InPocket(p, _)) if *p == pi) {
            self.focus = (!pocket.tab_hidden).then_some(FocusAt::PocketTab(pi));
        }
        crate::var::note_change();
    }

    pub fn prefs_open(&self) -> bool {
        self.prefs_panel.as_ref().and_then(|p| self.pockets.get(p.pocket)).is_some_and(|p| p.open)
    }

    /// The voice Read aloud speaks with (the desktop host installs the system's).
    pub fn set_narrator(&mut self, sink: impl FnMut(crate::speech::Utterance) + 'static) {
        self.narrator = Some(Box::new(sink));
    }

    /// The host says a screen reader is (or isn't) listening. While one is, everything that would be read aloud
    /// goes to it instead (`take_screen_reader_lines`), so two voices never talk over each other.
    pub fn set_screen_reader_active(&mut self, on: bool) {
        self.screen_reader = on;
    }

    pub fn screen_reader_active(&self) -> bool {
        self.screen_reader
    }

    /// Lines for the screen reader to announce, with whether each should interrupt (for the host's live region).
    pub fn take_screen_reader_lines(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.screen_reader_lines)
    }

    // roadmap: see `access`. Walk the Tab-order places; for each, make sure its containers exist (a group per
    // nested column, a group per pocket) and hang it under the innermost one. Bubbles hang off the root.
    /// The desk as a screen reader sees it (see `access`).
    pub fn access_tree(&self) -> crate::access::AccessTree {
        use crate::access::{group, id_for, path_text, AccessNode, AccessTree, ROOT_ID};
        let mut tree = AccessTree::default();
        let mut made: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for (at, rect) in self.focusables() {
            let (id, parent, desc) = match &at {
                FocusAt::Main(path) => {
                    let mut parent = ROOT_ID;
                    for depth in 1..path.len() {
                        let prefix = &path[..depth];
                        let gid = id_for(&format!("main {}", path_text(prefix)));
                        if made.insert(gid) {
                            let name = self.main.describe_at(prefix).map(|d| d.name).unwrap_or_default();
                            let r = self.main.rect_at(prefix).unwrap_or(Rect::ZERO);
                            tree.nodes.push(group(gid, parent, r, name));
                        }
                        parent = gid;
                    }
                    let d = self.main.describe_at(path).unwrap_or_default();
                    (id_for(&format!("main {}", path_text(path))), parent, d)
                }
                FocusAt::PocketTab(pi) | FocusAt::InPocket(pi, _) => {
                    let Some(pocket) = self.pockets.get(*pi) else { continue };
                    let pid = id_for(&format!("pocket {pi}"));
                    if made.insert(pid) {
                        let r = pocket.tab_rect.union(pocket.body_rect);
                        tree.nodes.push(group(pid, ROOT_ID, r, pocket.title.clone()));
                    }
                    match &at {
                        FocusAt::PocketTab(_) => {
                            let d = self.describe_place(&at).unwrap_or_default();
                            (id_for(&format!("pocket {pi} tab")), pid, d)
                        }
                        FocusAt::InPocket(_, path) => {
                            let mut parent = pid;
                            for depth in 1..path.len() {
                                let prefix = &path[..depth];
                                let gid = id_for(&format!("pocket {pi} {}", path_text(prefix)));
                                if made.insert(gid) {
                                    let name = pocket.contents.describe_at(prefix).map(|d| d.name).unwrap_or_default();
                                    let r = pocket.contents.rect_at(prefix).unwrap_or(Rect::ZERO);
                                    tree.nodes.push(group(gid, parent, r, name));
                                }
                                parent = gid;
                            }
                            let d = pocket.contents.describe_at(path).unwrap_or_default();
                            (id_for(&format!("pocket {pi} {}", path_text(path))), parent, d)
                        }
                        _ => unreachable!(),
                    }
                }
                FocusAt::Bubble(b) => {
                    let d = self.describe_place(&at).unwrap_or_default();
                    (id_for(&format!("bubble {}", b.seq())), ROOT_ID, d)
                }
            };
            if self.focus.as_ref().is_some_and(|f| f.same(&at)) {
                tree.focus = Some(id);
            }
            tree.nodes.push(AccessNode { id, parent, rect, desc, focusable: true });
        }
        tree
    }

    /// Do what a screen reader asks of the place with id `id` (from `access_tree`): move the focus there, and for
    /// the other actions press the key a keyboard user would (Space to press, + / - to step). Returns whether the
    /// place was found. The key is handled in the next frame, with all the usual routing.
    pub fn access_action(&mut self, id: u64, action: crate::access::AccessAction) -> bool {
        use crate::access::{AccessAction, id_for, path_text};
        let address = |at: &FocusAt| match at {
            FocusAt::Main(p) => format!("main {}", path_text(p)),
            FocusAt::PocketTab(pi) => format!("pocket {pi} tab"),
            FocusAt::InPocket(pi, p) => format!("pocket {pi} {}", path_text(p)),
            FocusAt::Bubble(b) => format!("bubble {}", b.seq()),
        };
        let Some((at, _)) = self.focusables().into_iter().find(|(at, _)| id_for(&address(at)) == id) else { return false };
        // Pages: a book has no "+", so stepping it turns its pages instead.
        let paged = self.describe_place(&at).is_some_and(|d| d.actions.pages && !d.actions.increment);
        self.focus = Some(at);
        let key = match action {
            AccessAction::Focus => None,
            AccessAction::Click => Some(Key::Space),
            AccessAction::Increment if paged => Some(Key::PageDown),
            AccessAction::Decrement if paged => Some(Key::PageUp),
            AccessAction::Increment => Some(Key::Char('+')),
            AccessAction::Decrement => Some(Key::Char('-')),
            AccessAction::NextPage => Some(Key::PageDown),
            AccessAction::PreviousPage => Some(Key::PageUp),
        };
        if let Some(k) = key {
            self.injected.push(Event::Key(k));
        }
        crate::var::note_change();
        true
    }

    fn describe_place(&self, at: &FocusAt) -> Option<crate::describe::Description> {
        use crate::describe::{Description, Role};
        match at {
            FocusAt::Main(path) => self.main.describe_at(path),
            FocusAt::InPocket(pi, path) => self.pockets.get(*pi)?.contents.describe_at(path),
            FocusAt::PocketTab(pi) => {
                let p = self.pockets.get(*pi)?;
                Some(Description::new(Role::Button, p.title.clone()).value(if p.open { "open" } else { "closed" }).clickable())
            }
            FocusAt::Bubble(b) => {
                let entry = self.bubbles.voice.log().entries().into_iter().find(|e| e.seq == b.seq());
                let text = entry.map(|e| crate::speech::spoken_entry(&e).0).unwrap_or_else(|| b.text());
                Some(Description::new(Role::Label, text).clickable())
            }
        }
    }

    /// The place with the focus, described in words.
    pub fn describe_focus(&self) -> Option<crate::describe::Description> {
        self.describe_place(self.focus.as_ref()?)
    }

    /// Read the focused place aloud: its summary, then any long text (a book's open pages, a log's last run).
    /// Pressed again while reading, it stops. Always spoken: the reader asked.
    pub fn read_focused(&mut self) {
        let words = self.describe_focus().map(|d| d.read_out()).unwrap_or_else(|| "Nothing is focused. Press Tab to move to something.".into());
        crate::speech::say(words, crate::speech::SpeechKind::Requested);
    }

    // roadmap: new WHAT? entries (by sequence number) become utterances alongside anything pieces asked to say;
    // each is sent to the screen reader if one is listening, else to the narrator if the reader wants that kind.
    // The sequence mark always advances, so switching Read aloud on later doesn't replay the backlog.
    fn deliver_speech(&mut self) {
        let mut out = Vec::new();
        let log = self.bubbles.voice.log();
        for e in log.entries() {
            if e.seq > self.spoken_seq && !e.speaker_name.is_empty() {
                self.spoken_seq = e.seq;
                let (text, kind) = crate::speech::spoken_entry(&e);
                out.push(crate::speech::Utterance { text, kind, interrupt: false, rate: 1.0 });
            }
        }
        out.extend(crate::speech::take());
        for mut u in out {
            if self.screen_reader {
                self.screen_reader_lines.push((u.text, u.interrupt));
            } else if crate::speech::wanted(u.kind, &self.user_prefs.read_aloud) {
                if let Some(narrator) = self.narrator.as_mut() {
                    u.rate = self.user_prefs.speech_rate;
                    narrator(u);
                } else if u.kind == crate::speech::SpeechKind::Requested {
                    // Asked for, and there's no voice: say so rather than stay silent.
                    let _ = self.popup(crate::widgets::Popup::text(
                        "No voice is available here. Read aloud uses the system's speech: built into macOS and \
                         Windows; on Linux and the Raspberry Pi, install speech-dispatcher (sudo apt install \
                         speech-dispatcher).",
                    ));
                }
            }
        }
    }

    /// Tell the desk whether its window has focus. Unfocused, breathing hints freeze in place and
    /// stop asking for frames; everything else (live data, springs, input) carries on.
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        self.main.set_awake(focused);
        for pocket in &mut self.pockets {
            pocket.awake = focused;
            pocket.contents.set_awake(focused);
        }
        self.radial.set_awake(focused);
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn layout(&mut self, viewport: Vec2) {
        self.viewport = viewport;
        let pad = if viewport.x < 100.0 || viewport.y < 40.0 { 2.0 } else { 10.0 };
        let mut area = Rect::from_size(viewport.x, viewport.y).inset(pad, pad);

        self.popup_rect = Rect::ZERO;
        if let Some(p) = self.popups.last() {
            if !p.dismissed {
                let desired = (44.0 * self.theme.text_scale.max(1.0)).min(92.0);
                let banner_h = desired.min(area.h * 0.42).max(12.0_f32.min(area.h));
                let (top, rest) = area.split_top(banner_h, 6.0);
                self.popup_rect = top;
                area = rest;
            }
        }

        for pocket in &mut self.pockets {
            area = pocket.carve_lane(area);
        }

        crate::text_size::set_reader_scale(self.theme.text_scale);
        self.main.layout(area);
    }

    /// Same-frame immediate input -> physics -> layout -> draw pipeline.
    /// Open the radial wheel and attach up to 3 recent dialogue notes (within the last 24 hours)
    /// spoken by `speaker`, so the user can glance at what that piece said under its star menu.
    fn open_radial_with_history(&mut self, speaker: Option<Speaker>, req: RadialRequest, viewport: Vec2) {
        self.radial.set_text_scale(self.theme.text_scale);
        self.radial.open(req.title, req.anchor, viewport, req.nodes, req.target);
        if let Some(sp) = speaker {
            let now = self.bubbles.now();
            let recent = self.bubbles.voice.log().recent_for_speaker(sp, now, 86_400.0, 3);
            if !recent.is_empty() {
                let notes = recent
                    .into_iter()
                    .map(|e| {
                        let age = if e.at_secs < 0.0 { 0.0 } else { (now - e.at_secs).max(0.0) };
                        (crate::bubble::format_age(age), e.text)
                    })
                    .collect();
                self.radial.set_context_notes(notes);
            }
        }
    }

    /// Recent dialogue notes currently attached beneath the open radial star menu (if any).
    pub fn radial_context_notes(&self) -> &[(String, String)] {
        self.radial.context_notes()
    }

    pub fn frame(&mut self, viewport: Vec2, dt: f32, events: &[Event]) -> DrawList {
        self.waker.clear();
        // Notices the app retired since last frame.
        self.popups.retain(|p| !p.handle().is_dismissed());
        self.layout(viewport);
        self.layout_bubbles(viewport, 0.0);
        let injected = std::mem::take(&mut self.injected);
        for ev in injected.iter().chain(events.iter()) {
            // A real key's position first: the keyboard overlay or an engaged piece may take the press whole.
            if matches!(ev, Event::KeyAt { .. }) {
                self.swallow_key = self.key_at(ev, viewport);
                continue;
            }
            if matches!(ev, Event::Key(_)) && std::mem::take(&mut self.swallow_key) {
                continue;
            }
            self.swallow_key = false;
            match *ev {
                Event::Key(Key::ZoomIn) => {
                    self.zoom_text(0.15);
                    self.layout(viewport);
                    continue;
                }
                Event::Key(Key::ZoomOut) => {
                    self.zoom_text(-0.15);
                    self.layout(viewport);
                    continue;
                }
                Event::Key(Key::ZoomReset) => {
                    self.reset_text_scale();
                    self.layout(viewport);
                    continue;
                }
                Event::Key(Key::Preferences) => {
                    self.toggle_prefs();
                    self.layout(viewport);
                    continue;
                }
                Event::Key(Key::ReadAloud) => {
                    self.read_focused();
                    continue;
                }
                // Escape inside the preferences (or with nothing focused) closes them.
                Event::Key(Key::Escape)
                    if self.prefs_open()
                        && !self.radial.is_open()
                        && match &self.focus {
                            None => true,
                            Some(FocusAt::InPocket(p, _)) => self.prefs_panel.as_ref().is_some_and(|pp| pp.pocket == *p),
                            _ => false,
                        }
                        && !self.main.wants_keyboard()
                        && !self.pockets.iter().any(|p| p.contents.wants_keyboard()) =>
                {
                    self.toggle_prefs();
                    self.layout(viewport);
                    continue;
                }
                _ => {}
            }
            // The keyboard overlay is modal: it has every press, move and key while it's open.
            if let Some(k) = self.keyboard.as_mut().filter(|k| k.open) {
                let area = k.board.overlay_rect(viewport);
                if let Event::Key(Key::Escape) = ev {
                    // No position came with this Escape (a screen reader, a test): still a way out.
                    let _ = k.board.board_input(&Event::KeyAt { pos: crate::piece::KeyPos::Escape, shift: false }, area);
                } else {
                    let _ = k.board.board_input(ev, area);
                }
                if k.board.take_close() {
                    self.close_keyboard();
                }
                continue;
            }
            if self.radial.is_open() && self.radial.input(ev, viewport).consumed {
                continue;
            }
            if self.dialogue_sheet.is_open()
                && self.dialogue_sheet.input(ev, viewport, &self.bubbles.voice.log())
            {
                continue;
            }
            if let Some(p) = self.popups.last_mut() {
                let t = p.input(ev, self.popup_rect);
                if p.dismissed {
                    p.handle().dismiss();
                    self.popups.pop();
                    self.layout(viewport);
                }
                if t.consumed {
                    continue;
                }
            }
            // Bubbles float above the pieces: a press on one, and the moves and release that follow, are the bubble's.
            if self.bubbles.pointer(ev) {
                if let Some((sp, req)) = self.bubbles.take_radial_request_with_speaker() {
                    self.open_radial_with_history(sp, req, viewport);
                }
                self.layout_bubbles(viewport, 0.0);
                continue;
            }
            let mut handled = false;
            if matches!(ev, Event::Key(_)) {
                // An engaged piece takes every key first, on the desk or inside an open pocket.
                if self.main.wants_keyboard() && self.main.input(ev).consumed {
                    handled = true;
                }
                for pocket in &mut self.pockets {
                    if !handled && pocket.open && pocket.contents.wants_keyboard() && pocket.contents.input(ev).consumed {
                        handled = true;
                    }
                }
            }
            // Keyboard focus: the focused piece gets first say; what it leaves moves or clears the focus.
            if let (Event::Key(key), false) = (*ev, handled) {
                handled = self.focus_key(key);
                if handled {
                    // A focus key may have asked for a star menu: a piece, a piece in a pocket, or a question bubble.
                    let mut req = self
                        .main
                        .take_radial_request_indexed()
                        .map(|(i, r)| (Some(Speaker::Piece(PieceId(i))), r))
                        .or_else(|| self.bubbles.take_radial_request_with_speaker());
                    for (pi, pocket) in self.pockets.iter_mut().enumerate() {
                        if req.is_none() {
                            req = pocket
                                .contents
                                .take_radial_request_indexed()
                                .map(|(i, r)| (Some(Speaker::InPocket(PocketId(pi), i)), r));
                        }
                    }
                    if let Some((sp, req)) = req {
                        self.open_radial_with_history(sp, req, viewport);
                    }
                    self.layout(viewport);
                    continue;
                }
            }
            if !handled {
                for (pi, pocket) in self.pockets.iter_mut().enumerate() {
                    let on_tab = matches!(ev, Event::PointerDown(p) if pocket.tab_rect.contains(*p));
                    if pocket.input(ev).consumed {
                        handled = true;
                        if matches!(ev, Event::PointerDown(_)) {
                            self.focus = if on_tab {
                                Some(FocusAt::PocketTab(pi))
                            } else {
                                pocket.contents.hit_path().map(|p| FocusAt::InPocket(pi, p))
                            };
                        }
                        if matches!(ev, Event::PointerDown(_)) && self.main.wants_keyboard() {
                            self.main.input(ev);
                        }
                        break;
                    }
                }
            }
            if !handled {
                if matches!(ev, Event::PointerDown(_)) {
                    // A press out on the desk lets go of anything engaged inside a pocket.
                    for pocket in &mut self.pockets {
                        if pocket.contents.wants_keyboard() {
                            pocket.contents.input(ev);
                        }
                    }
                }
                self.main.input(ev);
                // A press on a piece focuses it; a press on bare desk clears the focus.
                if matches!(ev, Event::PointerDown(_)) {
                    self.focus = self.main.hit_path().map(FocusAt::Main);
                }
            }
            // Same-frame radial launch from any piece that asked (triggers, gauge hub stars, ...):
            let mut req = self
                .main
                .take_radial_request_indexed()
                .map(|(i, r)| (Some(Speaker::Piece(PieceId(i))), r));
            for (pi, pocket) in self.pockets.iter_mut().enumerate() {
                if req.is_none() {
                    req = pocket
                        .contents
                        .take_radial_request_indexed()
                        .map(|(i, r)| (Some(Speaker::InPocket(PocketId(pi), i)), r));
                }
            }
            if let Some((sp, req)) = req {
                self.open_radial_with_history(sp, req, viewport);
            }
            self.layout(viewport);
        }

        for p in &mut self.popups {
            p.step(dt);
        }
        for pocket in &mut self.pockets {
            pocket.step(dt);
        }
        self.main.step(dt);
        self.radial.step(dt);
        self.meter_since += dt;
        self.dialogue_sheet.step(dt);
        if let Some(k) = &mut self.keyboard {
            k.fade.step(dt);
            if k.open || k.fade.value > 0.002 {
                k.board.board_step(dt);
            }
        }
        self.layout(viewport);
        self.layout_bubbles(viewport, dt);
        self.radial.set_text_scale(self.theme.text_scale);
        self.radial.fit_to_viewport(viewport);

        // Where the focus ring goes, worked out before the canvas borrows the text engine.
        let ring = self.focus_rect();
        // The effort meter's reading, taken before the canvas borrows the desk's text engine.
        let meter = self.meter_shown.then(|| (self.meter_load, self.next_frame_in() > 0.5));
        let mut canvas =
            MeshCanvas::with_text_scale(viewport, &mut self.text, self.theme.text_scale);
        canvas.fill_rect(Rect::from_size(viewport.x, viewport.y), self.theme.desk);
        self.main.draw(&mut canvas, &self.theme);
        for pocket in &self.pockets {
            pocket.draw(&mut canvas, &self.theme);
        }
        if let Some(p) = self.popups.last() {
            p.draw(&mut canvas, self.popup_rect, &self.theme);
        }
        // Measure how busy everything under the bubbles looks, for next frame's placement.
        // The busyness map only matters to bubbles: skip the scan over every triangle while nobody is talking.
        if self.bubbles.has_bubbles() {
            self.bubbles.busy = crate::bubble::BusyGrid::from_mesh(viewport, canvas.vertices(), canvas.indices());
            self.bubbles.busy_fresh = true;
        } else {
            self.bubbles.busy_fresh = false;
        }
        self.bubbles.draw(&mut canvas);
        // The focus ring, on top of pockets and bubbles so it shows wherever the focus is.
        if let Some((r, bubble)) = ring {
            c_focus_ring(&mut canvas, r, if bubble { 9.0 } else { self.theme.radius }, self.theme.accent);
        }
        self.dialogue_sheet.draw(&mut canvas, viewport, &self.theme, &self.bubbles.voice.log());
        if let Some(k) = &self.keyboard {
            let a = k.fade.value.clamp(0.0, 1.0);
            if a > 0.002 {
                // The desk dims behind the board, as behind a star menu.
                canvas.fill_rect(Rect::from_size(viewport.x, viewport.y), [0.02, 0.03, 0.05, 0.62 * a]);
                k.board.draw_board(&mut canvas, k.board.overlay_rect(viewport), &self.theme, a);
            }
        }
        self.radial.draw(&mut canvas, viewport, &self.theme);
        if let Some((load, resting)) = meter {
            Self::draw_frame_meter(&mut canvas, viewport, load, resting);
        }
        // Everything that changed before this point is on screen now.
        let list = canvas.finish();
        self.seen_changes = crate::var::changes();
        // Copies asked for this frame go out now. Their outcome bumps the change count after the line above, so the
        // asking piece gets another frame to show it.
        crate::clipboard::deliver(&mut self.clipboard);
        // The reader's panel: settings changed there take effect (and are saved) now.
        if let Some(panel) = &self.prefs_panel {
            let seen = panel.read(&self.user_prefs);
            let sample = panel.sample.take_pressed();
            if seen != self.user_prefs {
                self.set_user_prefs(seen);
            }
            if sample {
                crate::speech::say(
                    "This is how Read aloud sounds. Fred, in Accounting, says: the boiler budget is fine.",
                    crate::speech::SpeechKind::Requested,
                );
            }
        }
        self.deliver_speech();
        list
    }

    /// Seconds until anything on the desk needs a new frame if left untouched.
    /// `0.0` means "draw every frame"; hosts may sleep up to this long between frames.
    pub fn next_frame_in(&self) -> f32 {
        // A Var (or text, pulse, scope, plot) changed since the last frame: show it.
        if crate::var::changes() != self.seen_changes {
            return 0.0;
        }
        let mut wait = self.main.next_frame_in();
        for pocket in &self.pockets {
            wait = wait.min(pocket.next_frame_in());
        }
        if self.popups.iter().any(|p| !p.dismissed && !p.slide.is_settled()) {
            wait = 0.0;
        }
        if let Some(k) = &self.keyboard {
            if !k.fade.is_settled() {
                wait = 0.0;
            } else if k.open {
                wait = wait.min(k.board.board_frame_in());
            }
        }
        wait.min(self.radial.next_frame_in())
            .min(self.bubbles.next_frame_in())
            .min(self.dialogue_sheet.next_frame_in())
    }

    /// Returns all active primary + popup rectangles for automated non-overlap verification.
    pub fn active_rects(&self) -> Vec<Rect> {
        let mut out: Vec<Rect> = self
            .main
            .placements()
            .into_iter()
            .map(|p| p.rect)
            .filter(|r| r.w > 0.5 && r.h > 0.5)
            .collect();
        if self.popup_rect.w > 0.5 && self.popup_rect.h > 0.5 {
            out.push(self.popup_rect);
        }
        for pocket in &self.pockets {
            if pocket.tab_rect.w > 0.5 && pocket.tab_rect.h > 0.5 {
                out.push(pocket.tab_rect);
            }
            if pocket.body_rect.w > 0.5 && pocket.body_rect.h > 0.5 {
                out.push(pocket.body_rect);
            }
        }
        out
    }
}

/// Spatial focus move. Function roadmap: from the centre of piece `from`, every other visible piece whose centre lies
/// ahead in `dir` (positive distance along it) is a candidate; the score is distance along the direction plus twice
/// the sideways offset, so a piece straight ahead beats a nearer one off to the side. Lowest score wins.
fn nearest_in_direction(rects: &[Rect], from: usize, dir: Vec2) -> Option<usize> {
    let c = rects.get(from)?.center();
    rects
        .iter()
        .enumerate()
        .filter(|(i, r)| *i != from && r.w > 1.0 && r.h > 1.0)
        .filter_map(|(i, r)| {
            let v = Vec2::new(r.center().x - c.x, r.center().y - c.y);
            let along = v.x * dir.x + v.y * dir.y;
            let side = (v.x * dir.y - v.y * dir.x).abs();
            (along > 1.0).then_some((i, along + 2.0 * side))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Where the keyboard focus is.
#[derive(Clone)]
enum FocusAt {
    /// A piece on the desk: a path of leaf indices, through any open nested columns.
    Main(Vec<usize>),
    /// A pocket's tab (Enter or Space opens and closes it).
    PocketTab(usize),
    /// A piece inside an open pocket.
    InPocket(usize, Vec<usize>),
    /// A bubble on screen (Enter or Space does what a click does).
    Bubble(crate::bubble::Bubble),
}

impl FocusAt {
    fn same(&self, other: &FocusAt) -> bool {
        match (self, other) {
            (FocusAt::Main(a), FocusAt::Main(b)) => a == b,
            (FocusAt::PocketTab(a), FocusAt::PocketTab(b)) => a == b,
            (FocusAt::InPocket(a, p), FocusAt::InPocket(b, q)) => a == b && p == q,
            (FocusAt::Bubble(a), FocusAt::Bubble(b)) => a.same(b),
            _ => false,
        }
    }
}

/// The keyboard focus ring around a piece.
fn c_focus_ring(c: &mut dyn Canvas, r: Rect, radius: f32, accent: [f32; 4]) {
    c.stroke_rounded_rect(r.inset(-2.5, -2.5), radius + 2.5, 2.0, accent);
}

/// One piece's (or one column's) claim on a strip, measured along the strip.
#[derive(Copy, Clone, Debug)]
struct Claim {
    /// The length it would like, open.
    open: f32,
    /// The length it needs to open at all.
    compact: f32,
    /// How far it has opened (animated, 0..1).
    openness: f32,
    /// Its pull on spare room: weight (alarms ask for more) × the app's share.
    pull: f32,
    /// Promised room to open this layout.
    want_open: bool,
    /// Would use more room if given it (a fixed-size piece wouldn't).
    wants_room: bool,
}

// roadmap: splitting a strip. Every claim gets its spine first; a claim promised room to open also gets its compact
// length (scaled by how far it has opened, so opening animates), its *base*. What's left is shared among claims in
// proportion to how much more than base they'd like (open length × openness × pull). If the bases alone overflow,
// they shrink together instead of overlapping; if nothing can open (`packed`), nobody grows past what they'd like
// and the spines pack from the start like books. Scaling everything together instead, as the column path once did,
// squeezed closed pieces below spine width into dots.
fn split_room(claims: &[Claim], usable: f32, spine: f32, packed: bool) -> Vec<f32> {
    let base: Vec<f32> = claims
        .iter()
        .map(|c| spine + if c.want_open { (c.compact - spine).max(0.0) * c.openness } else { 0.0 })
        .collect();
    let wish: Vec<f32> = claims
        .iter()
        .map(|c| {
            let w = spine + (c.open - spine).max(0.0) * c.openness * c.pull;
            if c.want_open { w.max(spine + 12.0) } else { w }
        })
        .collect();
    let base_sum: f32 = base.iter().sum();
    let extras: Vec<f32> = wish.iter().zip(&base).map(|(w, b)| (w - b).max(0.0)).collect();
    let extra_sum: f32 = extras.iter().sum();
    let room = usable - base_sum;
    let base_scale = if room < 0.0 && base_sum > 1e-4 { usable / base_sum } else { 1.0 };
    let mut extra_scale = if extra_sum > 1e-4 { room.max(0.0) / extra_sum } else { 0.0 };
    if packed {
        extra_scale = extra_scale.min(1.0);
    }
    base.iter().zip(&extras).map(|(b, e)| (b * base_scale + e * extra_scale).max(0.0)).collect()
}

// roadmap: neighbour space share and shaving. After the split, an open claim may have ballooned past any use (a
// switch 434 px tall) because its neighbour couldn't open: the neighbour's compact size doesn't fit, so it was left a
// spine. Empty card helps nobody. So, only when such a folded neighbour exists (it wants room): shave every open
// claim down to 1.5× its open length, pool the surplus, and hand it to the folded ones in proportion to what they'd
// like, provided each gets at least two spines' worth (less isn't worth the flicker); otherwise hand the surplus
// back where it came from. Recipients are drawn Compact, cramped. Returns which claims were given room.
fn share_room(spans: &mut [f32], claims: &[Claim], spine: f32) -> Vec<bool> {
    let n = spans.len();
    let mut given = vec![false; n];
    let takers: Vec<usize> = (0..n).filter(|&i| !claims[i].want_open && claims[i].wants_room).collect();
    if takers.is_empty() {
        return given;
    }
    let mut surplus = 0.0_f32;
    for i in (0..n).filter(|&i| claims[i].want_open) {
        let cap = claims[i].open * 1.5;
        if spans[i] > cap {
            surplus += spans[i] - cap;
            spans[i] = cap;
        }
    }
    let wants: Vec<f32> = takers.iter().map(|&i| claims[i].open.max(1.0)).collect();
    let total: f32 = wants.iter().sum();
    let worth = wants.iter().all(|w| surplus * w / total >= spine * 2.0);
    if !worth {
        let open: Vec<usize> = (0..n).filter(|&i| claims[i].want_open).collect();
        let caps: f32 = open.iter().map(|&i| spans[i]).sum();
        for &i in &open {
            spans[i] += if caps > 0.0 { surplus * spans[i] / caps } else { 0.0 };
        }
        return given;
    }
    for (&i, w) in takers.iter().zip(&wants) {
        spans[i] += surplus * w / total;
        given[i] = true;
    }
    given
}

#[cfg(test)]
mod focus_tests {
    use super::*;
    use crate::var::{PulseVar, Var};
    use crate::widgets::{Book, Button, DialGauge, ToggleSwitch};

    fn press(desk: &mut Desk, vp: Vec2, k: Key) {
        let _ = desk.frame(vp, 0.016, &[Event::Key(k)]);
        for _ in 0..3 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    fn row() -> (Desk, PieceId, PieceId, PieceId, PulseVar, Var<bool>) {
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let go = PulseVar::new();
        let a = desk.add(Button::new("Go").with_var(go.clone()));
        let sw = ToggleSwitch::new("Power", false);
        let power = sw.var();
        let b = desk.add(sw);
        let c = desk.add(Button::new("Stop"));
        (desk, a, b, c, go, power)
    }

    #[test]
    fn tab_and_arrows_move_a_visible_focus_ring() {
        let (mut desk, a, b, c, _, _) = row();
        let vp = Vec2::new(600.0, 200.0);
        let quiet = desk.frame(vp, 0.016, &[]).vertices.len();
        assert_eq!(desk.focus(), None);
        press(&mut desk, vp, Key::Tab);
        assert_eq!(desk.focus(), Some(a));
        let ringed = desk.frame(vp, 0.016, &[]).vertices.len();
        assert!(ringed > quiet, "the focus shows: a ring is drawn");
        press(&mut desk, vp, Key::Right);
        assert_eq!(desk.focus(), Some(b), "Right goes to the neighbour on the right");
        press(&mut desk, vp, Key::Right);
        assert_eq!(desk.focus(), Some(c));
        press(&mut desk, vp, Key::Right);
        assert_eq!(desk.focus(), Some(c), "nothing further right: stays put");
        press(&mut desk, vp, Key::Left);
        assert_eq!(desk.focus(), Some(b));
        press(&mut desk, vp, Key::Escape);
        assert_eq!(desk.focus(), None, "Escape clears the focus");
    }

    #[test]
    fn space_and_enter_do_what_a_click_does() {
        let (mut desk, _, b, _, go, power) = row();
        let vp = Vec2::new(600.0, 200.0);
        press(&mut desk, vp, Key::Tab);
        press(&mut desk, vp, Key::Space);
        assert!(go.take_pressed(), "Space presses the focused button");
        desk.set_focus(Some(b));
        press(&mut desk, vp, Key::Enter);
        assert!(power.get(), "Enter flips the focused switch");
    }

    #[test]
    fn a_click_focuses_and_bare_desk_clears() {
        let (mut desk, _, b, _, _, _) = row();
        let vp = Vec2::new(600.0, 200.0);
        let _ = desk.frame(vp, 0.016, &[]);
        let r = desk.main.placements()[b].rect;
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(r.center())]);
        assert_eq!(desk.focus(), Some(b));
    }

    #[test]
    fn the_keyboard_can_acknowledge_an_alarm_through_the_gauge_menu() {
        let mut desk = Desk::new();
        let psi = Var::new(175.0);
        let g = DialGauge::new("Boiler", psi.clone()).with_range(0.0, 200.0, "PSI").with_safety_high(150.0);
        let watch = g.watch();
        let id = desk.add(g);
        let vp = Vec2::new(500.0, 400.0);
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert!(watch.alarm_unacknowledged());
        desk.set_focus(Some(id));
        press(&mut desk, vp, Key::Enter);
        assert!(desk.radial.is_open(), "Enter opens the gauge's menu");
        press(&mut desk, vp, Key::Right); // highlight the first petal: Acknowledge
        press(&mut desk, vp, Key::Enter);
        for _ in 0..3 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert!(!watch.alarm_unacknowledged(), "acknowledged without a mouse");
        assert_eq!(watch.acknowledgements(), 1);
    }

    #[test]
    fn a_focused_book_turns_with_space_and_takes_arrows_only_once_engaged() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let first = desk.add(Button::new("Before"));
        let book = Book::new("Diary", "Paper doesn't scroll. It turns. ".repeat(200));
        let page = book.page_var();
        let id = desk.add(book);
        let vp = Vec2::new(900.0, 420.0);
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        desk.set_focus(Some(id));
        press(&mut desk, vp, Key::Space);
        assert_eq!(page.get(), 2, "Space turns a focused book");
        press(&mut desk, vp, Key::Left);
        assert_eq!(desk.focus(), Some(first), "not engaged: arrows move on");
        desk.set_focus(Some(id));
        press(&mut desk, vp, Key::Enter);
        press(&mut desk, vp, Key::Right);
        assert_eq!(page.get(), 4, "engaged: arrows turn pages");
        press(&mut desk, vp, Key::Escape);
        press(&mut desk, vp, Key::Left);
        assert_eq!(desk.focus(), Some(first), "Escape let go; arrows navigate again");
        assert_eq!(page.get(), 4);
    }

    fn settle(desk: &mut Desk, vp: Vec2) {
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    #[test]
    fn a_share_gives_a_piece_more_of_the_spare_room_without_reordering() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let a = desk.add(Button::new("A"));
        let b = desk.add(Button::new("B"));
        let vp = Vec2::new(900.0, 200.0);
        settle(&mut desk, vp);
        let even = (desk.main.placements()[a].rect.w, desk.main.placements()[b].rect.w);
        assert!((even.0 - even.1).abs() < 2.0, "even to start: {even:?}");
        desk.set_share(b, 3.0);
        settle(&mut desk, vp);
        let (wa, wb) = (desk.main.placements()[a].rect.w, desk.main.placements()[b].rect.w);
        assert!(wb > wa * 2.0, "share 3 takes most of the spare room: {wa} vs {wb}");
        assert_eq!(desk.main.placements()[a].fold, Fold::Open, "the other piece still opens");
    }

    #[test]
    fn shift_tab_walks_backwards_and_wraps() {
        let (mut desk, a, b, c, _, _) = row();
        let vp = Vec2::new(600.0, 200.0);
        settle(&mut desk, vp);
        press(&mut desk, vp, Key::BackTab);
        assert_eq!(desk.focus(), Some(c), "nothing focused: Shift+Tab starts at the end");
        press(&mut desk, vp, Key::BackTab);
        assert_eq!(desk.focus(), Some(b));
        press(&mut desk, vp, Key::Tab);
        press(&mut desk, vp, Key::Tab);
        assert_eq!(desk.focus(), Some(a), "Tab wraps round from the end");
    }

    #[test]
    fn focus_reaches_a_button_inside_a_nested_column() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let _first = desk.add(Button::new("Outside"));
        let hit = PulseVar::new();
        let mut col = Accordion::vertical("Column");
        col.add(Button::new("Top"));
        col.add(Button::new("Inside").with_var(hit.clone()));
        let col_id = desk.add(col);
        let vp = Vec2::new(700.0, 400.0);
        settle(&mut desk, vp);
        // Outside, then the column's two buttons (the column is a way in, not a stop).
        for _ in 0..3 {
            press(&mut desk, vp, Key::Tab);
        }
        assert_eq!(desk.focus(), Some(col_id), "focus inside the column still names the column");
        press(&mut desk, vp, Key::Space);
        assert!(hit.take_pressed(), "Space reached the nested button");
    }

    #[test]
    fn a_pocket_tab_opens_from_the_keyboard_and_tab_walks_inside() {
        let mut desk = Desk::new();
        let _a = desk.add(Button::new("Desk"));
        let hit = PulseVar::new();
        let mut pocket = Pocket::new("Tools", Edge::Right, 220.0);
        pocket.contents.add(Button::new("Hammer").with_var(hit.clone()));
        let pid = desk.add_pocket(pocket);
        let vp = Vec2::new(800.0, 500.0);
        settle(&mut desk, vp);
        press(&mut desk, vp, Key::Tab); // the desk button
        press(&mut desk, vp, Key::Tab); // the pocket's tab
        assert_eq!(desk.focus(), None, "on the pocket tab, not a desk piece");
        assert!(!desk.pocket(pid).unwrap().open);
        press(&mut desk, vp, Key::Enter);
        assert!(desk.pocket(pid).unwrap().open, "Enter on the tab opens the pocket");
        settle(&mut desk, vp);
        press(&mut desk, vp, Key::Tab); // into the pocket
        press(&mut desk, vp, Key::Space);
        assert!(hit.take_pressed(), "Space pressed the button inside the pocket");
    }

    #[test]
    fn number_pieces_nudge_when_focused_and_step_when_engaged() {
        use crate::widgets::{Dial, ScrubNumber, Slider};
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let scrub = ScrubNumber::new("Temp", 20.0, 0.0, 100.0, 0.5);
        let temp = scrub.value_var();
        let s = desk.add(scrub);
        let slider = Slider::new("Level", 0.5);
        let level = slider.var();
        let l = desk.add(slider);
        let dial = Dial::new("Gear", 5, 2);
        let gear = dial.var();
        let d = desk.add(dial);
        let vp = Vec2::new(900.0, 300.0);
        settle(&mut desk, vp);

        desk.set_focus(Some(s));
        press(&mut desk, vp, Key::Char('+'));
        assert_eq!(temp.get(), 20.5, "focused: + nudges a step");
        press(&mut desk, vp, Key::Right);
        assert_eq!(desk.focus(), Some(l), "not engaged: arrows still move the focus");

        desk.set_focus(Some(s));
        press(&mut desk, vp, Key::Enter);
        press(&mut desk, vp, Key::Up);
        press(&mut desk, vp, Key::PageUp);
        assert_eq!(temp.get(), 26.0, "engaged: Up a step, Page Up ten");
        press(&mut desk, vp, Key::End);
        assert_eq!(temp.get(), 100.0);
        press(&mut desk, vp, Key::Escape);
        assert_eq!(desk.focus(), Some(s), "Escape lets go but keeps the focus");
        press(&mut desk, vp, Key::Right);
        assert_eq!(desk.focus(), Some(l));

        press(&mut desk, vp, Key::Enter);
        press(&mut desk, vp, Key::Left);
        assert!((level.get() - 0.49).abs() < 1e-4, "slider: a hundredth a step, got {}", level.get());
        press(&mut desk, vp, Key::Home);
        assert_eq!(level.get(), 0.0);
        press(&mut desk, vp, Key::Tab); // Tab lets go and moves on
        assert_eq!(desk.focus(), Some(d));

        press(&mut desk, vp, Key::Char('-'));
        assert_eq!(gear.get(), 1);
        press(&mut desk, vp, Key::Enter);
        press(&mut desk, vp, Key::PageUp);
        assert_eq!(gear.get(), 4, "a page clamps at the last detent");
    }

    #[test]
    fn an_engaged_piece_in_a_pocket_gets_its_keys() {
        use crate::widgets::ScrubNumber;
        let mut desk = Desk::new();
        let _a = desk.add(Button::new("Desk"));
        let scrub = ScrubNumber::new("Flow", 5.0, 0.0, 10.0, 1.0);
        let flow = scrub.value_var();
        let mut pocket = Pocket::new("Valves", Edge::Right, 220.0);
        pocket.contents.add(scrub);
        let pid = desk.add_pocket(pocket);
        desk.pocket_mut(pid).unwrap().toggle();
        let vp = Vec2::new(800.0, 500.0);
        settle(&mut desk, vp);
        press(&mut desk, vp, Key::BackTab); // the last place: the scrub inside the pocket
        press(&mut desk, vp, Key::Enter);
        press(&mut desk, vp, Key::Up);
        press(&mut desk, vp, Key::Up);
        assert_eq!(flow.get(), 7.0, "arrows reached the engaged piece in the pocket");
    }

    #[test]
    fn bubbles_take_the_focus_and_answer_to_enter() {
        // A lone piece fills the desk and leaves a bubble nowhere legal to stand: give it neighbours.
        let (mut desk, a, _, _, _, _) = row();
        let vp = Vec2::new(900.0, 420.0);
        desk.bubbles.set_clock(0.0);
        settle(&mut desk, vp);
        let note = desk.say(a, "Lunch is at noon.").until_clicked();
        settle(&mut desk, vp);
        press(&mut desk, vp, Key::BackTab); // the last place is the bubble
        assert!(matches!(desk.focus, Some(FocusAt::Bubble(_))), "Shift+Tab from nothing lands on the bubble");
        press(&mut desk, vp, Key::Enter);
        assert!(note.is_done(), "Enter on a statement dismisses it like a click");
        settle(&mut desk, vp);
        let q = desk.ask(a, "Lunch time?", &[("yes", "Yes"), ("no", "Not yet")]);
        settle(&mut desk, vp);
        press(&mut desk, vp, Key::BackTab);
        press(&mut desk, vp, Key::Enter);
        assert!(desk.radial.is_open(), "Enter on a question opens its answers");
        assert!(!q.is_done());
    }
}

#[cfg(test)]
mod sleep_tests {
    use super::*;
    use crate::glyph;
    use crate::var::Var;
    use crate::widgets::{Button, CycleButton, DialGauge, Label, Slider, ToggleSwitch, WatchFace};

    const VP: Vec2 = Vec2 { x: 900.0, y: 420.0 };

    fn settle(desk: &mut Desk) {
        for _ in 0..240 {
            let _ = desk.frame(VP, 0.016, &[]);
        }
    }

    #[test]
    fn a_desk_of_still_controls_sleeps() {
        let mut desk = Desk::new();
        desk.add(Button::new("Go"));
        desk.add(ToggleSwitch::new("Power", true));
        desk.add(Label::new("Hello"));
        desk.add(Slider::new("Level", 0.4));
        desk.add(DialGauge::new("Boiler", Var::new(110.0)).with_range(0.0, 200.0, "PSI"));
        settle(&mut desk);
        assert!(desk.next_frame_in().is_infinite(), "nothing moving, nothing to draw: {}", desk.next_frame_in());
    }

    #[test]
    fn a_click_wakes_until_the_switch_settles_then_sleeps() {
        let mut desk = Desk::new();
        let id = desk.add(ToggleSwitch::new("Power", false));
        settle(&mut desk);
        let at = desk.main.placements()[id].rect.center();
        let _ = desk.frame(VP, 0.016, &[Event::PointerDown(at), Event::PointerUp(at)]);
        assert_eq!(desk.next_frame_in(), 0.0, "the lever is moving");
        settle(&mut desk);
        assert!(desk.next_frame_in().is_infinite(), "and still again");
    }

    #[test]
    fn a_new_reading_wakes_the_gauge_and_a_repeat_does_not() {
        let mut desk = Desk::new();
        let psi = Var::new(110.0);
        desk.add(DialGauge::new("Boiler", psi.clone()).with_range(0.0, 200.0, "PSI"));
        settle(&mut desk);
        psi.set(110.0); // what an on_frame hook does when nothing changed
        assert!(desk.next_frame_in().is_infinite(), "the same reading costs nothing");
        psi.set(125.0);
        assert_eq!(desk.next_frame_in(), 0.0, "a new reading wakes the desk");
        let _ = desk.frame(VP, 0.016, &[]);
        assert_eq!(desk.next_frame_in(), 0.0, "the needle swings");
        settle(&mut desk);
        assert!(desk.next_frame_in().is_infinite(), "then rests");
    }

    #[test]
    fn an_alarm_wakes_for_each_flash_edge_even_without_focus() {
        let mut desk = Desk::new();
        let psi = Var::new(175.0);
        desk.add(DialGauge::new("Boiler", psi.clone()).with_range(0.0, 200.0, "PSI").with_safety_high(150.0));
        // An "on" glyph breathing next to it must not hide the flash when the window loses focus.
        desk.add(CycleButton::new("Mode", ["Off", "On"]).with_glyph(glyph::gear));
        settle(&mut desk);
        desk.set_focused(false);
        let w = desk.next_frame_in();
        assert!(w > 0.0 && w <= 0.25 + 1e-3, "next flash edge within a quarter second: {w}");
    }

    #[test]
    fn breathing_is_decorative_and_freezes_without_focus() {
        let mut desk = Desk::new();
        let cb = CycleButton::new("Mode", ["Off", "On"]).with_glyph(glyph::gear);
        let state = cb.var();
        desk.add(cb);
        state.set(1);
        settle(&mut desk);
        assert!((desk.next_frame_in() - crate::motion::BREATH_FRAME).abs() < 1e-6, "an 'on' glyph breathes at 6 fps");
        desk.set_focused(false);
        assert!(desk.next_frame_in().is_infinite(), "and freezes when the window loses focus");
    }

    #[test]
    fn a_running_watch_ticks_at_ten_hertz_not_every_frame() {
        let mut desk = Desk::new();
        let w = WatchFace::new("Chrono", 0.0);
        let running = w.running_var();
        desk.add(w);
        settle(&mut desk);
        assert!((desk.next_frame_in() - 0.1).abs() < 1e-6, "its own ticking doesn't count as a change");
        running.set(false);
        let _ = desk.frame(VP, 0.016, &[]);
        assert!(desk.next_frame_in().is_infinite(), "stopped: still");
    }

    #[test]
    fn a_ghost_trail_keeps_ticking_until_it_catches_up_then_sleeps() {
        let mut desk = Desk::new();
        let v = Var::new(20.0);
        desk.add(DialGauge::new("Tach", v.clone()).with_range(0.0, 100.0, "").with_ghosts(0.05, 3));
        settle(&mut desk);
        v.set(80.0);
        // Drive real time forward: the ghost schedule runs on the gauge's own clock.
        let start = std::time::Instant::now();
        while start.elapsed().as_secs_f32() < 0.6 {
            let _ = desk.frame(VP, 0.016, &[]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        settle(&mut desk);
        assert!(desk.next_frame_in().is_infinite(), "trail caught up with the needle: {}", desk.next_frame_in());
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;
    use crate::speech::{SpeechKind, Utterance};
    use crate::widgets::{Button, DialGauge};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn frames(desk: &mut Desk, vp: Vec2, n: usize, events: &[Event]) {
        let _ = desk.frame(vp, 0.016, events);
        for _ in 1..n {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    fn key(desk: &mut Desk, vp: Vec2, k: Key) {
        frames(desk, vp, 4, &[Event::Key(k)]);
    }

    /// A desk with a pretend voice that keeps what it's told.
    fn listening_desk() -> (Desk, Rc<RefCell<Vec<Utterance>>>, Vec2) {
        crate::user_prefs::UserPrefs::default().apply();
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let heard = Rc::new(RefCell::new(Vec::new()));
        let ear = heard.clone();
        desk.set_narrator(move |u| ear.borrow_mut().push(u));
        (desk, heard, Vec2::new(900.0, 420.0))
    }

    fn read_aloud_on(desk: &mut Desk) {
        let mut p = desk.user_prefs().clone();
        p.read_aloud.on = true;
        desk.set_user_prefs(p);
    }

    #[test]
    fn the_preferences_shortcut_opens_them_focused_and_escape_closes_them() {
        let (mut desk, _, vp) = listening_desk();
        desk.add(Button::new("Go"));
        desk.add_prefs_panel(false);
        frames(&mut desk, vp, 30, &[]);
        let before = desk.main.placements()[0].rect.w;
        key(&mut desk, vp, Key::Preferences);
        assert!(desk.prefs_open());
        let pi = desk.prefs_panel.as_ref().unwrap().pocket;
        assert!(matches!(&desk.focus, Some(FocusAt::InPocket(p, path)) if *p == pi && path == &vec![0]), "focus on the first control");
        key(&mut desk, vp, Key::Escape);
        assert!(!desk.prefs_open(), "Escape closes them");
        frames(&mut desk, vp, 60, &[]);
        assert!((desk.main.placements()[0].rect.w - before).abs() < 1.0, "a hidden tab takes no room");
    }

    #[test]
    fn switching_read_aloud_on_in_the_panel_takes_effect() {
        let (mut desk, heard, vp) = listening_desk();
        let go = desk.add(Button::new("Fred"));
        desk.add_prefs_panel(true);
        frames(&mut desk, vp, 30, &[]);
        key(&mut desk, vp, Key::Preferences);
        key(&mut desk, vp, Key::Space); // the "Read aloud" switch has the focus
        assert!(desk.user_prefs().read_aloud.on, "the panel's switch changed the preference");
        desk.say(go, "The boiler budget is fine.");
        frames(&mut desk, vp, 4, &[]);
        let said: Vec<String> = heard.borrow().iter().map(|u| u.text.clone()).collect();
        assert!(said.iter().any(|t| t == "Fred says: The boiler budget is fine."), "{said:?}");
    }

    #[test]
    fn read_aloud_follows_the_readers_choices() {
        let (mut desk, heard, vp) = listening_desk();
        let a = desk.add(Button::new("Chrono"));
        frames(&mut desk, vp, 10, &[]);
        desk.say(a, "Quiet, Read aloud is off.");
        frames(&mut desk, vp, 3, &[]);
        assert!(heard.borrow().is_empty(), "off by default");
        read_aloud_on(&mut desk);
        let mut p = desk.user_prefs().clone();
        p.read_aloud.thinks = false;
        p.speech_rate = 1.4;
        desk.set_user_prefs(p);
        desk.think(a, "Is it getting warm in here?");
        desk.ask(a, "Lunch time?", &[("Yes, please", "yes"), ("No thanks", "no")]);
        frames(&mut desk, vp, 3, &[]);
        let h = heard.borrow();
        assert_eq!(h.len(), 1, "thoughts switched off; the question is read: {h:?}");
        assert_eq!(h[0].text, "Chrono asks: Lunch time? Answers: 1, Yes, please. 2, No thanks.");
        assert_eq!(h[0].kind, SpeechKind::Asks);
        assert_eq!(h[0].rate, 1.4);
        assert!(!h[0].interrupt);
    }

    #[test]
    fn an_alarm_cuts_in_and_a_screen_reader_gets_everything_instead() {
        let (mut desk, heard, vp) = listening_desk();
        read_aloud_on(&mut desk);
        let psi = Var::new(100.0);
        desk.add(DialGauge::new("Boiler #2 Pressure", psi.clone()).with_range(0.0, 200.0, "PSI").with_safety_high(150.0));
        frames(&mut desk, vp, 10, &[]);
        psi.set(163.0);
        frames(&mut desk, vp, 10, &[]);
        let alarm = heard.borrow().iter().find(|u| u.kind == SpeechKind::Alarm).cloned().expect("alarm spoken");
        assert!(alarm.interrupt && alarm.text.starts_with("Boiler #2 Pressure: alarm, 163"), "{alarm:?}");

        heard.borrow_mut().clear();
        desk.set_screen_reader_active(true);
        let b = desk.add(Button::new("Che"));
        frames(&mut desk, vp, 10, &[]);
        desk.say(b, "Floor's wet.");
        frames(&mut desk, vp, 3, &[]);
        assert!(heard.borrow().is_empty(), "the screen reader speaks, not us");
        let lines = desk.take_screen_reader_lines();
        assert!(lines.iter().any(|(t, _)| t == "Che says: Floor's wet."), "{lines:?}");
    }

    #[test]
    fn the_read_key_reads_the_focused_piece_even_with_read_aloud_off() {
        let (mut desk, heard, vp) = listening_desk();
        let psi = Var::new(163.0);
        let g = desk.add(DialGauge::new("Boiler #2 Pressure", psi).with_range(0.0, 200.0, "PSI").with_safety_high(150.0));
        frames(&mut desk, vp, 10, &[]);
        heard.borrow_mut().clear();
        desk.set_focus(Some(g));
        key(&mut desk, vp, Key::ReadAloud);
        let h = heard.borrow();
        let read = h.iter().find(|u| u.kind == SpeechKind::Requested).expect("read on request");
        assert_eq!(read.text, "Boiler #2 Pressure, alarm, not acknowledged, 163 PSI, gauge");
    }

    #[test]
    fn reduce_motion_stops_springs_and_breathing() {
        let (mut desk, _, vp) = listening_desk();
        let mut p = desk.user_prefs().clone();
        p.reduce_motion = true;
        desk.set_user_prefs(p);
        let mut s = Spring::snappy(0.0);
        s.set_target(1.0);
        s.step(0.016);
        assert_eq!(s.value, 1.0, "arrives at once");
        let mut pocket = Pocket::new("Tools", Edge::Right, 200.0);
        pocket.contents.add(Button::new("Hammer"));
        desk.add_pocket(pocket);
        frames(&mut desk, vp, 30, &[]);
        assert_eq!(desk.next_frame_in(), f32::INFINITY, "a pocket tab no longer breathes");
        crate::user_prefs::UserPrefs::default().apply();
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use crate::access::{AccessAction, ROOT_ID};
    use crate::describe::Role;
    use crate::widgets::{Button, DialGauge, ScrubNumber};

    fn frames(desk: &mut Desk, vp: Vec2, n: usize) {
        for _ in 0..n {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    fn node<'a>(t: &'a crate::access::AccessTree, name: &str) -> &'a crate::access::AccessNode {
        t.nodes.iter().find(|n| n.desc.name == name).unwrap_or_else(|| panic!("no node called {name}"))
    }

    #[test]
    fn the_tree_follows_columns_and_pockets_and_keeps_folded_pieces_described() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let psi = Var::new(163.0);
        desk.add(DialGauge::new("Boiler #2 Pressure", psi).with_range(0.0, 200.0, "PSI").with_safety_high(150.0));
        let mut col = Accordion::vertical("Controls");
        col.add(Button::new("Run"));
        col.add(Button::new("Stop"));
        desk.add(col);
        let mut pocket = Pocket::new("Tools", Edge::Right, 220.0);
        pocket.contents.add(Button::new("Hammer"));
        let tools = desk.add_pocket(pocket);
        desk.pocket_mut(tools).unwrap().toggle();
        frames(&mut desk, Vec2::new(900.0, 420.0), 40);
        let t = desk.access_tree();
        let column = node(&t, "Controls");
        assert_eq!((column.desc.role, column.parent, column.focusable), (Role::Group, ROOT_ID, false));
        assert_eq!(t.children_of(column.id), [node(&t, "Run").id, node(&t, "Stop").id]);
        let hammer = node(&t, "Hammer");
        let pocket_group = t.nodes.iter().find(|n| n.id == hammer.parent).unwrap();
        assert_eq!(pocket_group.desc.name, "Tools");
        assert!(t.children_of(pocket_group.id).len() == 2, "the tab and the hammer");

        // Squeeze the window until the gauge folds: still there, still fully described, same id.
        let gauge_id = node(&t, "Boiler #2 Pressure").id;
        frames(&mut desk, Vec2::new(260.0, 160.0), 60);
        let small = desk.access_tree();
        let g = small.nodes.iter().find(|n| n.id == gauge_id).expect("same id after a resize");
        assert!(desk.main.placements()[0].fold != Fold::Open, "folded in the small window");
        assert_eq!(g.desc.spoken(), "Boiler #2 Pressure, alarm, not acknowledged, 163 PSI, gauge");
    }

    #[test]
    fn a_book_reads_on_past_its_first_spread_and_turns_pages_for_a_screen_reader() {
        use crate::widgets::Book;
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let story: String = (1..=40).map(|i| format!("Chapter {i} begins here, and then the fox walks a little further. ")).collect();
        let book = Book::new("The Fox", story);
        let page = book.page_var();
        desk.add(book);
        let vp = Vec2::new(900.0, 420.0);
        frames(&mut desk, vp, 60);
        let t = desk.access_tree();
        let id = node(&t, "The Fox").id;
        let first = node(&t, "The Fox").desc.clone();
        assert!(first.value.as_deref().unwrap_or("").starts_with("page"), "{:?}", first.value);
        let read_on = first.read_out();
        assert!(read_on.contains("Chapter 1 ") && read_on.contains("Chapter 40 "), "reads on to the end, not one spread");
        assert!(!first.text.as_deref().unwrap_or("").contains("Chapter 40 "), "the summary is just the open pages");

        assert!(desk.access_action(id, AccessAction::NextPage));
        frames(&mut desk, vp, 40);
        assert!(page.get() > 0, "the scroll gesture turned the page");
        let later = desk.access_tree().nodes.into_iter().find(|n| n.id == id).unwrap().desc;
        assert_ne!(later.value, first.value, "the description follows the page");
        assert!(!later.read_out().contains("Chapter 1 begins"), "reading on starts from the new page");
    }

    #[test]
    fn actions_arrive_as_the_keys_a_keyboard_user_would_press() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let hit = PulseVar::new();
        desk.add(Button::new("Run").with_var(hit.clone()));
        let scrub = ScrubNumber::new("Flow", 5.0, 0.0, 10.0, 1.0);
        let flow = scrub.value_var();
        desk.add(scrub);
        let vp = Vec2::new(700.0, 300.0);
        frames(&mut desk, vp, 30);
        let t = desk.access_tree();
        let (run, flow_id) = (node(&t, "Run").id, node(&t, "Flow").id);
        assert!(desk.access_action(run, AccessAction::Click));
        frames(&mut desk, vp, 3);
        assert!(hit.take_pressed(), "Click pressed the button");
        assert!(desk.access_action(flow_id, AccessAction::Increment));
        frames(&mut desk, vp, 2);
        assert!(desk.access_action(flow_id, AccessAction::Increment));
        frames(&mut desk, vp, 2);
        assert_eq!(flow.get(), 7.0);
        assert_eq!(desk.access_tree().focus, Some(flow_id), "the screen reader's focus is the desk's focus");
        assert!(!desk.access_action(12345, AccessAction::Click), "an unknown id does nothing");
    }
}

#[cfg(test)]
mod reader_size_tests {
    use super::*;
    use crate::widgets::controls::RockerSwitch;
    use crate::widgets::gauge::DialGauge;

    #[test]
    fn a_rocker_widens_for_its_marks_and_both_halves_match() {
        let short = RockerSwitch::new("Drive", false).with_marks("LO", "HI");
        let long = RockerSwitch::new("Does it fit?", false).with_marks("False", "True");
        assert_eq!(short.size_hint(Fold::Open).x, 112.0, "short marks keep the usual size");
        let w = long.size_hint(Fold::Open).x;
        // Each half fits the longer mark ("False", 5 mono characters at Normal) with air either side.
        let half = (w - 30.0) / 2.0;
        assert!(half >= 5.0 * crate::text_size::MONO_ADVANCE * crate::text_size::TEXT_NORMAL + 16.0 - 0.01, "{w}");
        assert!(long.size_hint(Fold::Compact).x < w, "compact is snugger");
    }

    #[test]
    fn words_grow_with_the_reader_and_instruments_mostly_dont() {
        let rocker = RockerSwitch::new("Drive", false);
        let gauge = DialGauge::new("Boiler", crate::var::Var::new(1.0));
        crate::text_size::set_reader_scale(2.0);
        let (r2, g2) = (hint_of(&rocker, Fold::Open), hint_of(&gauge, Fold::Open));
        assert_eq!(hint_of(&rocker, Fold::Spine), rocker.size_hint(Fold::Spine), "a spine is a spine");
        crate::text_size::set_reader_scale(1.0);
        let (r1, g1) = (hint_of(&rocker, Fold::Open), hint_of(&gauge, Fold::Open));
        assert!((r2.x / r1.x - 2.0).abs() < 1e-3, "a switch is all words: twice the room at twice the text");
        assert!(g2.x / g1.x < 1.3, "a gauge is mostly dial: only its title row grows ({} -> {})", g1.x, g2.x);
    }

    #[test]
    fn a_folded_neighbour_gets_the_room_a_small_piece_would_waste() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        desk.add(crate::widgets::controls::ToggleSwitch::new("Pump", true));
        desk.add(crate::widgets::teleprinter::Teleprinter::new("Plant Log"));
        let vp = Vec2::new(160.0, 500.0); // too narrow for the printer's compact width: it would be a strip
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let p = desk.main.placements();
        assert!(p[0].rect.h < 200.0, "the switch stops near its own size: {:?}", p[0].rect);
        assert_eq!(p[1].fold, Fold::Compact, "the printer gets the rest, cramped but showing");
        assert!(p[1].rect.h > 300.0, "{:?}", p[1].rect);
        // With room for everyone, nothing is shaved: pieces still fill the window.
        let wide = Vec2::new(900.0, 600.0);
        for _ in 0..60 {
            let _ = desk.frame(wide, 0.016, &[]);
        }
        let p = desk.main.placements();
        assert!(p.iter().all(|q| q.fold == Fold::Open) && p.iter().map(|q| q.rect.w).sum::<f32>() > 850.0);
    }

    #[test]
    fn columns_split_room_like_rows_and_never_squeeze_a_folded_column_to_a_dot() {
        for w in [520.0, 600.0, 700.0, 800.0] {
            let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
            desk.add(crate::widgets::controls::ToggleSwitch::new("Pump", true));
            desk.add(crate::widgets::controls::ToggleSwitch::new("Fan", false));
            desk.add(crate::widgets::teleprinter::Teleprinter::new("Plant Log"));
            desk.add(crate::widgets::teleprinter::Teleprinter::new("Second Log"));
            let vp = Vec2::new(w, 300.0);
            for _ in 0..60 {
                let _ = desk.frame(vp, 0.016, &[]);
            }
            let p = desk.main.placements();
            assert_eq!(p[0].rect.x, p[1].rect.x, "{w}: the two switches share a column");
            for q in &p {
                assert!(q.rect.w >= 37.5, "{w}: every column keeps at least a spine's width: {:?}", q);
                assert_ne!(q.fold, Fold::Pip, "{w}: nothing is squeezed to a dot: {:?}", q);
            }
            let right = p.iter().map(|q| q.rect.right()).fold(0.0_f32, f32::max);
            assert!(right > w - 30.0, "{w}: the room is still all used ({right})");
        }
    }

    #[test]
    fn a_lone_piece_never_folds_below_its_plain_size() {
        let mut desk = Desk::new();
        desk.theme.text_scale = 2.5;
        desk.add(crate::widgets::teleprinter::Teleprinter::new("Log"));
        let vp = Vec2::new(480.0, 300.0);
        for _ in 0..10 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let p = desk.main.placements()[0];
        assert_eq!(p.fold, Fold::Compact, "alone in a small window at 2.5×: crowded, but not hidden");
        assert!(p.rect.w > 400.0);
    }
}

#[cfg(test)]
mod keyboard_overlay_tests {
    use super::*;
    use crate::piece::KeyPos;
    use crate::widgets::keyboard::{Keyboard, KeyboardMsg};

    fn press(desk: &mut Desk, pos: KeyPos, key: Key) {
        let vp = Vec2::new(1000.0, 600.0);
        let _ = desk.frame(vp, 0.016, &[Event::KeyAt { pos, shift: false }, Event::Key(key)]);
        for _ in 0..10 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    #[test]
    fn the_opener_opens_it_and_a_press_never_types_twice() {
        let mut desk = Desk::new();
        let note = crate::widgets::text_input::TextInput::live("Note", "type here");
        let typed = note.var();
        let field = desk.add(note);
        let leaves = crate::var::Var::new(5.0_f32);
        let board = Keyboard::ansi("Patch")
            .knob('Q', "Leaves", leaves.clone())
            .top("More", 12.0)
            .bottom("Fewer", 2.0)
            .standard_exits()
            .opens_with('`');
        let out = board.handle();
        desk.set_keyboard(board);
        // The opener, with nothing being typed into: opens the board.
        press(&mut desk, KeyPos::of('`'), Key::Char('`'));
        assert!(desk.keyboard_open());
        press(&mut desk, KeyPos::Escape, Key::Escape);
        assert!(!desk.keyboard_open());
        assert_eq!(out.take(), Some(KeyboardMsg::Discarded));
        // Now someone is typing in the note (engaged): the opener is just a character there.
        let vp = Vec2::new(1000.0, 600.0);
        let r = desk.main.placements()[field].rect;
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(r.center()), Event::PointerUp(r.center())]);
        assert!(desk.main.wants_keyboard(), "the note is being typed into");
        press(&mut desk, KeyPos::of('`'), Key::Char('`'));
        assert!(!desk.keyboard_open());
        assert_eq!(typed.get(), "`");
        // Opened by the app instead: the board takes Q whole, and the note gets nothing.
        desk.open_keyboard();
        press(&mut desk, KeyPos::of('q'), Key::Char('q'));
        assert_eq!(leaves.get(), 6.0);
        assert_eq!(typed.get(), "`", "Q pressed the cap, and typed nothing");
        press(&mut desk, KeyPos::Escape, Key::Escape);
        assert!(!desk.keyboard_open());
        assert_eq!(leaves.get(), 5.0, "Escape put it back");
        press(&mut desk, KeyPos::of('q'), Key::Char('q'));
        assert_eq!((leaves.get(), typed.get().as_str()), (5.0, "`q"), "closed: Q types again");
    }

    #[test]
    fn an_engaged_keyboard_piece_takes_its_keys_and_lets_go_on_escape() {
        let mut desk = Desk::new();
        let on = crate::var::Var::new(false);
        let pad = desk.add(Keyboard::grid("Pad", 3).toggle('1', "Lamp", on.clone()));
        let vp = Vec2::new(800.0, 500.0);
        for _ in 0..10 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let r = desk.main.placements()[pad].rect;
        let corner = Vec2::new(r.x + 3.0, r.y + 3.0);
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(corner), Event::PointerUp(corner)]);
        press(&mut desk, KeyPos::of('1'), Key::Char('1'));
        assert!(on.get(), "engaged: the real 1 key pressed its cap");
        press(&mut desk, KeyPos::Escape, Key::Escape);
        press(&mut desk, KeyPos::of('1'), Key::Char('1'));
        assert!(on.get(), "let go: 1 no longer reaches the pad");
    }
}

#[cfg(test)]
mod frame_meter_tests {
    use super::*;

    #[test]
    fn the_load_eases_toward_work_over_budget() {
        let mut desk = Desk::new();
        assert_eq!(desk.frame_load(), 0.0);
        for _ in 0..120 {
            desk.meter_since += 1.0 / 60.0;
            desk.note_frame_work(0.008, 1.0 / 60.0); // 8 ms of a 16.7 ms frame
        }
        assert!((desk.frame_load() - 0.48).abs() < 0.02, "{}", desk.frame_load());
        desk.meter_since += 3.0; // a long rest, then one quick frame: it counts for what it lasted
        desk.note_frame_work(0.0, 1.0 / 60.0);
        assert!(desk.frame_load() < 0.01);
        desk.note_frame_work(f32::NAN, 1.0 / 60.0);
        assert!(desk.frame_load().is_finite(), "nonsense from a host is ignored");
        desk.show_frame_meter(true);
        let _ = desk.frame(Vec2::new(400.0, 300.0), 0.016, &[]);
        assert!(desk.frame_meter_shown());
    }
}
