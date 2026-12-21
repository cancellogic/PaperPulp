//! Hand-to-ear dialogue recall button & open book-like log of who said what when.
//!
//! Speech and thought bubbles fade out after 6 seconds by default. `WhatButton` sits quietly
//! on the desk as a language-free hand-cupped-to-ear icon and pops open a bound two-page
//! dialogue logbook (folding into a single-page pocket notebook when narrow) so the user can
//! always see who said what and when.

use std::cell::Cell;
use std::path::PathBuf;

use lyon::math::point;
use lyon::path::Path;
use lyon::tessellation::FillRule;

use crate::bubble::{BubbleKind, DialogueEntry, DialogueLog};
use crate::canvas::Canvas;
use crate::clipboard;
use crate::save_sheet::{self, SaveSheet, SheetAction};
use crate::geom::{Rect, Vec2};
use crate::glyph::{self, GlyphCtx};
use crate::motion::Impulse;
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::{TEXT_NORMAL, TEXT_SMALL};

/// Compact stackable hand-to-ear button that pops open the desk's book-like dialogue log.
///
/// Add one with `desk.add_what_button()` or construct it manually with `WhatButton::new(log, open)`.
pub struct WhatButton {
    label: String,
    log: DialogueLog,
    open: Var<bool>,
    seen: Cell<usize>,
    flash: Impulse,
    clock: f32,
}

impl WhatButton {
    pub fn new(log: DialogueLog, open: Var<bool>) -> Self {
        Self {
            label: String::from("Dialogue Log"),
            log,
            open,
            seen: Cell::new(0),
            flash: Impulse::new(7.0),
            clock: 0.0,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Number of logged messages not yet viewed.
    pub fn unread_count(&self) -> usize {
        let total = self.log.len();
        if self.open.get() {
            self.seen.set(total);
            return 0;
        }
        total.saturating_sub(self.seen.get())
    }
}

impl Piece for WhatButton {
    fn describe(&self) -> crate::describe::Description {
        let n = self.log.len();
        crate::describe::Description::new(crate::describe::Role::Button, self.label.clone()).value(format!("{n} things said")).clickable()
    }

    fn title(&self) -> &str {
        &self.label
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(56.0, 46.0),
            Fold::Compact => Vec2::new(42.0, 34.0),
            Fold::Spine => Vec2::new(28.0, 28.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        if self.open.get() {
            theme.accent
        } else if self.unread_count() > 0 {
            theme.brass
        } else {
            theme.rim
        }
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Space | Key::Enter => crate::piece::click_center(self, rect, fold),
            _ => Touch::NONE,
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Pip) {
                    return Touch::UNFOLD;
                }
                let next = !self.open.get();
                self.open.set(next);
                self.seen.set(self.log.len());
                self.flash.trigger();
                return Touch::CHANGED;
            }
        }
        Touch::NONE
    }

    fn next_frame_in(&self) -> f32 {
        if !self.flash.is_settled() {
            0.0
        } else if self.open.get() || self.unread_count() > 0 {
            crate::motion::BREATH_FRAME
        } else {
            f32::INFINITY
        }
    }

    fn step(&mut self, dt: f32) {
        self.flash.step(dt);
        if self.open.get() {
            self.seen.set(self.log.len());
        }
        if self.open.get() || self.unread_count() > 0 || !self.flash.is_settled() {
            self.clock = (self.clock + dt) % 600.0;
        }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let is_open = self.open.get();
        let unread = self.unread_count();
        let f = self.flash.level;

        let bg = if is_open {
            [
                theme.accent[0] * 0.18 + theme.sheet[0] * 0.82,
                theme.accent[1] * 0.18 + theme.sheet[1] * 0.82,
                theme.accent[2] * 0.18 + theme.sheet[2] * 0.82,
                1.0,
            ]
        } else if f > 0.01 {
            [
                theme.sheet[0] * (1.0 - f * 0.15) + theme.accent[0] * (f * 0.15),
                theme.sheet[1] * (1.0 - f * 0.15) + theme.accent[1] * (f * 0.15),
                theme.sheet[2] * (1.0 - f * 0.15) + theme.accent[2] * (f * 0.15),
                1.0,
            ]
        } else {
            theme.sheet
        };
        let rim = if is_open {
            theme.accent
        } else if unread > 0 {
            theme.brass
        } else {
            theme.rim
        };

        match fold {
            Fold::Open | Fold::Compact => {
                c.fill_rounded_rect(rect, 6.0, bg);
                c.stroke_rounded_rect(rect, 6.0, if is_open { 1.8 } else { 1.2 }, rim);

                // Language-free hand-cupped-to-ear icon centered on the tactile button cap
                let compact = matches!(fold, Fold::Compact);
                let pad = if compact { 4.5 } else { 6.0 };
                let side = ((rect.w - pad * 2.0).min(rect.h - pad * 2.0)).clamp(14.0, 96.0);
                let icon_box = Rect::new(
                    rect.center().x - side * 0.5,
                    rect.center().y - side * 0.5,
                    side,
                    side,
                );
                let gctx = GlyphCtx {
                    rect: icon_box,
                    state: usize::from(is_open),
                    states: 2,
                    smooth: if is_open { 1.0 } else { 0.0 },
                    t: self.clock,
                    flash: f,
                    theme,
                    accent: theme.accent,
                };
                glyph::hand_to_ear(c, &gctx);

                // Quiet unread counter badge tucked in the top-right corner
                if unread > 0 {
                    let count_str = if unread > 99 {
                        String::from("99+")
                    } else {
                        unread.to_string()
                    };
                    let badge_r = if compact { 6.5 } else { 7.8 };
                    let bc = Vec2::new(rect.right() - badge_r - 2.5, rect.y + badge_r + 2.5);
                    c.fill_circle(bc, badge_r, theme.accent);
                    c.text(
                        FontRole::Mono,
                        &count_str,
                        bc,
                        TEXT_SMALL,
                        [0.98, 0.97, 0.94, 1.0],
                        Align::Center,
                    );
                }
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, bg);
                c.stroke_rounded_rect(rect, 5.0, 1.2, rim);
                let icon_box = rect.inset(3.5, 3.5);
                let gctx = GlyphCtx {
                    rect: icon_box,
                    state: usize::from(is_open),
                    states: 2,
                    smooth: if is_open { 1.0 } else { 0.0 },
                    t: self.clock,
                    flash: f,
                    theme,
                    accent: theme.accent,
                };
                glyph::hand_to_ear(c, &gctx);
                if unread > 0 {
                    c.fill_circle(Vec2::new(rect.right() - 4.5, rect.y + 4.5), 2.8, theme.accent);
                }
            }
            Fold::Pip => {
                c.fill_circle(
                    rect.center(),
                    (rect.min_dim() * 0.42).max(2.5),
                    if is_open || unread > 0 { theme.accent } else { theme.ink_muted },
                );
            }
        }
    }
}

/// Desk-level open hardcover logbook overlay showing who said what when.
pub(crate) struct DialogueSheet {
    pub open: Var<bool>,
    /// How many spreads back from the latest spread the reader has turned (0 = latest).
    spread_back: usize,
    copy_handle: Option<clipboard::CopyTicket>,
    save_sheet: Option<SaveSheet>,
    pub save_dir: Option<PathBuf>,
    stamp_text: String,
    stamp_ttl: f32,
}

impl DialogueSheet {
    pub fn new() -> Self {
        Self {
            open: Var::new(false),
            spread_back: 0,
            copy_handle: None,
            save_sheet: None,
            save_dir: None,
            stamp_text: String::new(),
            stamp_ttl: 0.0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn set_open(&mut self, open: bool) {
        self.open.set(open);
        if open {
            self.spread_back = 0;
        } else {
            self.save_sheet = None;
        }
    }

    pub fn card_rect(viewport: Vec2) -> Rect {
        let pad = 16.0;
        let max_w = (viewport.x - pad * 2.0).max(160.0);
        let max_h = (viewport.y - pad * 2.0).max(120.0);
        let w = (viewport.x * 0.72).clamp(260.0, 680.0).min(max_w);
        let h = (viewport.y * 0.72).clamp(185.0, 440.0).min(max_h);
        Rect::new((viewport.x - w) * 0.5, (viewport.y - h) * 0.5, w, h)
    }

    /// Layout geometry for the open book: `(two_page, header_h, left_page, right_page_opt)`.
    fn book_geometry(card: Rect) -> (bool, f32, Rect, Option<Rect>) {
        let header_h = 34.0;
        let cover_pad_x = 10.0;
        let cover_pad_b = 11.0;
        let pages_rect = Rect::new(
            card.x + cover_pad_x,
            card.y + header_h + 2.0,
            (card.w - cover_pad_x * 2.0).max(80.0),
            (card.h - header_h - cover_pad_b - 2.0).max(60.0),
        );
        let two_page = card.w >= 430.0;
        if two_page {
            let half = pages_rect.w * 0.5;
            let left = Rect::new(pages_rect.x, pages_rect.y, half, pages_rect.h);
            let right = Rect::new(pages_rect.x + half, pages_rect.y, half, pages_rect.h);
            (true, header_h, left, Some(right))
        } else {
            (false, header_h, pages_rect, None)
        }
    }

    /// Top bar button rects: `(prev_r, next_r, save_r, copy_r, clear_r, close_r)`.
    fn header_buttons(card: Rect) -> (Rect, Rect, Rect, Rect, Rect, Rect) {
        let btn_h = 21.0;
        let y = card.y + 6.5;
        let close = Rect::new(card.right() - 28.0, y, 22.0, btn_h);
        let clear = Rect::new(close.x - 46.0, y, 42.0, btn_h);
        let copy = Rect::new(clear.x - 44.0, y, 40.0, btn_h);
        let save = Rect::new(copy.x - 44.0, y, 40.0, btn_h);
        let next = Rect::new(save.x - 28.0, y, 22.0, btn_h);
        let prev = Rect::new(next.x - 25.0, y, 22.0, btn_h);
        (prev, next, save, copy, clear, close)
    }

    fn compute_spread_count(card: Rect, entries: &[DialogueEntry]) -> (usize, usize, usize) {
        let (two_page, _hh, left_page, _right_opt) = Self::book_geometry(card);
        let row_h = 18.0;
        let inner_w = (left_page.w - 64.0).max(60.0);
        let max_chars = ((inner_w / 6.3).floor().max(12.0)) as usize;
        let body_h = (left_page.h - 32.0).max(row_h);
        let rows_per_page = ((body_h / row_h).floor() as usize).max(2);
        let rows = build_visual_rows(entries, max_chars);
        let pages = paginate_rows(&rows, rows_per_page);
        let page_count = pages.len().max(1);
        let spread_count = if two_page {
            (page_count + 1) / 2
        } else {
            page_count
        };
        (spread_count.max(1), rows_per_page, max_chars)
    }

    pub fn step(&mut self, dt: f32) {
        if let Some(h) = &self.copy_handle {
            if let Some(res) = h.outcome() {
                self.stamp_text = match res {
                    clipboard::Copied::Clipboard => String::from("Copied"),
                    clipboard::Copied::File(_) => String::from("Saved"),
                    clipboard::Copied::Failed(_) => String::from("Failed"),
                };
                self.stamp_ttl = 2.5;
                self.copy_handle = None;
            }
        }
        if let Some(sheet) = &mut self.save_sheet {
            sheet.step(dt);
        }
        if self.stamp_ttl > 0.0 {
            self.stamp_ttl = (self.stamp_ttl - dt).max(0.0);
        }
    }

    pub fn next_frame_in(&self) -> f32 {
        let mut wait = if self.stamp_ttl > 0.0 || self.copy_handle.is_some() {
            0.0
        } else {
            f32::INFINITY
        };
        if self.save_sheet.is_some() {
            wait = wait.min(0.5);
        }
        wait
    }

    /// Handle input while the dialogue logbook is open. Consumes events aimed at the modal book
    /// (and closes on Escape or outside click).
    pub fn input(&mut self, ev: &Event, viewport: Vec2, log: &DialogueLog) -> bool {
        if !self.is_open() {
            return false;
        }
        let card = Self::card_rect(viewport);
        if let Some(sheet) = &mut self.save_sheet {
            match sheet.input(ev, card) {
                SheetAction::Stay(_) => return true,
                SheetAction::Cancel(_) => {
                    self.save_sheet = None;
                    return true;
                }
                SheetAction::Commit(raw) => {
                    let path = save_sheet::resolve_save_path(
                        &raw,
                        "dialogue-log",
                        "txt",
                        self.save_dir.as_deref(),
                    );
                    self.save_sheet = None;
                    let transcript = log.format_transcript();
                    self.stamp_text = match save_sheet::write_str_with_parents(&path, &transcript) {
                        Ok(()) => String::from("Saved"),
                        Err(_) => String::from("Save failed"),
                    };
                    self.stamp_ttl = 3.0;
                    return true;
                }
            }
        }
        let (prev_r, next_r, save_r, copy_r, clear_r, close_r) = Self::header_buttons(card);
        let entries = log.entries();
        let (spread_count, _, _) = Self::compute_spread_count(card, &entries);
        let max_back = spread_count.saturating_sub(1);
        self.spread_back = self.spread_back.min(max_back);

        match *ev {
            Event::Key(Key::Escape) => {
                self.set_open(false);
                true
            }
            Event::Key(Key::Left | Key::Up | Key::PageUp) => {
                self.spread_back = (self.spread_back + 1).min(max_back);
                true
            }
            Event::Key(Key::Right | Key::Down | Key::PageDown) => {
                self.spread_back = self.spread_back.saturating_sub(1);
                true
            }
            Event::Key(Key::End) => {
                self.spread_back = 0;
                true
            }
            Event::Key(Key::Home) => {
                self.spread_back = max_back;
                true
            }
            Event::Scroll(pos, delta) if card.contains(pos) => {
                if delta > 0.0 {
                    self.spread_back = (self.spread_back + 1).min(max_back);
                } else if delta < 0.0 {
                    self.spread_back = self.spread_back.saturating_sub(1);
                }
                true
            }
            Event::PointerDown(p) => {
                if !card.contains(p) || close_r.contains(p) {
                    self.set_open(false);
                    return true;
                }
                if prev_r.contains(p) {
                    self.spread_back = (self.spread_back + 1).min(max_back);
                    return true;
                }
                if next_r.contains(p) {
                    self.spread_back = self.spread_back.saturating_sub(1);
                    return true;
                }
                if save_r.contains(p) {
                    let dir = save_sheet::base_save_dir(self.save_dir.as_deref());
                    let name = save_sheet::default_filename("dialogue-log", "txt", &dir);
                    self.save_sheet = Some(SaveSheet::new("Save dialogue log (.txt)", "txt", name));
                    return true;
                }
                if copy_r.contains(p) {
                    let transcript = log.format_transcript();
                    self.copy_handle = Some(clipboard::copy(transcript));
                    self.stamp_text = String::from("Copying...");
                    self.stamp_ttl = 1.5;
                    return true;
                }
                if clear_r.contains(p) {
                    log.clear();
                    self.spread_back = 0;
                    self.stamp_text = String::from("Cleared");
                    self.stamp_ttl = 1.6;
                    return true;
                }
                // Clicking near the outer left/right page edges turns pages like a physical book
                let (_two, hh, _, _) = Self::book_geometry(card);
                if p.y > card.y + hh {
                    if p.x < card.x + 28.0 {
                        self.spread_back = (self.spread_back + 1).min(max_back);
                    } else if p.x > card.right() - 28.0 {
                        self.spread_back = self.spread_back.saturating_sub(1);
                    }
                }
                true
            }
            Event::PointerUp(_) | Event::PointerMove(_) => true,
            _ => false,
        }
    }

    pub fn draw(&self, c: &mut dyn Canvas, viewport: Vec2, theme: &Theme, log: &DialogueLog) {
        if !self.is_open() {
            return;
        }
        // Soft desk dim veil behind the open book
        c.fill_rect(Rect::from_size(viewport.x, viewport.y), [0.04, 0.04, 0.06, 0.42]);

        let card = Self::card_rect(viewport);
        let (two_page, header_h, left_page, right_page_opt) = Self::book_geometry(card);

        // Warm saddle-leather hardcover boards + soft desk drop shadow
        let shadow = Rect::new(card.x + 4.0, card.y + 6.0, card.w, card.h);
        c.fill_rounded_rect(shadow, 9.0, [0.02, 0.02, 0.04, 0.40]);

        let cover_col = [0.28, 0.18, 0.12, 1.0];
        let cover_rim = [0.15, 0.09, 0.06, 1.0];
        let brass_col = [0.80, 0.65, 0.34, 1.0];
        let cream_page = [0.975, 0.960, 0.916, 1.0];
        let page_edge = [0.85, 0.80, 0.71, 1.0];
        let paper_ink = [0.11, 0.12, 0.15, 1.0];
        let paper_muted = [0.40, 0.41, 0.45, 1.0];

        c.fill_rounded_rect(card, 9.0, cover_col);
        c.stroke_rounded_rect(card, 9.0, 1.8, cover_rim);

        // Small brass corner clasps on the leather cover
        for (cx, cy) in [
            (card.x + 5.5, card.y + 5.5),
            (card.right() - 5.5, card.y + 5.5),
            (card.x + 5.5, card.bottom() - 5.5),
            (card.right() - 5.5, card.bottom() - 5.5),
        ] {
            c.fill_circle(Vec2::new(cx, cy), 2.3, brass_col);
        }

        // Silk bookmark ribbon peeking out below the bottom spine
        let spine_x = if two_page {
            left_page.right()
        } else {
            left_page.x + 2.0
        };
        if two_page {
            let mut rib = Path::builder();
            let rx = spine_x;
            let ry0 = left_page.bottom() - 1.0;
            let ry1 = card.bottom() + 9.0;
            rib.begin(point(rx - 4.5, ry0));
            rib.line_to(point(rx + 4.5, ry0));
            rib.line_to(point(rx + 4.5, ry1));
            rib.line_to(point(rx, ry1 - 4.0));
            rib.line_to(point(rx - 4.5, ry1));
            rib.end(true);
            c.fill_path(&rib.build(), FillRule::NonZero, [0.68, 0.16, 0.16, 1.0]);
        }

        // Stacked page-block thickness under the open spread
        let block = Rect::new(
            left_page.x - 3.0,
            left_page.y + 2.0,
            if let Some(rp) = right_page_opt {
                left_page.w + rp.w + 6.0
            } else {
                left_page.w + 6.0
            },
            left_page.h + 3.0,
        );
        c.fill_rounded_rect(block, 3.0, page_edge);
        c.stroke_rounded_rect(block, 3.0, 0.9, [0.64, 0.58, 0.49, 1.0]);

        // Cream vellum page surfaces
        let full_spread = Rect::new(
            left_page.x,
            left_page.y,
            if let Some(rp) = right_page_opt {
                left_page.w + rp.w
            } else {
                left_page.w
            },
            left_page.h,
        );
        c.fill_rounded_rect(full_spread, 2.5, cream_page);
        c.stroke_rounded_rect(full_spread, 2.5, 1.0, [0.70, 0.64, 0.55, 1.0]);

        // Subtle side page-stack lines on left and right outer edges
        for offset in [1.5, 3.0] {
            c.stroke_line(
                Vec2::new(full_spread.x - offset, full_spread.y + 3.0),
                Vec2::new(full_spread.x - offset, full_spread.bottom() - 1.0),
                0.7,
                [0.62, 0.57, 0.48, 0.7],
            );
            c.stroke_line(
                Vec2::new(full_spread.right() + offset, full_spread.y + 3.0),
                Vec2::new(full_spread.right() + offset, full_spread.bottom() - 1.0),
                0.7,
                [0.62, 0.57, 0.48, 0.7],
            );
        }

        // Compute paginated rows for the book
        let entries = log.entries();
        let (spread_count, rows_per_page, max_chars) = Self::compute_spread_count(card, &entries);
        let rows = build_visual_rows(&entries, max_chars);
        let pages = paginate_rows(&rows, rows_per_page);
        let max_back = spread_count.saturating_sub(1);
        let back = self.spread_back.min(max_back);
        let active_spread = max_back.saturating_sub(back);

        // Top leather binding bar: hand-to-ear icon + count on left; page turns + Copy/Clear/Close on right
        let icon_rect = Rect::new(card.x + 12.0, card.y + 5.0, 24.0, 24.0);
        let mut header_theme = theme.clone();
        header_theme.ink = [0.97, 0.94, 0.87, 1.0];
        header_theme.brass = brass_col;
        let gctx = GlyphCtx {
            rect: icon_rect,
            state: 0,
            states: 2,
            smooth: 0.0,
            t: 0.0,
            flash: 0.0,
            theme: &header_theme,
            accent: brass_col,
        };
        glyph::hand_to_ear(c, &gctx);

        let page_summary = if two_page {
            let p1 = active_spread * 2 + 1;
            let p2 = (p1 + 1).min(pages.len().max(1));
            if p1 == p2 {
                format!("{}  ·  p. {}", entries.len(), p1)
            } else {
                format!("{}  ·  p. {}-{}", entries.len(), p1, p2)
            }
        } else {
            format!("{}  ·  p. {}/{}", entries.len(), active_spread + 1, spread_count)
        };
        c.text(
            FontRole::Mono,
            &page_summary,
            Vec2::new(icon_rect.right() + 7.0, card.y + header_h * 0.5),
            TEXT_NORMAL,
            [0.95, 0.92, 0.84, 1.0],
            Align::Left,
        );

        let (prev_r, next_r, save_r, copy_r, clear_r, close_r) = Self::header_buttons(card);
        let can_prev = active_spread > 0;
        let can_next = active_spread + 1 < spread_count;

        // Transient confirmation stamp ("Copied" / "Cleared") to the left of the prev button
        if self.stamp_ttl > 0.0 && !self.stamp_text.is_empty() && prev_r.x - (icon_rect.right() + 92.0) > 48.0 {
            c.text(
                FontRole::Mono,
                &self.stamp_text,
                Vec2::new(prev_r.x - 8.0, card.y + header_h * 0.5),
                TEXT_SMALL,
                brass_col,
                Align::Right,
            );
        }

        // Prev / Next page-turn buttons with crisp drawn vector chevrons (zero font-glyph dependency)
        for (r, enabled, is_prev) in [(prev_r, can_prev, true), (next_r, can_next, false)] {
            c.fill_rounded_rect(
                r,
                4.0,
                if enabled { [0.95, 0.92, 0.85, 1.0] } else { [0.36, 0.25, 0.18, 1.0] },
            );
            c.stroke_rounded_rect(r, 4.0, 1.0, cover_rim);
            let m = r.center();
            let col = if enabled { paper_ink } else { [0.58, 0.49, 0.41, 0.7] };
            let dx = if is_prev { -3.0 } else { 3.0 };
            let mut tri = Path::builder();
            tri.begin(point(m.x + dx, m.y));
            tri.line_to(point(m.x - dx, m.y - 4.2));
            tri.line_to(point(m.x - dx, m.y + 4.2));
            tri.end(true);
            c.fill_path(&tri.build(), FillRule::NonZero, col);
        }

        // Save, Copy & Clear buttons
        for (r, label) in [(save_r, "Save"), (copy_r, "Copy"), (clear_r, "Clear")] {
            c.fill_rounded_rect(r, 4.0, [0.96, 0.94, 0.88, 1.0]);
            c.stroke_rounded_rect(r, 4.0, 1.0, cover_rim);
            c.text(FontRole::Mono, label, r.center(), TEXT_SMALL, paper_ink, Align::Center);
        }

        // Close button with crisp vector X
        c.fill_rounded_rect(close_r, 4.0, [0.78, 0.22, 0.18, 1.0]);
        c.stroke_rounded_rect(close_r, 4.0, 1.0, cover_rim);
        let cm = close_r.center();
        c.stroke_line(
            Vec2::new(cm.x - 4.0, cm.y - 4.0),
            Vec2::new(cm.x + 4.0, cm.y + 4.0),
            1.6,
            [0.98, 0.97, 0.95, 1.0],
        );
        c.stroke_line(
            Vec2::new(cm.x - 4.0, cm.y + 4.0),
            Vec2::new(cm.x + 4.0, cm.y - 4.0),
            1.6,
            [0.98, 0.97, 0.95, 1.0],
        );

        // Draw left page (and right page if two-page open spread)
        let row_h = 18.0;
        let left_idx = if two_page { active_spread * 2 } else { active_spread };
        let left_rows = pages.get(left_idx).copied().unwrap_or(&[]);
        draw_book_page(
            c,
            left_page,
            left_rows,
            left_idx + 1,
            true,
            row_h,
            paper_ink,
            paper_muted,
            entries.is_empty(),
        );

        if let Some(right_page) = right_page_opt {
            let right_idx = active_spread * 2 + 1;
            let right_rows = pages.get(right_idx).copied().unwrap_or(&[]);
            draw_book_page(
                c,
                right_page,
                right_rows,
                right_idx + 1,
                false,
                row_h,
                paper_ink,
                paper_muted,
                false,
            );

            // Center gutter shadow & sewn binding crease separating the two pages
            for (w, a) in [(16.0, 0.045), (9.0, 0.075), (4.0, 0.11)] {
                c.fill_rect(
                    Rect::new(spine_x - w, full_spread.y, w * 2.0, full_spread.h),
                    [0.24, 0.18, 0.11, a],
                );
            }
            c.stroke_line(
                Vec2::new(spine_x, full_spread.y),
                Vec2::new(spine_x, full_spread.bottom()),
                1.2,
                [0.45, 0.37, 0.28, 0.72],
            );
            // Tiny binding stitch marks along the center crease
            for frac in [0.18, 0.50, 0.82] {
                let sy = full_spread.y + full_spread.h * frac;
                c.stroke_line(
                    Vec2::new(spine_x - 2.2, sy),
                    Vec2::new(spine_x + 2.2, sy),
                    1.0,
                    [0.42, 0.34, 0.24, 0.55],
                );
            }
        }

        // Inline SaveSheet prompt when the user clicks Save
        if let Some(sheet) = &self.save_sheet {
            sheet.draw(c, card, theme);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_book_page(
    c: &mut dyn Canvas,
    page: Rect,
    rows: &[VisualRow],
    page_num: usize,
    is_left: bool,
    row_h: f32,
    paper_ink: [f32; 4],
    paper_muted: [f32; 4],
    show_empty_hint: bool,
) {
    let pad_outer = 14.0;
    let pad_inner = 16.0;
    let pad_l = if is_left { pad_outer } else { pad_inner };
    let pad_r = if is_left { pad_inner } else { pad_outer };
    let top_y = page.y + 12.0;
    let footer_h = 18.0;
    let body = Rect::new(
        page.x + pad_l,
        top_y,
        (page.w - pad_l - pad_r).max(40.0),
        (page.h - 12.0 - footer_h).max(24.0),
    );

    // Subtle notebook ruled lines across the page
    let line_count = ((body.h / row_h).floor() as usize).max(1);
    for i in 0..=line_count {
        let ly = body.y + i as f32 * row_h;
        if ly <= body.bottom() + 1.0 {
            c.stroke_line(
                Vec2::new(body.x, ly),
                Vec2::new(body.right(), ly),
                0.65,
                [0.82, 0.79, 0.72, 0.52],
            );
        }
    }

    // Quiet vertical time-margin rule separating WHEN from WHO/WHAT
    let margin_x = body.x + 38.0;
    c.stroke_line(
        Vec2::new(margin_x, body.y),
        Vec2::new(margin_x, body.bottom()),
        0.7,
        [0.80, 0.54, 0.48, 0.42],
    );

    c.push_clip(body);

    if show_empty_hint {
        c.text(
            FontRole::Ui,
            "Quiet desk - bubbles are logged here as they speak.",
            body.center(),
            TEXT_NORMAL,
            paper_muted,
            Align::Center,
        );
    } else {
        for (i, row) in rows.iter().enumerate() {
            let y = body.y + i as f32 * row_h + row_h * 0.52;
            match row {
                VisualRow::Header { time, speaker, kind, is_question } => {
                    // WHEN in the left margin
                    c.text(
                        FontRole::Mono,
                        time,
                        Vec2::new(margin_x - 5.0, y),
                        TEXT_SMALL,
                        paper_muted,
                        Align::Right,
                    );
                    // WHO dot + speaker name
                    let dot_x = margin_x + 9.0;
                    let dot_col = match (*kind, *is_question) {
                        (BubbleKind::Thought, _) => [0.22, 0.44, 0.72, 1.0],
                        (BubbleKind::Speech, true) => [0.76, 0.46, 0.08, 1.0],
                        (BubbleKind::Speech, false) => [0.78, 0.28, 0.16, 1.0],
                    };
                    c.fill_circle(Vec2::new(dot_x, y), 3.1, dot_col);
                    let tag = match (*kind, *is_question) {
                        (BubbleKind::Thought, _) => format!("{speaker} (thought)"),
                        (BubbleKind::Speech, true) => format!("{speaker} (asked)"),
                        (BubbleKind::Speech, false) => speaker.clone(),
                    };
                    c.text(
                        FontRole::Mono,
                        &tag,
                        Vec2::new(dot_x + 7.5, y),
                        TEXT_SMALL,
                        paper_ink,
                        Align::Left,
                    );
                }
                VisualRow::Line(line) => {
                    // WHAT was said
                    c.text(
                        FontRole::Ui,
                        line,
                        Vec2::new(margin_x + 7.5, y),
                        TEXT_NORMAL,
                        paper_ink,
                        Align::Left,
                    );
                }
            }
        }
    }

    c.pop_clip();

    // Quiet folio page number at the outer bottom corner
    let folio_x = if is_left { page.x + pad_l + 2.0 } else { page.right() - pad_r - 2.0 };
    let folio_align = if is_left { Align::Left } else { Align::Right };
    c.text(
        FontRole::Mono,
        &page_num.to_string(),
        Vec2::new(folio_x, page.bottom() - 9.0),
        TEXT_SMALL,
        paper_muted,
        folio_align,
    );
}

enum VisualRow {
    Header { time: String, speaker: String, kind: BubbleKind, is_question: bool },
    Line(String),
}

fn build_visual_rows(entries: &[DialogueEntry], max_chars: usize) -> Vec<VisualRow> {
    let mut rows = Vec::new();
    for e in entries {
        let secs = e.at_secs.max(0.0).round() as u64;
        let time = format!("{:02}:{:02}", secs / 60, secs % 60);
        let speaker = if e.speaker_name.is_empty() {
            String::from("Desk")
        } else {
            e.speaker_name.clone()
        };
        rows.push(VisualRow::Header {
            time,
            speaker,
            kind: e.kind,
            is_question: e.is_question,
        });
        for raw_line in e.text.lines() {
            let mut cur = String::new();
            for word in raw_line.split_whitespace() {
                if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > max_chars {
                    rows.push(VisualRow::Line(std::mem::take(&mut cur)));
                }
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(word);
            }
            if !cur.is_empty() {
                rows.push(VisualRow::Line(cur));
            }
        }
    }
    rows
}

/// Chunk visual rows into pages without stranding a `Header` alone on the bottom line of a page.
fn paginate_rows(rows: &[VisualRow], rows_per_page: usize) -> Vec<&[VisualRow]> {
    if rows.is_empty() {
        return Vec::new();
    }
    let cap = rows_per_page.max(2);
    let mut pages = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let mut end = (i + cap).min(rows.len());
        // Avoid orphan header at the very bottom of a page when text follows it
        if end < rows.len()
            && end > i + 1
            && matches!(rows[end - 1], VisualRow::Header { .. })
            && matches!(rows[end], VisualRow::Line(_))
        {
            end -= 1;
        }
        pages.push(&rows[i..end]);
        i = end;
    }
    pages
}
