//! `Book`: flat paper pages of text (and whatever glyphs the app's fonts carry), a two-page spread when open, one
//! page when compact, and a spine with its title when folded, so a row of folded books is a bookshelf.
//!
//! Function roadmap
//! ----------------
//! *Fixed paper.* Pages are laid out once at a fixed paper size (`PAPER_SIZE`) and drawn scaled to fit the card,
//! so a bigger book has bigger print and page 3 is page 3 at every window size. Pagination comes from
//! `pages::Pages` and redoes only when the text, font, zoom or print size changes; each page is drawn once at the
//! current scale and replayed from its snapshot after that.
//!
//! *Spread.* The spread shows pages `(p, p + 1)` with `p` even, in reading order: for left-to-right the first page
//! sits left of the spine, for right-to-left right of it. The two pages meet at the spine and are centred together.
//! During a turn the static slots already show the destination's outer pages while the leaf (the old inner page,
//! then the new one) is replayed squashed toward the spine.
//!
//! *Reading.* Page, turns, engage / let go, print size and the star menu live in the shared `pages::Reader`: a
//! click, a key and a menu petal all become a `Leaf`, applied in one place. With the desk's focus ring on the book,
//! Space / PageDown turn forward, Backspace / PageUp back, Home / End jump, and arrows move on to the next piece.
//! Enter (or a click) engages it: then arrows turn pages too, and Escape lets go. On a spine, Enter takes it down.
//!
//! *Shelf.* Books sharing a `Shelf` start as spines; taking one down puts the open one back. Close (star menu)
//! puts it away. A book asks the layout for room (`wants_room`) only while it's out.
//!
//! *Star menu.* A dark star in a yellow disc in the title strip: Close book, Prior page, Next page, Text +, Text -.
//! Text +/- set this book's own print size (a large-print edition), leaving the rest of the desk alone; Ctrl+ / Ctrl-
//! still zoom everything.
//!
//! *Spine.* The title is a snapshot too, replayed rotated a quarter turn, so it reads top to bottom.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::canvas::{capture, Canvas, Snapshot};
use crate::geom::{Rect, Vec2};
use crate::pages::{draw_lines, menu_star, squash_x, Leaf, PageText, Pages, Reader, ReadingDirection};
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::RadialRequest;
use crate::text::{Align, FontRole};
use crate::var::{TextVar, Var};

/// Flat paper and its ink. Linear light: a warm off-white, a soft near-black.
pub(crate) const PAPER: [f32; 4] = [0.93, 0.90, 0.80, 1.0];
pub(crate) const PAGE_INK: [f32; 4] = [0.07, 0.07, 0.08, 1.0];
const FOLIO_INK: [f32; 4] = [0.30, 0.28, 0.25, 1.0];
const GUTTER: [f32; 4] = [0.0, 0.0, 0.0, 0.16];

/// One page at print size 1.0. Every book page is this shape; cards scale it.
const PAPER_SIZE: Vec2 = Vec2 { x: 250.0, y: 324.0 };
const TEXT: PageText = PageText { font: 11.0, leading: 1.32, margin: [16.0, 14.0, 16.0, 24.0] };

static NEXT_BOOK: AtomicU64 = AtomicU64::new(1);

/// A shelf books can share: at most one of them is out (open) at a time. Cheap to clone.
#[derive(Clone, Default)]
pub struct Shelf {
    out: Rc<Cell<u64>>,
}

impl Shelf {
    pub fn new() -> Self {
        Self::default()
    }

    /// Put whatever book is out back on the shelf.
    pub fn put_back(&self) {
        self.out.set(0);
    }

    /// Is any book out?
    pub fn any_out(&self) -> bool {
        self.out.get() != 0
    }
}

pub struct Book {
    id: u64,
    title: String,
    text: TextVar,
    reading: ReadingDirection,
    cover: [f32; 3],
    shelf: Option<Shelf>,
    /// Closed with the star menu (books without a shelf; a shelf tracks its own).
    closed: bool,
    r: Reader,
    pages: RefCell<Pages>,
    spine_title: RefCell<Option<(u32, Snapshot)>>,
}

impl Book {
    pub fn new(title: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: NEXT_BOOK.fetch_add(1, Ordering::Relaxed),
            title: title.into(),
            text: TextVar::new(text),
            reading: ReadingDirection::Ltr,
            cover: [0.20, 0.05, 0.04],
            shelf: None,
            closed: false,
            r: Reader::default(),
            pages: RefCell::new(Pages::default()),
            spine_title: RefCell::new(None),
        }
    }

    /// Share the text with the app: change it any time and the book re-paginates on its next frame.
    pub fn with_text_var(mut self, text: TextVar) -> Self {
        self.text = text;
        self
    }

    pub fn text_var(&self) -> TextVar {
        self.text.clone()
    }

    /// The page the reader is on (0-based, reading order). Set it to jump.
    pub fn page_var(&self) -> Var<usize> {
        self.r.page.clone()
    }

    pub fn with_reading(mut self, reading: ReadingDirection) -> Self {
        self.reading = reading;
        self
    }

    /// Cover colour, seen on the spine when the book is folded onto the shelf.
    pub fn with_cover(mut self, rgb: [f32; 3]) -> Self {
        self.cover = rgb;
        self
    }

    /// Stand this book on `shelf`: it starts as a spine and only one book on the shelf is open at a time.
    pub fn on_shelf(mut self, shelf: &Shelf) -> Self {
        self.shelf = Some(shelf.clone());
        self
    }

    fn is_out(&self) -> bool {
        !self.closed && self.shelf.as_ref().is_none_or(|s| s.out.get() == self.id)
    }

    fn take_down(&mut self) -> Touch {
        if let Some(s) = &self.shelf {
            s.out.set(self.id);
        }
        self.closed = false;
        Touch::UNFOLD
    }

    /// Apply a reader action; Close puts the book back on its shelf (or folds it, without one).
    fn act(&mut self, leaf: Leaf) {
        if self.r.apply(leaf) {
            match &self.shelf {
                Some(s) if s.out.get() == self.id => s.put_back(),
                Some(_) => {}
                None => self.closed = true,
            }
        }
    }

    /// Where the star sits on an open card.
    fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 16.0, rect.y + 14.0)
    }

    /// The page area of an open or compact card (below its title line).
    fn page_area(rect: Rect) -> Rect {
        Rect::new(rect.x + 10.0, rect.y + 26.0, (rect.w - 20.0).max(10.0), (rect.h - 36.0).max(10.0))
    }

    /// Print size and the rects of the reading-first and reading-second pages of a spread: fixed paper shape,
    /// scaled to fit, the two pages meeting at the spine and centred together.
    fn spread(&self, area: Rect) -> (f32, Rect, Rect) {
        let scale = (area.w * 0.5 / PAPER_SIZE.x).min(area.h / PAPER_SIZE.y).max(0.05);
        let (w, h) = (PAPER_SIZE.x * scale, PAPER_SIZE.y * scale);
        let (cx, y) = (area.center().x, area.y + (area.h - h) * 0.5);
        let left = Rect::new(cx - w, y, w, h);
        let right = Rect::new(cx, y, w, h);
        match self.reading {
            ReadingDirection::Ltr => (scale, left, right),
            ReadingDirection::Rtl => (scale, right, left),
        }
    }

    /// Print size and rect of a single page, centred.
    fn single(area: Rect) -> (f32, Rect) {
        let scale = (area.w / PAPER_SIZE.x).min(area.h / PAPER_SIZE.y).max(0.05);
        let (w, h) = (PAPER_SIZE.x * scale, PAPER_SIZE.y * scale);
        (scale, Rect::new(area.center().x - w * 0.5, area.y + (area.h - h) * 0.5, w, h))
    }

    /// The edge a single page is bound on.
    fn hinge_x(&self, page: Rect) -> f32 {
        match self.reading {
            ReadingDirection::Ltr => page.x,
            ReadingDirection::Rtl => page.right(),
        }
    }

    fn paint_page(c: &mut dyn Canvas, r: Rect, idx: usize, lines: &[String], count: usize, style: PageText) {
        let s = r.w / PAPER_SIZE.x;
        c.fill_rect(r, PAPER);
        let [l, t, _, _] = style.margin;
        let area = style.text_rect(PAPER_SIZE);
        let area = Rect::new(r.x + l * s, r.y + t * s, area.w * s, area.h * s);
        let line_h = style.line_h(c) * s;
        draw_lines(c, lines, area, line_h, style.font * s, PAGE_INK);
        if idx < count {
            let folio = format!("{}", idx + 1);
            c.text(FontRole::Ui, &folio, Vec2::new(r.center().x, r.bottom() - 11.0 * s), 9.0 * s, FOLIO_INK, Align::Center);
        }
    }

    fn draw_page(&self, c: &mut dyn Canvas, idx: usize, slot: Rect, map: &dyn Fn(Vec2) -> Vec2) {
        let (count, style) = (self.r.count.get(), self.r.style(TEXT));
        let paint = move |c: &mut dyn Canvas, r: Rect, i: usize, lines: &[String]| Self::paint_page(c, r, i, lines, count, style);
        self.pages.borrow_mut().draw(c, idx, Vec2::new(slot.x, slot.y), Vec2::new(slot.w, slot.h), map, &paint);
    }

    fn draw_spread(&self, c: &mut dyn Canvas, first: Rect, second: Rect) {
        // The two pages meet at the spine, whichever side the reading-first page is on.
        let spine = first.right().min(second.right());
        let p = self.r.shown();
        let flat = |p: Vec2| p;
        match self.r.flip {
            Some(f) if self.r.flip_two_up => {
                let (outer_first, outer_second, leaf_old, leaf_new) =
                    if f.forward { (f.from, f.from + 3, (f.from + 1, second), (f.from + 2, first)) } else {
                        (f.from - 2, f.from + 1, (f.from, first), (f.from - 1, second))
                    };
                self.draw_page(c, outer_first, first, &flat);
                self.draw_page(c, outer_second, second, &flat);
                // First half: the old inner leaf folds into the spine. Second half: the new one unfolds from it.
                let ((idx, slot), k) = if f.t < 0.5 { (leaf_old, 1.0 - 2.0 * f.t) } else { (leaf_new, 2.0 * f.t - 1.0) };
                let k = k.max(0.02);
                self.draw_page(c, idx, slot, &squash_x(spine, k));
                leaf_edge(c, slot, spine, k);
            }
            _ => {
                self.draw_page(c, p, first, &flat);
                self.draw_page(c, p + 1, second, &flat);
            }
        }
        // The gutter: a soft shade either side of the spine, flat as the paper.
        let h = first.h;
        c.fill_rect(Rect::new(spine - 5.0, first.y, 10.0, h), [GUTTER[0], GUTTER[1], GUTTER[2], 0.07]);
        c.fill_rect(Rect::new(spine - 1.0, first.y, 2.0, h), GUTTER);
    }

    fn draw_single(&self, c: &mut dyn Canvas, page: Rect) {
        let hinge = self.hinge_x(page);
        let p = self.r.shown();
        match self.r.flip {
            Some(f) if !self.r.flip_two_up => {
                // The page underneath is already the one that ends up showing; the leaf folds over the binding.
                let (under, leaf, k) = if f.forward { (p, f.from, 1.0 - f.t) } else { (f.from, p, f.t) };
                self.draw_page(c, under, page, &|p| p);
                let k = k.max(0.02);
                self.draw_page(c, leaf, page, &squash_x(hinge, k));
                leaf_edge(c, page, hinge, k);
            }
            _ => self.draw_page(c, p, page, &|p| p),
        }
        c.fill_rect(Rect::new(hinge - 1.0, page.y, 2.0, page.h), GUTTER);
    }

    fn draw_spine(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme) {
        // A spine keeps a spine's shape however much room the layout hands it: narrow, standing on the shelf.
        let w = rect.w.min((rect.h * 0.2).clamp(22.0, 40.0));
        let h = rect.h.min(w * 6.5).max(4.0);
        let rect = Rect::new(rect.center().x - w * 0.5, rect.bottom() - h, w, h);
        let cover = [self.cover[0], self.cover[1], self.cover[2], 1.0];
        c.fill_rounded_rect(rect, 3.0, cover);
        c.stroke_rounded_rect(rect, 3.0, 1.0, theme.rim);
        // Bands near the head and foot, like a cloth binding.
        for y in [rect.y + 7.0, rect.bottom() - 9.0] {
            c.fill_rect(Rect::new(rect.x + 3.0, y, (rect.w - 6.0).max(1.0), 2.0), [PAPER[0], PAPER[1], PAPER[2], 0.45]);
        }
        // The title, drawn once flat and replayed a quarter turn clockwise so it reads top to bottom.
        let size = (rect.w * 0.42).clamp(7.0, 12.0);
        let probe = c.measure_text(FontRole::Ui, &self.title, size);
        let key = probe.x.to_bits() ^ probe.y.to_bits().rotate_left(11);
        let mut cache = self.spine_title.borrow_mut();
        if cache.as_ref().is_none_or(|(k, _)| *k != key) {
            *cache = capture(c, Vec2::new(0.0, 0.0), |c| {
                c.text(FontRole::Ui, &self.title, Vec2::new(0.0, 0.0), size, PAPER, Align::Left);
            })
            .map(|s| (key, s));
        }
        if let Some((_, snap)) = cache.as_ref() {
            let room = (rect.h - 26.0).max(4.0);
            let s = (room / probe.x.max(1.0)).min(1.0);
            let (cx, top) = (rect.center().x, rect.y + 13.0 + (room - probe.x * s) * 0.5);
            c.replay(snap, &|p| Vec2::new(cx - p.y * s, top + p.x * s));
        }
    }
}

/// A turning leaf's free edge: a thin shade where it stands off the page beneath, so the motion reads.
pub(crate) fn leaf_edge(c: &mut dyn Canvas, page: Rect, hinge_x: f32, k: f32) {
    let far = if page.center().x >= hinge_x { page.right() } else { page.x };
    let x = hinge_x + (far - hinge_x) * k;
    c.fill_rect(Rect::new(x - 1.5, page.y, 3.0, page.h), [0.0, 0.0, 0.0, 0.22]);
}

impl Piece for Book {
    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(520.0, 360.0),
            Fold::Compact => Vec2::new(270.0, 340.0),
            Fold::Spine => Vec2::new(34.0, 150.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn wants_room(&self) -> bool {
        self.is_out()
    }

    fn wants_keyboard(&self) -> bool {
        self.r.engaged
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.r.menu_request.take()
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        let open = matches!(fold, Fold::Open | Fold::Compact);
        match *ev {
            Event::PointerDown(at) => {
                if !rect.contains(at) {
                    self.r.engaged = false; // a click elsewhere lets go of the keyboard
                    return Touch::NONE;
                }
                if !open {
                    return self.take_down();
                }
                self.r.engaged = true;
                let star = Self::star_at(rect);
                if (at.x - star.x).hypot(at.y - star.y) <= 13.0 {
                    self.r.open_menu(at, &self.title, "Close book");
                    return Touch::CONSUMED;
                }
                if at.y < rect.y + 26.0 {
                    return Touch::CHANGED; // the title strip engages without turning
                }
                // Later pages lie toward the reading-second side.
                let toward_second = (at.x > Self::page_area(rect).center().x) == (self.reading == ReadingDirection::Ltr);
                self.act(if toward_second { Leaf::Forward } else { Leaf::Back });
                Touch::CHANGED
            }
            Event::Key(key) if self.r.engaged && open => match Reader::engaged_key(key) {
                Some(leaf) => {
                    self.act(leaf);
                    Touch::CHANGED
                }
                None => Touch::NONE,
            },
            _ => Touch::NONE,
        }
    }

    fn key(&mut self, key: Key, _rect: Rect, fold: Fold) -> Touch {
        if !matches!(fold, Fold::Open | Fold::Compact) {
            return if matches!(key, Key::Enter | Key::Space) { self.take_down() } else { Touch::NONE };
        }
        match Reader::focus_key(key) {
            Some(leaf) => {
                self.act(leaf);
                Touch::CHANGED
            }
            None => Touch::NONE,
        }
    }

    fn step(&mut self, dt: f32) {
        for leaf in self.r.take_menu() {
            self.act(leaf);
        }
        self.r.step(dt);
        // A shelf-mate was taken down: this one went back, so let go of the keyboard too.
        if !self.is_out() {
            self.r.engaged = false;
        }
    }

    fn next_frame_in(&self) -> f32 {
        self.r.next_frame_in()
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), [self.cover[0], self.cover[1], self.cover[2], 1.0]);
            }
            Fold::Spine => self.draw_spine(c, rect, theme),
            Fold::Open | Fold::Compact => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                if self.r.engaged {
                    // Engaged: every key, arrows included, goes to this book.
                    c.stroke_rounded_rect(rect.inset(1.5, 1.5), theme.radius, 2.4, theme.accent);
                }
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), 11.5, theme.accent, Align::Left);
                self.r.two_up.set(fold == Fold::Open);
                self.pages.borrow_mut().prepare(c, || self.text.get(), self.text.version(), PAPER_SIZE, &self.r.style(TEXT));
                self.r.after_prepare(self.pages.borrow().count());
                let folio = format!("{} / {}", self.r.page.get().min(self.r.count.get() - 1) + 1, self.r.count.get());
                c.text(FontRole::Mono, &folio, Vec2::new(rect.right() - 30.0, rect.y + 15.0), 9.5, theme.ink_muted, Align::Right);
                menu_star(c, Self::star_at(rect), theme.ink);
                let area = Self::page_area(rect);
                if fold == Fold::Open {
                    let (scale, first, second) = self.spread(area);
                    self.pages.borrow_mut().set_scale(scale);
                    self.draw_spread(c, first, second);
                } else {
                    let (scale, page) = Self::single(area);
                    self.pages.borrow_mut().set_scale(scale);
                    self.draw_single(c, page);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Desk;
    use crate::piece::Event;

    const LONG: &str = "Paper doesn't scroll. It turns. ";

    fn click(desk: &mut Desk, vp: Vec2, at: Vec2) {
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(at)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(at)]);
    }

    #[test]
    fn an_open_book_turns_two_pages_and_sleeps_when_still() {
        let book = Book::new("Diary", LONG.repeat(120));
        let page = book.page_var();
        let mut desk = Desk::new();
        let id = desk.add(book);
        let vp = Vec2::new(700.0, 420.0);
        for _ in 0..3 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert_eq!(desk.main.placements()[id].fold, Fold::Open);
        assert!(desk.next_frame_in().is_infinite(), "a still book asks for no frames");
        let r = desk.main.placements()[id].rect;
        click(&mut desk, vp, Vec2::new(r.right() - 40.0, r.center().y));
        assert_eq!(page.get(), 2, "the later half turns forward a whole spread");
        assert!(desk.next_frame_in() > 0.0 && desk.next_frame_in() < 0.1, "a turn asks for a few frames, not a flood");
        for _ in 0..12 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert!(desk.next_frame_in().is_infinite(), "and sleeps again after");
        click(&mut desk, vp, Vec2::new(r.x + 40.0, r.center().y));
        assert_eq!(page.get(), 0, "the earlier half turns back");
        click(&mut desk, vp, Vec2::new(r.x + 40.0, r.center().y));
        assert_eq!(page.get(), 0, "no page before the first");
    }

    #[test]
    fn right_to_left_books_turn_forward_from_the_left_half() {
        let book = Book::new("Kitab", LONG.repeat(120)).with_reading(ReadingDirection::Rtl);
        let page = book.page_var();
        let mut desk = Desk::new();
        let id = desk.add(book);
        let vp = Vec2::new(700.0, 420.0);
        for _ in 0..3 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let r = desk.main.placements()[id].rect;
        click(&mut desk, vp, Vec2::new(r.x + 40.0, r.center().y));
        assert_eq!(page.get(), 2);
    }

    #[test]
    fn pages_are_laid_out_once_even_on_a_busy_desk() {
        let book = Book::new("Diary", LONG.repeat(40));
        let mut desk = Desk::new();
        desk.add(book);
        let vp = Vec2::new(700.0, 420.0);
        let mut sizes = Vec::new();
        for _ in 0..20 {
            let dl = desk.frame(vp, 0.016, &[]);
            sizes.push(dl.vertices.len());
        }
        assert!(sizes.windows(2).all(|w| w[0] == w[1]), "every frame draws the same pages: {sizes:?}");
    }

    #[test]
    fn clicking_a_spine_takes_that_book_off_the_shelf() {
        let mut desk = Desk::new().with_layout(crate::desk::LayoutStyle::Shelf);
        let ids: Vec<crate::desk::PieceId> = ["One", "Two", "Three", "Four"].iter().map(|t| desk.add(Book::new(*t, LONG.repeat(30)))).collect();
        let vp = Vec2::new(760.0, 420.0);
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let open = |d: &Desk| d.main.placements().iter().position(|p| matches!(p.fold, Fold::Open | Fold::Compact));
        let first = open(&desk).expect("one book is open");
        let other = ids.into_iter().find(|&i| i.index() != first).unwrap();
        let spine = desk.main.placements()[other];
        assert_eq!(spine.fold, Fold::Spine);
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(spine.rect.center())]);
        for _ in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert_eq!(open(&desk), Some(other.index()), "the tapped book opens and the other goes back on the shelf");
    }

    #[test]
    fn books_too_tall_to_open_stand_on_a_shelf_as_spines() {
        let mut desk = Desk::new().with_layout(crate::desk::LayoutStyle::Shelf);
        for t in ["One", "Two", "Three", "Four", "Five"] {
            desk.add(Book::new(t, LONG));
        }
        let vp = Vec2::new(760.0, 230.0);
        for _ in 0..40 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        let placed = desk.main.placements();
        assert!(placed.iter().all(|p| p.fold == Fold::Spine), "{:?}", placed.iter().map(|p| p.fold).collect::<Vec<_>>());
        assert!(placed.windows(2).all(|w| w[1].rect.x - w[0].rect.right() < 20.0), "packed side by side");
    }

    fn frames(desk: &mut Desk, vp: Vec2, n: usize) {
        for _ in 0..n {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    fn key(desk: &mut Desk, vp: Vec2, k: crate::piece::Key) {
        let _ = desk.frame(vp, 0.016, &[Event::Key(k)]);
    }

    #[test]
    fn a_shelf_starts_closed_and_lends_out_one_book_at_a_time() {
        let shelf = Shelf::new();
        let mut desk = Desk::new().with_layout(crate::desk::LayoutStyle::Shelf);
        let ids: Vec<crate::desk::PieceId> =
            ["One", "Two", "Three"].iter().map(|t| desk.add(Book::new(*t, LONG.repeat(30)).on_shelf(&shelf))).collect();
        let vp = Vec2::new(1400.0, 420.0); // room for all three to open, if they wanted
        frames(&mut desk, vp, 60);
        let folds = |d: &Desk| d.main.placements().iter().map(|p| p.fold).collect::<Vec<_>>();
        assert!(folds(&desk).iter().all(|f| *f == Fold::Spine), "all on the shelf: {:?}", folds(&desk));
        for pick in [1usize, 2] {
            let at = desk.main.placements()[pick].rect.center();
            let _ = desk.frame(vp, 0.016, &[Event::PointerDown(at)]);
            frames(&mut desk, vp, 60);
            let f = folds(&desk);
            assert!(matches!(f[pick], Fold::Open | Fold::Compact), "{pick} came down: {f:?}");
            assert_eq!(f.iter().filter(|f| matches!(f, Fold::Open | Fold::Compact)).count(), 1, "one at a time: {f:?}");
        }
        // The star menu's Close puts it back.
        pick(&mut desk, vp, ids[2], "Close book");
        assert!(folds(&desk).iter().all(|f| *f == Fold::Spine), "back on the shelf");
        assert!(!shelf.any_out());
    }

    #[test]
    fn a_selected_book_turns_pages_from_the_keyboard() {
        let book = Book::new("Diary", LONG.repeat(120));
        let page = book.page_var();
        let mut desk = Desk::new();
        let id = desk.add(book);
        let vp = Vec2::new(700.0, 420.0);
        frames(&mut desk, vp, 3);
        key(&mut desk, vp, crate::piece::Key::Space);
        assert_eq!(page.get(), 0, "keys do nothing until the book is selected");
        let r = desk.main.placements()[id].rect;
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(Vec2::new(r.x + 30.0, 60.0))]); // selects; earlier half = no turn at page 0
        assert_eq!(page.get(), 0);
        for k in [crate::piece::Key::Space, crate::piece::Key::Right, crate::piece::Key::PageDown] {
            key(&mut desk, vp, k);
            frames(&mut desk, vp, 10);
        }
        assert_eq!(page.get(), 6, "three spreads forward");
        key(&mut desk, vp, crate::piece::Key::Backspace);
        assert_eq!(page.get(), 4);
        key(&mut desk, vp, crate::piece::Key::End);
        let last = page.get();
        assert!(last >= 6 && last % 2 == 0, "End lands on the last spread: {last}");
        key(&mut desk, vp, crate::piece::Key::Home);
        assert_eq!(page.get(), 0);
        // A click elsewhere lets go.
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(Vec2::new(vp.x - 2.0, vp.y - 2.0))]);
        key(&mut desk, vp, crate::piece::Key::Space);
        assert_eq!(page.get(), 0);
    }

    #[test]
    fn enlarging_a_book_enlarges_the_print_not_the_page_count() {
        let mut counts = Vec::new();
        let mut widths = Vec::new();
        for vp in [Vec2::new(560.0, 400.0), Vec2::new(1100.0, 760.0)] {
            let mut desk = Desk::new();
            let book = Book::new("Diary", LONG.repeat(120));
            let page = book.page_var();
            let id = desk.add(book);
            frames(&mut desk, vp, 3);
            let dl = desk.frame(vp, 0.016, &[]);
            let xs: Vec<f32> = dl.vertices.iter().map(|v| v.pos[0]).collect();
            widths.push(xs.iter().cloned().fold(f32::MIN, f32::max) - xs.iter().cloned().fold(f32::MAX, f32::min));
            // Count pages the way a reader would: select, press End, read the page number.
            let r = desk.main.placements()[id].rect;
            let _ = desk.frame(vp, 0.016, &[Event::PointerDown(Vec2::new(r.x + 30.0, r.center().y))]);
            key(&mut desk, vp, crate::piece::Key::End);
            counts.push(page.get());
        }
        assert_eq!(counts[0], counts[1], "page 3 is page 3 at any size");
        assert!(widths[1] > widths[0] * 1.5, "and the bigger book is drawn bigger: {widths:?}");
    }

    /// Open the book's star menu and pick the petal labelled `label`.
    fn pick(desk: &mut Desk, vp: Vec2, id: crate::desk::PieceId, label: &str) {
        let r = desk.main.placements()[id].rect;
        let star = Book::star_at(r);
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(star)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(star)]);
        frames(desk, vp, 30);
        assert!(desk.radial.is_open(), "the star opens a menu");
        // Petals come in menu order.
        let order = ["Close book", "Prior page", "Next page", "Text +", "Text -"];
        let i = order.iter().position(|o| o.split('/').any(|l| l == label)).unwrap_or_else(|| panic!("no {label} petal"));
        let slot = desk.radial.spoke_slots()[i];
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(slot.center)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(slot.center)]);
        frames(desk, vp, 60);
    }

    #[test]
    fn the_star_menu_turns_pages_sets_print_size_and_closes() {
        let mut desk = Desk::new().with_layout(crate::desk::LayoutStyle::Shelf);
        let book = Book::new("Diary", LONG.repeat(400));
        let page = book.page_var();
        let id = desk.add(book);
        desk.add(Book::new("Neighbour", LONG.repeat(30)));
        let vp = Vec2::new(1300.0, 460.0);
        frames(&mut desk, vp, 60);
        pick(&mut desk, vp, id, "Next page");
        assert_eq!(page.get(), 2);
        pick(&mut desk, vp, id, "Prior page");
        assert_eq!(page.get(), 0);
        // Larger print: more pages, and the reader stays at the same point in the text.
        let end_page = |desk: &mut Desk| {
            let r = desk.main.placements()[id].rect;
            let _ = desk.frame(vp, 0.016, &[Event::PointerDown(Vec2::new(r.x + 40.0, r.y + 14.0))]);
            key(desk, vp, crate::piece::Key::End);
            page.get()
        };
        let before = end_page(&mut desk);
        let middle = (before / 2) & !1;
        page.set(middle);
        frames(&mut desk, vp, 2);
        pick(&mut desk, vp, id, "Text +");
        pick(&mut desk, vp, id, "Text +");
        let landed = page.get();
        let after = end_page(&mut desk);
        assert!(after > before, "bigger print, more pages: last spread {before} -> {after}");
        let (was, now) = (middle as f32 / before.max(1) as f32, landed as f32 / after.max(1) as f32);
        assert!((was - now).abs() < 0.12, "same point in the story: {was:.2} vs {now:.2}");
        pick(&mut desk, vp, id, "Text -");
        pick(&mut desk, vp, id, "Text -");
        assert_eq!(end_page(&mut desk), before, "and back to the normal edition");
        page.set(0);
        frames(&mut desk, vp, 2);
        pick(&mut desk, vp, id, "Close book");
        assert_eq!(desk.main.placements()[id].fold, Fold::Spine, "closed books fold to their spine");
        let spine = desk.main.placements()[id].rect.center();
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(spine)]);
        frames(&mut desk, vp, 60);
        assert!(matches!(desk.main.placements()[id].fold, Fold::Open | Fold::Compact), "and open again from the spine");
    }
}

