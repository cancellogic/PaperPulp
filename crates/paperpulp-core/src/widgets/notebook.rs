//! `Notebook`: one ruled page at a time, spiral-bound on the left, right or top, flipping around its binding.
//!
//! Function roadmap
//! ----------------
//! Like `Book`, the paper is a fixed size (`PAD_SIZE`) laid out once and drawn scaled to fit the card, and the reading
//! state (page, turns, engage / let go, print size, star menu, keys) is the shared `pages::Reader`. The page (paper,
//! blue rules, red margin on the binding side, text sitting on the rules, folio) is a `pages::Pages` snapshot; the coil
//! is drawn on top every frame (a handful of circles and rounded rects), so a turning page slides under it like a real
//! one. A turn replays the old page squashed toward the binding (sideways for left and right bindings, upward for
//! top) over the next page, which is already in place underneath; turning back unfolds the earlier page the same way.
//! A click on the half away from the binding turns forward; the half next to it turns back. Close (star menu) folds
//! the notebook until it's clicked or Entered again.

use std::cell::RefCell;

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::pages::{draw_lines, menu_star, squash_x, squash_y, Binding, Leaf, PageText, Pages, Reader, ReadingDirection};
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::RadialRequest;
use crate::text::{Align, FontRole};
use crate::var::{TextVar, Var};
use crate::text_size::{TEXT_NORMAL, TEXT_SMALL};

// Linear light: bright paper, pale blue rules, a red margin, steel coil.
const SHEET: [f32; 4] = [0.95, 0.95, 0.92, 1.0];
const RULE: [f32; 4] = [0.30, 0.50, 0.85, 0.55];
const MARGIN: [f32; 4] = [0.80, 0.12, 0.12, 0.70];
const INK: [f32; 4] = [0.03, 0.04, 0.12, 1.0];
const COIL: [f32; 4] = [0.45, 0.47, 0.50, 1.0];
const HOLE: [f32; 4] = [0.05, 0.05, 0.06, 1.0];

/// One sheet of the pad at print size 1.0.
const PAD_SIZE: Vec2 = Vec2 { x: 250.0, y: 320.0 };
/// Pitch of the coil's loops, at print size 1.0.
const COIL_PITCH: f32 = 16.0;
/// Room the coil takes outside the page edge.
const COIL_REACH: f32 = 9.0;

const TEXT: PageText = PageText { font: TEXT_NORMAL, leading: 1.55, margin: [30.0, 26.0, 14.0, 22.0] };

pub struct Notebook {
    title: String,
    text: TextVar,
    binding: Binding,
    closed: bool,
    r: Reader,
    pages: RefCell<Pages>,
}

impl Notebook {
    pub fn new(title: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: TextVar::new(text),
            binding: Binding::Left,
            closed: false,
            r: Reader::default(),
            pages: RefCell::new(Pages::default()),
        }
    }

    pub fn with_text_var(mut self, text: TextVar) -> Self {
        self.text = text;
        self
    }

    pub fn text_var(&self) -> TextVar {
        self.text.clone()
    }

    /// Directory where `Save .txt` writes exported notes (defaults to current working directory).
    pub fn with_save_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.r.save_dir = Some(dir.into());
        self
    }

    /// The page the reader is on (0-based). Set it to jump.
    pub fn page_var(&self) -> Var<usize> {
        self.r.page.clone()
    }

    pub fn with_binding(mut self, binding: Binding) -> Self {
        self.binding = binding;
        self
    }

    /// Bind on the side this reading direction expects (left for left-to-right, right for right-to-left).
    pub fn with_reading(mut self, reading: ReadingDirection) -> Self {
        self.binding = reading.binding();
        self
    }

    fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 16.0, rect.y + 14.0)
    }

    /// The page, fixed paper scaled to fit the card, leaving room for the coil on the binding side.
    fn page_rect(&self, rect: Rect) -> (f32, Rect) {
        let room = Rect::new(rect.x + 12.0, rect.y + 26.0, (rect.w - 24.0).max(10.0), (rect.h - 36.0).max(10.0));
        let room = match self.binding {
            Binding::Left => Rect::new(room.x + COIL_REACH, room.y, (room.w - COIL_REACH).max(4.0), room.h),
            Binding::Right => Rect::new(room.x, room.y, (room.w - COIL_REACH).max(4.0), room.h),
            Binding::Top => Rect::new(room.x, room.y + COIL_REACH, room.w, (room.h - COIL_REACH).max(4.0)),
        };
        let s = (room.w / PAD_SIZE.x).min(room.h / PAD_SIZE.y).max(0.05);
        let (w, h) = (PAD_SIZE.x * s, PAD_SIZE.y * s);
        (s, Rect::new(room.center().x - w * 0.5, room.center().y - h * 0.5, w, h))
    }

    /// Text margins: the wide margin (and its red line) sits on the binding side, or on the left for a top pad.
    fn text_style(&self) -> PageText {
        let base = self.r.style(TEXT);
        let [l, t, r, b] = base.margin;
        match self.binding {
            Binding::Right => PageText { margin: [r, t, l, b], ..base },
            _ => base,
        }
    }

    fn paint_page(c: &mut dyn Canvas, r: Rect, idx: usize, lines: &[String], style: PageText, binding: Binding, count: usize) {
        let s = r.w / PAD_SIZE.x;
        c.fill_rect(r, SHEET);
        let line_h = style.line_h(c) * s;
        let area = style.text_rect(PAD_SIZE);
        let area = Rect::new(r.x + area.x * s, r.y + area.y * s, area.w * s, area.h * s);
        // Rules under every line slot, edge to edge, like printed paper.
        let mut y = area.y + line_h;
        while y < r.bottom() - 4.0 * s {
            c.fill_rect(Rect::new(r.x, y - 0.5, r.w, 1.0), RULE);
            y += line_h;
        }
        let margin_x = match binding {
            Binding::Right => area.right() + 7.0 * s,
            _ => area.x - 7.0 * s,
        };
        c.fill_rect(Rect::new(margin_x - 0.6, r.y, 1.2, r.h), MARGIN);
        // Text sits on the rules: nudge each line down a little from its slot centre.
        let sit = Rect::new(area.x, area.y + line_h * 0.12, area.w, area.h);
        draw_lines(c, lines, sit, line_h, style.font * s, INK);
        if idx < count {
            c.text(FontRole::Mono, &format!("{}", idx + 1), Vec2::new(r.center().x, r.bottom() - 9.0 * s), TEXT_SMALL * s, RULE, Align::Center);
        }
    }

    fn draw_page(&self, c: &mut dyn Canvas, idx: usize, page: Rect, map: &dyn Fn(Vec2) -> Vec2) {
        let (style, binding, count) = (self.text_style(), self.binding, self.r.count.get());
        let paint = move |c: &mut dyn Canvas, r: Rect, i: usize, lines: &[String]| Self::paint_page(c, r, i, lines, style, binding, count);
        self.pages.borrow_mut().draw(c, idx, Vec2::new(page.x, page.y), Vec2::new(page.w, page.h), map, &paint);
    }

    fn draw_coil(&self, c: &mut dyn Canvas, page: Rect, s: f32) {
        let along_x = self.binding == Binding::Top;
        let span = if along_x { page.w } else { page.h };
        let pitch = COIL_PITCH * s;
        let loops = ((span - 12.0 * s) / pitch).floor().max(1.0) as usize;
        let start = (span - (loops - 1) as f32 * pitch) * 0.5;
        let (reach, inset, wire) = (COIL_REACH, 5.0 * s, 5.0 * s);
        for k in 0..loops {
            let at = start + k as f32 * pitch;
            // Hole punched in from the edge, and a loop of wire from the hole out past the edge.
            let (hole, loop_rect) = match self.binding {
                Binding::Left => (Vec2::new(page.x + inset, page.y + at), Rect::new(page.x - reach, page.y + at - wire * 0.5, reach + inset + 2.0, wire)),
                Binding::Right => (Vec2::new(page.right() - inset, page.y + at), Rect::new(page.right() - inset - 2.0, page.y + at - wire * 0.5, reach + inset + 2.0, wire)),
                Binding::Top => (Vec2::new(page.x + at, page.y + inset), Rect::new(page.x + at - wire * 0.5, page.y - reach, wire, reach + inset + 2.0)),
            };
            c.fill_circle(hole, 2.2 * s.max(0.6), HOLE);
            c.stroke_rounded_rect(loop_rect, wire * 0.5, 1.6, COIL);
        }
    }

    fn hinge_map(&self, page: Rect, k: f32) -> Box<dyn Fn(Vec2) -> Vec2> {
        let k = k.max(0.02);
        match self.binding {
            Binding::Left => Box::new(squash_x(page.x, k)),
            Binding::Right => Box::new(squash_x(page.right(), k)),
            Binding::Top => Box::new(squash_y(page.y, k)),
        }
    }

    fn act(&mut self, leaf: Leaf) {
        match leaf {
            Leaf::CopyPage => {
                let text = self.pages.borrow().page_text(self.r.shown());
                self.r.start_copy(text, "page");
                return;
            }
            Leaf::CopyAll => {
                self.r.start_copy(self.text.get(), "notes");
                return;
            }
            Leaf::Save => {
                self.r.open_save(&self.title);
                return;
            }
            _ => {}
        }
        if self.r.apply(leaf) {
            self.closed = true;
        }
    }
}

impl Piece for Notebook {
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
            Fold::Open => Vec2::new(300.0, 380.0),
            Fold::Compact => Vec2::new(220.0, 280.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn wants_room(&self) -> bool {
        !self.closed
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
                    self.r.engaged = false;
                    return Touch::NONE;
                }
                if !open {
                    self.closed = false;
                    return Touch::UNFOLD;
                }
                self.r.engaged = true;
                let star = Self::star_at(rect);
                if (at.x - star.x).hypot(at.y - star.y) <= 13.0 {
                    self.r.open_menu(at, &self.title, "Close notebook");
                    return Touch::CONSUMED;
                }
                if at.y < rect.y + 26.0 {
                    return Touch::CHANGED;
                }
                let (_, page) = self.page_rect(rect);
                let away_from_binding = match self.binding {
                    Binding::Left => at.x > page.center().x,
                    Binding::Right => at.x < page.center().x,
                    Binding::Top => at.y > page.center().y,
                };
                self.act(if away_from_binding { Leaf::Forward } else { Leaf::Back });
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
            if matches!(key, Key::Enter | Key::Space) {
                self.closed = false;
                return Touch::UNFOLD;
            }
            return Touch::NONE;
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
    }

    fn next_frame_in(&self) -> f32 {
        self.r.next_frame_in()
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        match fold {
            Fold::Pip => c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), SHEET),
            Fold::Spine => {
                // A tiny pad: paper with three coil loops along its binding.
                let pad = rect.inset(rect.w * 0.18, rect.h * 0.14);
                c.fill_rect(pad, SHEET);
                for k in 0..3 {
                    let t = (k as f32 + 0.5) / 3.0;
                    let at = match self.binding {
                        Binding::Top => Vec2::new(pad.x + pad.w * t, pad.y),
                        Binding::Left => Vec2::new(pad.x, pad.y + pad.h * t),
                        Binding::Right => Vec2::new(pad.right(), pad.y + pad.h * t),
                    };
                    c.stroke_circle(at, 2.4, 1.2, COIL);
                }
            }
            Fold::Open | Fold::Compact => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                if self.r.engaged {
                    c.stroke_rounded_rect(rect.inset(1.5, 1.5), theme.radius, 2.4, theme.accent);
                }

                let (s, page) = self.page_rect(rect);
                let style = self.text_style();
                self.r.two_up.set(false);
                self.pages.borrow_mut().prepare(c, || self.text.get(), self.text.version(), PAD_SIZE, &style);
                self.r.after_prepare(self.pages.borrow().count());
                self.pages.borrow_mut().set_scale(s);
                let (p, count) = (self.r.shown(), self.r.count.get());
                let folio = match &self.r.stamp {
                    Some((msg, _)) => msg.clone(),
                    None => format!("{} / {}", p + 1, count),
                };
                let folio_col = if self.r.stamp.is_some() { theme.brass } else { theme.ink_muted };
                crate::pages::header_row(c, &self.title, Vec2::new(rect.x + 12.0, rect.y + 15.0), theme.accent, &folio, rect.right() - 30.0, folio_col);
                menu_star(c, Self::star_at(rect), theme.ink);
                match self.r.flip {
                    Some(f) => {
                        let (under, leaf, k) = if f.forward { (p, f.from, 1.0 - f.t) } else { (f.from, p, f.t) };
                        self.draw_page(c, under, page, &|p| p);
                        let squash = self.hinge_map(page, k);
                        self.draw_page(c, leaf, page, &*squash);
                        let k = k.max(0.02);
                        match self.binding {
                            Binding::Left => super::book::leaf_edge(c, page, page.x, k),
                            Binding::Right => super::book::leaf_edge(c, page, page.right(), k),
                            Binding::Top => {
                                let y = page.y + page.h * k;
                                c.fill_rect(Rect::new(page.x, y - 1.5, page.w, 3.0), [0.0, 0.0, 0.0, 0.22]);
                            }
                        }
                    }
                    None => self.draw_page(c, p, page, &|p| p),
                }
                self.draw_coil(c, page, s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Desk;

    #[test]
    fn notebooks_turn_away_from_their_binding() {
        for (binding, forward_at) in [(Binding::Left, (0.85, 0.5)), (Binding::Right, (0.15, 0.5)), (Binding::Top, (0.5, 0.85))] {
            let nb = Notebook::new("Pad", "note ".repeat(400)).with_binding(binding);
            let page = nb.page_var();
            let mut desk = Desk::new();
            let id = desk.add(nb);
            let vp = Vec2::new(420.0, 460.0);
            for _ in 0..3 {
                let _ = desk.frame(vp, 0.016, &[]);
            }
            let r = desk.main.placements()[id].rect;
            let at = Vec2::new(r.x + r.w * forward_at.0, r.y + r.h * forward_at.1);
            let _ = desk.frame(vp, 0.016, &[Event::PointerDown(at)]);
            assert_eq!(page.get(), 1, "{binding:?}: away from the binding turns forward");
            let back = Vec2::new(r.x + r.w * (1.0 - forward_at.0), r.y + r.h * (1.0 - forward_at.1));
            let _ = desk.frame(vp, 0.016, &[Event::PointerDown(back)]);
            assert_eq!(page.get(), 0, "{binding:?}: next to it turns back");
        }
    }

    #[test]
    fn changing_the_text_re_paginates() {
        let nb = Notebook::new("Pad", "short");
        let text = nb.text_var();
        let mut desk = Desk::new();
        desk.add(nb);
        let vp = Vec2::new(420.0, 460.0);
        let before = desk.frame(vp, 0.016, &[]).vertices.len();
        text.set("much longer text ".repeat(30));
        let after = desk.frame(vp, 0.016, &[]).vertices.len();
        assert!(after > before + 200, "the new text shows: {before} -> {after}");
    }

    #[test]
    fn a_notebook_answers_keys_and_its_star_menu_like_a_book() {
        use crate::piece::Key;
        let nb = Notebook::new("Shift Notes", "note ".repeat(600));
        let page = nb.page_var();
        let mut desk = Desk::new();
        let id = desk.add(nb);
        let vp = Vec2::new(420.0, 460.0);
        for _ in 0..3 {
            let _ = desk.frame(vp, 0.016, &[]);
        }
        desk.set_focus(Some(id));
        let press = |desk: &mut Desk, k: Key| {
            let _ = desk.frame(vp, 0.016, &[Event::Key(k)]);
            for _ in 0..8 {
                let _ = desk.frame(vp, 0.016, &[]);
            }
        };
        press(&mut desk, Key::Space);
        assert_eq!(page.get(), 1, "Space turns a focused notebook");
        press(&mut desk, Key::Enter);
        press(&mut desk, Key::Down);
        assert_eq!(page.get(), 2, "engaged: arrows turn");
        press(&mut desk, Key::Escape);
        // The star: open its menu with the mouse, pick Size > Larger from the keyboard.
        let r = desk.main.placements()[id].rect;
        let star = Notebook::star_at(r);
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(star)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(star)]);
        assert!(desk.radial.is_open());
        let before_end = {
            press(&mut desk, Key::Escape); // close the menu
            desk.set_focus(Some(id));
            press(&mut desk, Key::End);
            page.get()
        };
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(star)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(star)]);
        for k in [Key::Char('4'), Key::Char('1')] {
            press(&mut desk, k); // 4: the Size petal opens its ring; 1: Larger
        }
        desk.set_focus(Some(id));
        press(&mut desk, Key::End);
        assert!(page.get() > before_end, "bigger print, more pages: {before_end} -> {}", page.get());
    }
}

