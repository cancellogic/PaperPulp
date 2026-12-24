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
//! *Close book.* The last page carries a "Close book" button where its number would be, for readers who haven't met
//! the star menu. It does what the menu's Close does.
//!
//! *Star menu.* A dark star in a yellow disc in the title strip: Close book, Prior page, Next page, Size (Larger /
//! Smaller), Copy page, Copy all, Save .txt.
//! Size sets this book's own print size (a large-print edition), leaving the rest of the desk alone; Ctrl+ / Ctrl-
//! still zoom everything.
//!
//! *Spine.* The title is a snapshot too, replayed rotated a quarter turn, so it reads top to bottom.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use lyon::math::point;
use lyon::path::Path;
use lyon::tessellation::FillRule;

use crate::canvas::{capture, Canvas, Snapshot};
use crate::prefs::BookmarkStore;
use crate::geom::{Rect, Vec2};
use crate::pages::{draw_lines, menu_star, squash_x, Leaf, PageText, Pages, Reader, ReadingDirection};
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::RadialRequest;
use crate::text::{Align, FontRole};
use crate::var::{TextVar, Var};
use crate::text_size::{TEXT_NORMAL, TEXT_SMALL};

/// Flat paper and its ink. Linear light: a warm off-white, a soft near-black.
pub(crate) const PAPER: [f32; 4] = [0.93, 0.90, 0.80, 1.0];
pub(crate) const PAGE_INK: [f32; 4] = [0.07, 0.07, 0.08, 1.0];
const FOLIO_INK: [f32; 4] = [0.30, 0.28, 0.25, 1.0];
const GUTTER: [f32; 4] = [0.0, 0.0, 0.0, 0.16];

/// One page at print size 1.0. Every book page is this shape; cards scale it.
const PAPER_SIZE: Vec2 = Vec2 { x: 250.0, y: 324.0 };
const TEXT: PageText = PageText { font: TEXT_NORMAL, leading: 1.32, margin: [16.0, 14.0, 16.0, 24.0] };

static NEXT_BOOK: AtomicU64 = AtomicU64::new(1);

/// A shelf books can share: at most one of them is out (open) at a time. Cheap to clone.
#[derive(Clone, Default)]
pub struct Shelf {
    out: Rc<Cell<u64>>,
    bookmarks: Option<BookmarkStore>,
}

impl Shelf {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach a bookmark store (e.g. `BookmarkStore::user_app("my-app")`) shared by every book on this shelf.
    pub fn with_bookmarks(mut self, store: BookmarkStore) -> Self {
        self.bookmarks = Some(store);
        self
    }

    pub fn bookmarks(&self) -> Option<&BookmarkStore> {
        self.bookmarks.as_ref()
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
    /// Last page/spread open before this book was closed (clickable silk ribbon target).
    bookmark: Option<usize>,
    /// Optional user-isolated, app-specific bookmark store for persistence across runs.
    bookmarks: Option<BookmarkStore>,
    /// Tracks whether this book was out on the previous step so shelf-replacement saves its bookmark.
    was_out: bool,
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
            bookmark: None,
            bookmarks: None,
            was_out: true,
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
    /// Automatically inherits any `BookmarkStore` attached to `shelf`.
    pub fn on_shelf(mut self, shelf: &Shelf) -> Self {
        self.shelf = Some(shelf.clone());
        self.was_out = false;
        if self.bookmarks.is_none() {
            if let Some(store) = &shelf.bookmarks {
                self.bookmark = store.get(&self.title);
                self.bookmarks = Some(store.clone());
            }
        }
        self
    }

    /// Attach a bookmark store (e.g. `BookmarkStore::user_app("my-app")`) to persist this book's
    /// last-closed spread in a user-isolated, app-specific preference file across runs.
    pub fn with_bookmarks(mut self, store: BookmarkStore) -> Self {
        self.bookmark = store.get(&self.title);
        self.bookmarks = Some(store);
        self
    }

    /// Directory where `Save .txt` writes exported book text (defaults to current working directory).
    pub fn with_save_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.r.save_dir = Some(dir.into());
        self
    }

    /// Last-closed page index remembered for this book's silk ribbon bookmark, if any.
    pub fn bookmark(&self) -> Option<usize> {
        self.bookmark
    }

    /// Explicitly place the silk ribbon bookmark on `page` (0-based) and persist if a store is attached.
    pub fn set_bookmark(&mut self, page: usize) {
        self.bookmark = Some(page);
        if let Some(store) = &self.bookmarks {
            store.set(&self.title, page);
        }
    }

    fn record_close_bookmark(&mut self) {
        let p = self.r.shown();
        self.bookmark = Some(p);
        if let Some(store) = &self.bookmarks {
            store.set(&self.title, p);
        }
    }

    fn jump_to_bookmark(&mut self) -> bool {
        let Some(bm) = self.bookmark else { return false };
        let last = self.r.count.get().saturating_sub(1);
        let target = bm.min(last);
        let aligned = if self.r.two_up.get() { target & !1 } else { target };
        self.r.page.set(aligned);
        self.r.flip = None;
        self.r.stamp = Some((format!("Bookmark · p. {}", aligned + 1), 2.4));
        true
    }

    /// Clickable hit rectangle for the small silk ribbon bookmark peeking out at the bottom of the spine/hinge.
    pub(crate) fn bookmark_rect(&self, rect: Rect, fold: Fold) -> Option<Rect> {
        self.bookmark?;
        let area = Self::page_area(rect);
        let (rx, bottom) = match fold {
            Fold::Open => {
                let (_, first, second) = self.spread(area);
                let spine = first.right().min(second.right());
                (spine, first.bottom())
            }
            Fold::Compact => {
                let (_, page) = Self::single(area);
                (self.hinge_x(page), page.bottom())
            }
            _ => return None,
        };
        Some(Rect::new(rx - 12.0, bottom - 12.0, 24.0, 26.0))
    }

    fn draw_ribbon(&self, c: &mut dyn Canvas, spine_x: f32, bottom_y: f32) {
        let Some(bm) = self.bookmark else { return };
        let last = self.r.count.get().saturating_sub(1);
        let target = bm.min(last);
        let aligned = if self.r.two_up.get() { target & !1 } else { target };
        let away = self.r.shown() != aligned;

        let half_w = if away { 5.8 } else { 4.6 };
        let top_y = bottom_y - if away { 18.0 } else { 13.0 };
        let tip_y = bottom_y + if away { 8.0 } else { 5.5 };
        let notch_y = tip_y - 4.2;

        // Soft shadow behind the silk ribbon
        let mut sh = Path::builder();
        sh.begin(point(spine_x - half_w + 1.0, top_y + 1.0));
        sh.line_to(point(spine_x + half_w + 1.0, top_y + 1.0));
        sh.line_to(point(spine_x + half_w + 1.0, tip_y + 1.0));
        sh.line_to(point(spine_x + 1.0, notch_y + 1.0));
        sh.line_to(point(spine_x - half_w + 1.0, tip_y + 1.0));
        sh.end(true);
        c.fill_path(&sh.build(), FillRule::NonZero, [0.04, 0.03, 0.03, 0.28]);

        // Crimson silk ribbon (brighter when away from bookmarked spread to subtly invite a click!)
        let silk = if away {
            [0.80, 0.16, 0.18, 1.0]
        } else {
            [0.54, 0.14, 0.16, 0.90]
        };
        let mut rib = Path::builder();
        rib.begin(point(spine_x - half_w, top_y));
        rib.line_to(point(spine_x + half_w, top_y));
        rib.line_to(point(spine_x + half_w, tip_y));
        rib.line_to(point(spine_x, notch_y));
        rib.line_to(point(spine_x - half_w, tip_y));
        rib.end(true);
        let rib_p = rib.build();
        c.fill_path(&rib_p, FillRule::NonZero, silk);
        c.stroke_path(
            &rib_p,
            0.9,
            if away { [0.95, 0.78, 0.36, 0.90] } else { [0.34, 0.08, 0.09, 0.85] },
        );
        // Delicate gold center stitch along the silk ribbon
        c.stroke_line(
            Vec2::new(spine_x, top_y + 2.0),
            Vec2::new(spine_x, notch_y - 1.5),
            0.85,
            [0.95, 0.80, 0.42, if away { 0.88 } else { 0.48 }],
        );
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
        match leaf {
            Leaf::CopyPage => {
                let p = self.r.shown();
                let pages = self.pages.borrow();
                let mut text = pages.page_text(p);
                if self.r.two_up.get() {
                    let second = pages.page_text(p + 1);
                    if !second.trim().is_empty() {
                        if !text.is_empty() {
                            text.push_str("\n\n");
                        }
                        text.push_str(&second);
                    }
                }
                self.r.start_copy(text, "page");
                return;
            }
            Leaf::CopyAll => {
                self.r.start_copy(self.text.get(), "book");
                return;
            }
            Leaf::Save => {
                self.r.open_save(&self.title);
                return;
            }
            _ => {}
        }
        if self.r.apply(leaf) {
            self.record_close_bookmark();
            match &self.shelf {
                Some(s) if s.out.get() == self.id => s.put_back(),
                Some(_) => {}
                None => self.closed = true,
            }
        }
    }

    /// The last page's close button, where a page number would be.
    fn close_pill(page: Rect) -> Rect {
        let s = page.w / PAPER_SIZE.x;
        let (w, h) = (96.0 * s, 22.0 * s);
        Rect::new(page.center().x - w * 0.5, page.bottom() - 11.0 * s - h * 0.5, w, h)
    }

    /// The close button, if the last page is showing and `at` is on it.
    fn on_close_pill(&self, rect: Rect, fold: Fold, at: Vec2) -> bool {
        let (p, count, area) = (self.r.shown(), self.r.count.get(), Self::page_area(rect));
        let slots = if fold == Fold::Open {
            let (_, first, second) = self.spread(area);
            vec![(p, first), (p + 1, second)]
        } else {
            vec![(p, Self::single(area).1)]
        };
        slots.into_iter().any(|(idx, page)| idx + 1 == count && Self::close_pill(page).inset(-4.0, -4.0).contains(at))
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
        if idx + 1 == count {
            // The last page: where its number would be, a button to close the book (for anyone who hasn't met the
            // star menu yet). Clicking it is `close_pill`'s job in `input`.
            let pill = Self::close_pill(r);
            c.fill_rounded_rect(pill, pill.h * 0.5, [PAPER[0] * 0.93, PAPER[1] * 0.93, PAPER[2] * 0.93, 1.0]);
            c.stroke_rounded_rect(pill, pill.h * 0.5, (1.2 * s).max(0.8), FOLIO_INK);
            c.text(FontRole::Ui, "Close book", pill.center(), TEXT_SMALL * s, PAGE_INK, Align::Center);
        } else if idx < count {
            let folio = format!("{}", idx + 1);
            c.text(FontRole::Ui, &folio, Vec2::new(r.center().x, r.bottom() - 11.0 * s), TEXT_SMALL * s, FOLIO_INK, Align::Center);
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
        self.draw_ribbon(c, spine, first.bottom());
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
        self.draw_ribbon(c, hinge, page.bottom());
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
        // Small crimson silk bookmark tail peeking from the foot of a closed book that holds a bookmark
        if self.bookmark.is_some() && rect.w >= 14.0 && rect.h >= 24.0 {
            let cx = rect.center().x;
            let y0 = rect.bottom() - 8.5;
            let y1 = rect.bottom() - 1.2;
            let mut tail = Path::builder();
            tail.begin(point(cx - 3.0, y0));
            tail.line_to(point(cx + 3.0, y0));
            tail.line_to(point(cx + 3.0, y1));
            tail.line_to(point(cx, y1 - 2.2));
            tail.line_to(point(cx - 3.0, y1));
            tail.end(true);
            c.fill_path(&tail.build(), FillRule::NonZero, [0.78, 0.16, 0.18, 1.0]);
        }
        // The title, drawn once flat and replayed a quarter turn clockwise so it reads top to bottom.
        let size = (rect.w * 0.48).clamp(TEXT_SMALL, 13.8); // a spine title fits its spine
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
    // roadmap: the pages being shown (both sides of an open spread) are the text to read; laid-out pages exist
    // once the piece has been drawn, and before that the whole text stands in. Closed: just the title.
    fn describe(&self) -> crate::describe::Description {
        let d = crate::describe::Description::new(crate::describe::Role::Document, self.title.clone()).clickable();
        if self.closed {
            return d.value("closed");
        }
        let first = self.r.shown();
        let count = self.r.count.get().max(1);
        let pages = self.pages.borrow();
        let both = self.r.two_up.get() && first + 1 < count;
        let text = if pages.count() > 1 || !pages.page_text(0).is_empty() {
            let mut t = pages.page_text(first);
            if both {
                t.push('\n');
                t.push_str(&pages.page_text(first + 1));
            }
            t
        } else {
            self.text.get()
        };
        let rest: Vec<String> = (first..count).map(|i| pages.page_text(i)).collect();
        let more = if pages.count() > 1 || !pages.page_text(0).is_empty() { rest.join("\n") } else { text.clone() };
        let where_ = if both {
            format!("pages {} and {} of {count}", first + 1, first + 2)
        } else {
            format!("page {} of {count}", first + 1)
        };
        d.value(where_).text(text).more_text(more).pageable()
    }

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
        self.r.engaged || self.r.save_sheet.is_some()
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.r.menu_request.take()
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        let open = matches!(fold, Fold::Open | Fold::Compact);
        if open {
            let txt = self.text.get();
            if let Some(t) = self.r.handle_save_input(ev, rect, &self.title, &txt) {
                return t;
            }
        }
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
                if self.r.flip.is_none() && self.on_close_pill(rect, fold, at) {
                    self.act(Leaf::Close);
                    return Touch::CHANGED;
                }
                // Clicking the small silk bookmark ribbon flips straight to the last-closed spread.
                if let Some(bm_r) = self.bookmark_rect(rect, fold) {
                    if bm_r.contains(at) && self.jump_to_bookmark() {
                        return Touch::CHANGED;
                    }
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
        // A shelf-mate was taken down: this one went back, so save its bookmark and let go of the keyboard.
        let out_now = self.is_out();
        if self.was_out && !out_now {
            self.record_close_bookmark();
        }
        self.was_out = out_now;
        if !out_now {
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

                self.r.two_up.set(fold == Fold::Open);
                self.pages.borrow_mut().prepare(c, || self.text.get(), self.text.version(), PAPER_SIZE, &self.r.style(TEXT));
                self.r.after_prepare(self.pages.borrow().count());
                let folio = match &self.r.stamp {
                    Some((msg, _)) => msg.clone(),
                    None => format!("{} / {}", self.r.page.get().min(self.r.count.get() - 1) + 1, self.r.count.get()),
                };
                let folio_col = if self.r.stamp.is_some() { theme.brass } else { theme.ink_muted };
                crate::pages::header_row(c, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), theme.accent, &folio, rect.right() - 30.0, folio_col);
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
                self.r.draw_save(c, rect, theme);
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
    fn the_last_page_has_a_close_button_that_puts_the_book_back() {
        let shelf = Shelf::new();
        let mut desk = Desk::new().with_layout(crate::desk::LayoutStyle::Shelf);
        desk.add(Book::new("Leaflet", "Just the one page.").on_shelf(&shelf));
        desk.add(Book::new("Tome", LONG.repeat(30)).on_shelf(&shelf));
        let vp = Vec2::new(1000.0, 420.0);
        frames(&mut desk, vp, 60);
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(desk.main.placements()[0].rect.center())]);
        frames(&mut desk, vp, 60);
        let place = desk.main.placements()[0];
        assert!(matches!(place.fold, Fold::Open | Fold::Compact) && shelf.any_out(), "taken down");
        // Where the button is: a book laid out the same way (the page geometry depends only on the rect).
        let twin = Book::new("Leaflet", "Just the one page.");
        let area = Book::page_area(place.rect);
        let page = if place.fold == Fold::Open { twin.spread(area).1 } else { Book::single(area).1 };
        click(&mut desk, vp, Book::close_pill(page).center());
        assert!(!shelf.any_out(), "back on the shelf");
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
        // Petals come in menu order; Larger and Smaller live in the Size petal's own ring.
        let order = ["Close book", "Prior page", "Next page", "Size", "Copy page", "Copy all", "Save .txt"];
        let (outer, inner) = match label {
            "Larger" => ("Size", Some('1')),
            "Smaller" => ("Size", Some('2')),
            other => (other, None),
        };
        let i = order.iter().position(|o| o.split('/').any(|l| l == outer)).unwrap_or_else(|| panic!("no {label} petal"));
        let slot = desk.radial.spoke_slots()[i];
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(slot.center)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(slot.center)]);
        frames(desk, vp, 30);
        if let Some(k) = inner {
            let _ = desk.frame(vp, 0.016, &[Event::Key(crate::piece::Key::Char(k))]);
        }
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
        pick(&mut desk, vp, id, "Larger");
        pick(&mut desk, vp, id, "Larger");
        let landed = page.get();
        let after = end_page(&mut desk);
        assert!(after > before, "bigger print, more pages: last spread {before} -> {after}");
        let (was, now) = (middle as f32 / before.max(1) as f32, landed as f32 / after.max(1) as f32);
        assert!((was - now).abs() < 0.12, "same point in the story: {was:.2} vs {now:.2}");
        pick(&mut desk, vp, id, "Smaller");
        pick(&mut desk, vp, id, "Smaller");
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

    #[test]
    fn book_star_menu_copies_visible_page_and_whole_book() {
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let sink = got.clone();
        let mut desk = Desk::new();
        desk.set_clipboard(move |s| {
            sink.borrow_mut().push(s.to_string());
            Ok(())
        });
        desk.add(Book::new("Manual", "First line on page one.\x0CSecond section."));
        let vp = Vec2::new(620.0, 420.0);
        frames(&mut desk, vp, 10);
        let rect = desk.active_rects()[0];
        let star = Book::star_at(rect);
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(star), Event::PointerUp(star)]);
        frames(&mut desk, vp, 25);
        let slot = desk.radial.spoke_slots()[5];
        click(&mut desk, vp, slot.center);
        frames(&mut desk, vp, 5);
        assert_eq!(got.borrow().len(), 1);
        assert!(got.borrow()[0].contains("First line on page one."));
    }

    #[test]
    fn book_ribbon_bookmark_flips_back_to_last_closed_spread_and_persists_per_user_app() {
        let dir = std::env::temp_dir().join(format!("paperpulp-book-bm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pref_file = dir.join("paperpulp").join("reader-app").join("bookmarks.tsv");

        // Run 1: open on shelf, turn forward to page 4, then close -> bookmark saved to store
        {
            let store = BookmarkStore::at_path(&pref_file);
            let shelf = Shelf::new().with_bookmarks(store);
            let book = Book::new("Logbook", LONG.repeat(180)).on_shelf(&shelf);
            let page = book.page_var();
            let mut desk = Desk::new();
            let id = desk.add(book);
            let vp = Vec2::new(720.0, 440.0);
            frames(&mut desk, vp, 10);
            // Take off shelf by clicking spine
            let spine = desk.main.placements()[id].rect.center();
            click(&mut desk, vp, spine);
            frames(&mut desk, vp, 40);
            let r = desk.main.placements()[id].rect;
            click(&mut desk, vp, Vec2::new(r.right() - 40.0, r.center().y));
            frames(&mut desk, vp, 15);
            click(&mut desk, vp, Vec2::new(r.right() - 40.0, r.center().y));
            frames(&mut desk, vp, 15);
            assert_eq!(page.get(), 4);
            // Close via star menu -> records page 4 into BookmarkStore
            pick(&mut desk, vp, id, "Close book");
            frames(&mut desk, vp, 20);
        }

        // Run 2 (fresh Desk & fresh Book using the same user/app store): opens at page 0,
        // silk ribbon is present and clicking it flips straight to spread 4!
        {
            let store = BookmarkStore::at_path(&pref_file);
            let book = Book::new("Logbook", LONG.repeat(180)).with_bookmarks(store);
            assert_eq!(book.bookmark(), Some(4));
            let page = book.page_var();
            let mut desk = Desk::new();
            let id = desk.add(book);
            let vp = Vec2::new(720.0, 440.0);
            frames(&mut desk, vp, 10);
            assert_eq!(page.get(), 0);
            // Click the silk bookmark ribbon at the bottom center of the spine gutter
            let r = desk.main.placements()[id].rect;
            let area = Book::page_area(r);
            let scale = (area.w * 0.5 / PAPER_SIZE.x).min(area.h / PAPER_SIZE.y).max(0.05);
            let ph = PAPER_SIZE.y * scale;
            let page_bottom = area.y + (area.h - ph) * 0.5 + ph;
            click(&mut desk, vp, Vec2::new(area.center().x, page_bottom + 4.0));
            frames(&mut desk, vp, 5);
            assert_eq!(page.get(), 4, "clicking the silk ribbon jumps straight to the bookmarked spread");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn book_star_menu_save_txt_writes_file() {
        let dir = std::env::temp_dir().join(format!("paperpulp-book-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let book = Book::new("Field Notes", "Alpha entry.
Bravo entry.").with_save_dir(&dir);
        let mut desk = Desk::new();
        let id = desk.add(book);
        let vp = Vec2::new(680.0, 440.0);
        frames(&mut desk, vp, 10);

        pick(&mut desk, vp, id, "Save .txt");
        frames(&mut desk, vp, 5);
        // Confirm default filename with Enter
        let _ = desk.frame(vp, 0.016, &[Event::Key(crate::piece::Key::Enter)]);
        frames(&mut desk, vp, 5);

        let files: Vec<_> = std::fs::read_dir(&dir)
            .expect("save dir created")
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(files.len(), 1);
        let saved = std::fs::read_to_string(files[0].path()).expect("read saved book");
        assert!(saved.contains("Alpha entry."));
        assert!(saved.contains("Bravo entry."));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
