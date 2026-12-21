//! Paper pages shared by `Book` and `Notebook` (and, later, the teleprinter): pagination, page snapshots that keep a
//! drawn page cheap, binding and reading direction, and the cheat page turn.
//!
//! Function roadmap
//! ----------------
//! *Pagination.* Text splits into pages at form feeds (`\x0C`), then into paragraphs at newlines. Paragraphs
//! word-wrap to the page's text width, measured with the canvas (so zoom and font changes count), and the lines fill
//! pages of a fixed line count. A word too wide for a line breaks by character. A form-feed section always makes at
//! least one page, so an empty section is a deliberate blank page.
//!
//! *Snapshots.* A page is drawn once with its real top-left corner, captured as triangles relative to that corner,
//! rolled back, and then replayed every frame through a point map. A replay is one vertex copy: no text layout and
//! no tessellation. The cache key is (text version, page size, a text-measure probe); any change re-paginates and
//! drops every snapshot. Only the `KEEP` most recently shown pages keep snapshots (least recently used goes first).
//! Canvases that can't record simply draw the page every frame.
//!
//! *The cheat turn.* A turning page is its snapshot replayed squashed toward the binding, `x' = hinge + (x - hinge) * k`
//! (or the same in y for a top binding). A two-page spread folds the old leaf in during the first half of the turn and
//! unfolds the new leaf during the second. The desk is asked for a frame only every `FLIP_FRAME` seconds, so a
//! `FLIP_SECS` turn shows two or three in-between frames. The eye fills in the rest; nothing is simulated.

use crate::canvas::{capture, Canvas, Snapshot};
use crate::geom::{Rect, Vec2};
use crate::text::{Align, FontRole};

/// Which edge pages are bound on (and turn around).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    Left,
    Right,
    /// A reporter's pad: pages flip up and over.
    Top,
}

/// Reading order of the pages. Right-to-left scripts (Arabic, Hebrew, Persian, Urdu) and traditional vertical
/// Chinese and Japanese books are bound on the right and open the other way.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ReadingDirection {
    #[default]
    Ltr,
    Rtl,
}

impl ReadingDirection {
    /// The side a book or notebook in this direction is normally bound on.
    pub fn binding(self) -> Binding {
        match self {
            ReadingDirection::Ltr => Binding::Left,
            ReadingDirection::Rtl => Binding::Right,
        }
    }
}

/// Seconds a page turn takes.
pub(crate) const FLIP_SECS: f32 = 0.10;
/// While turning, ask for a frame this often: two or three in-between frames per turn, by design.
pub(crate) const FLIP_FRAME: f32 = 0.035;
/// Page snapshots kept (the pages nearest the reader).
const KEEP: usize = 8;

/// Text metrics of a page.
#[derive(Copy, Clone, Debug)]
pub(crate) struct PageText {
    pub font: f32,
    /// Line pitch as a multiple of the measured line height.
    pub leading: f32,
    /// Text inset from the page edge: left, top, right, bottom.
    pub margin: [f32; 4],
}

impl PageText {
    pub fn line_h(&self, c: &mut dyn Canvas) -> f32 {
        c.measure_text(FontRole::Ui, "Mg", self.font).y.max(self.font) * self.leading
    }

    /// Where text goes on a page of `size` (page-local coordinates).
    pub fn text_rect(&self, size: Vec2) -> Rect {
        let [l, t, r, b] = self.margin;
        Rect::new(l, t, (size.x - l - r).max(1.0), (size.y - t - b).max(1.0))
    }
}

/// A turn in progress.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Flip {
    /// Toward later pages (in reading order).
    pub forward: bool,
    /// 0..1 through the turn.
    pub t: f32,
    /// First page shown before the turn.
    pub from: usize,
}

impl Flip {
    pub fn step(flip: &mut Option<Flip>, dt: f32) {
        if let Some(f) = flip {
            f.t += dt.max(0.0) / FLIP_SECS;
            if f.t >= 1.0 {
                *flip = None;
            }
        }
    }
}

/// Draws one page: canvas, the page's rect, its index, its lines.
pub(crate) type PagePainter<'a> = dyn Fn(&mut dyn Canvas, Rect, usize, &[String]) + 'a;

/// Paginated text plus page snapshots.
#[derive(Default)]
pub(crate) struct Pages {
    key: Option<(u64, i32, i32, u32)>,
    pages: Vec<Vec<String>>,
    snaps: Vec<(usize, Snapshot)>,
    /// How many pages were laid out and captured (each one costs layout; tests watch this stay put).
    pub captures: usize,
    /// Scale the snapshots were drawn at (pages are laid out at a fixed paper size and drawn scaled).
    scale: f32,
}

impl Pages {
    /// Re-paginate if the text, page size, font or zoom changed since last time. `text` is only called then, so an
    /// unchanged book never even copies its text.
    pub fn prepare(&mut self, c: &mut dyn Canvas, text: impl FnOnce() -> String, version: u64, page: Vec2, style: &PageText) {
        let probe = c.measure_text(FontRole::Ui, "Mg", style.font);
        let key = (version, (page.x * 2.0).round() as i32, (page.y * 2.0).round() as i32, probe.x.to_bits() ^ probe.y.to_bits().rotate_left(7));
        if self.key == Some(key) {
            return;
        }
        let area = style.text_rect(page);
        let line_h = style.line_h(c);
        let per_page = ((area.h / line_h).floor() as usize).max(1);
        self.pages = paginate(c, &text(), style.font, area.w, per_page);
        self.snaps.clear();
        self.key = Some(key);
    }

    /// Pages are drawn at `scale` times their paper size. A new scale (the card was resized) redraws the snapshots
    /// at the new size, so text stays crisp; the pagination itself doesn't change.
    pub fn set_scale(&mut self, scale: f32) {
        if (scale - self.scale).abs() > self.scale * 0.005 {
            self.scale = scale;
            self.snaps.clear();
        }
    }

    pub fn count(&self) -> usize {
        self.pages.len().max(1)
    }

    /// Plain text of one paginated page (lines joined with newlines).
    pub fn page_text(&self, idx: usize) -> String {
        self.pages.get(idx).map(|lines| lines.join("
")).unwrap_or_default()
    }

    /// Draw page `idx` (blank paper past the end) whose top-left corner is `corner`, through `map` (identity for a
    /// still page, a squash while turning). `paint` draws the page with its top-left at the given rect's corner.
    pub fn draw(
        &mut self,
        c: &mut dyn Canvas,
        idx: usize,
        corner: Vec2,
        size: Vec2,
        map: &dyn Fn(Vec2) -> Vec2,
        paint: &PagePainter,
    ) {
        if let Some(i) = self.snaps.iter().position(|(k, _)| *k == idx) {
            let entry = self.snaps.remove(i);
            c.replay(&entry.1, &|p| map(Vec2::new(p.x + corner.x, p.y + corner.y)));
            self.snaps.push(entry);
            return;
        }
        let lines = self.pages.get(idx).cloned().unwrap_or_default();
        let rect = Rect::new(corner.x, corner.y, size.x, size.y);
        self.captures += 1;
        if let Some(snap) = capture(c, corner, |c| paint(c, rect, idx, &lines)) {
            c.replay(&snap, &|p| map(Vec2::new(p.x + corner.x, p.y + corner.y)));
            self.snaps.push((idx, snap));
            if self.snaps.len() > KEEP {
                self.snaps.remove(0);
            }
        }
    }
}

/// Split `text` into pages of at most `per_page` lines, each line at most `width` wide.
fn paginate(c: &mut dyn Canvas, text: &str, font: f32, width: f32, per_page: usize) -> Vec<Vec<String>> {
    let mut pages = Vec::new();
    for section in text.split('\x0C') {
        let mut lines: Vec<String> = Vec::new();
        for para in section.split('\n') {
            let mut line = String::new();
            for word in para.split_whitespace() {
                let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if c.measure_text(FontRole::Ui, &candidate, font).x <= width {
                    line = candidate;
                    continue;
                }
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                }
                for ch in word.chars() {
                    line.push(ch);
                    if c.measure_text(FontRole::Ui, &line, font).x > width && line.chars().count() > 1 {
                        line.pop();
                        lines.push(std::mem::take(&mut line));
                        line.push(ch);
                    }
                }
            }
            lines.push(line);
        }
        // A trailing newline shouldn't push an empty line onto a fresh page.
        while lines.len() > 1 && lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        for chunk in lines.chunks(per_page) {
            pages.push(chunk.to_vec());
        }
    }
    if pages.is_empty() {
        pages.push(Vec::new());
    }
    pages
}

/// Draw `lines` into `area` from the top, one per `line_h`.
pub(crate) fn draw_lines(c: &mut dyn Canvas, lines: &[String], area: Rect, line_h: f32, font: f32, ink: [f32; 4]) {
    for (i, line) in lines.iter().enumerate() {
        let y = area.y + line_h * (i as f32 + 0.5);
        c.text(FontRole::Ui, line, Vec2::new(area.x, y), font, ink, Align::Left);
    }
}

/// Map that places a page squashed by `k` (1 = flat open) toward the vertical line `hinge_x`.
pub(crate) fn squash_x(hinge_x: f32, k: f32) -> impl Fn(Vec2) -> Vec2 {
    move |p| Vec2::new(hinge_x + (p.x - hinge_x) * k, p.y)
}

/// Map that squashes toward the horizontal line `hinge_y` (top binding).
pub(crate) fn squash_y(hinge_y: f32, k: f32) -> impl Fn(Vec2) -> Vec2 {
    move |p| Vec2::new(p.x, hinge_y + (p.y - hinge_y) * k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::MeshCanvas;
    use crate::text::TextEngine;

    #[test]
    fn form_feeds_make_pages_and_long_text_spills_over() {
        let mut te = TextEngine::new();
        let mut c = MeshCanvas::new(Vec2::new(400.0, 400.0), &mut te);
        let pages = paginate(&mut c, "one\x0Ctwo\n\x0C\x0Cfour", 11.0, 200.0, 3);
        assert_eq!(pages.len(), 4, "{pages:?}");
        assert_eq!(pages[2], vec![String::new()], "an empty section is a deliberate blank page");
        let long = "word ".repeat(200);
        let pages = paginate(&mut c, &long, 11.0, 120.0, 5);
        assert!(pages.len() > 3 && pages.iter().all(|p| p.len() <= 5));
    }

    #[test]
    fn a_page_is_laid_out_once_then_replayed() {
        let mut te = TextEngine::new();
        let mut pages = Pages::default();
        let style = PageText { font: 11.0, leading: 1.3, margin: [10.0, 10.0, 10.0, 10.0] };
        let size = Vec2::new(200.0, 260.0);
        let paint = |c: &mut dyn Canvas, r: Rect, _i: usize, lines: &[String]| {
            c.fill_rect(r, [1.0, 1.0, 1.0, 1.0]);
            draw_lines(c, lines, r.inset(10.0, 10.0), 14.0, 11.0, [0.0, 0.0, 0.0, 1.0]);
        };
        let mut counts = Vec::new();
        for frame in 0..5 {
            let mut c = MeshCanvas::new(Vec2::new(400.0, 400.0), &mut te);
            pages.prepare(&mut c, || "Hello, flat paper. Hello again.".into(), 1, size, &style);
            let at = Vec2::new(20.0 + frame as f32, 30.0); // the card may move; the snapshot follows
            pages.draw(&mut c, 0, at, size, &|p| p, &paint);
            counts.push((c.vertices().len(), c.indices().len()));
        }
        assert_eq!(pages.captures, 1, "laid out once");
        assert!(counts.windows(2).all(|w| w[0] == w[1]), "replays draw exactly what the first frame drew: {counts:?}");
        assert!(counts[0].0 > 100, "and it's real text, not nothing");
        // New text: laid out again.
        let mut c = MeshCanvas::new(Vec2::new(400.0, 400.0), &mut te);
        pages.prepare(&mut c, || "Different words now.".into(), 2, size, &style);
        pages.draw(&mut c, 0, Vec2::new(20.0, 30.0), size, &|p| p, &paint);
        assert_eq!(pages.captures, 2);
    }
}

/// What a reader asked for, by click, key or star menu. Shared by `Book`, `Notebook` and the teleprinter.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Leaf {
    Forward,
    Back,
    First,
    Last,
    /// Take every key (arrows too) until `LetGo`.
    Engage,
    LetGo,
    Close,
    Bigger,
    Smaller,
    CopyPage,
    CopyAll,
    Save,
}

pub(crate) const CMD_CLOSE: &str = "pages.close";
pub(crate) const CMD_PRIOR: &str = "pages.prior";
pub(crate) const CMD_NEXT: &str = "pages.next";
pub(crate) const CMD_BIGGER: &str = "pages.text_bigger";
pub(crate) const CMD_SMALLER: &str = "pages.text_smaller";
pub(crate) const CMD_COPY_PAGE: &str = "pages.copy_page";
pub(crate) const CMD_COPY_ALL: &str = "pages.copy_all";
pub(crate) const CMD_SAVE: &str = "pages.save";
/// Each Size > Larger / Smaller step, and the print range.
const PRINT_STEP: f32 = 1.15;
const PRINT_RANGE: (f32, f32) = (0.7, 2.3);

/// The reading state every paged piece shares: which page, a turn in progress, engaged or not, print size, the star
/// menu, and the reflow that keeps a reader at the same point in the text after a print change.
///
/// Function roadmap: input of any kind becomes a `Leaf`, and `apply` is the one place a `Leaf` changes state, so a
/// click, a key and a menu petal can't drift apart. Keys come in two levels: `focus_key` (the desk's focus ring is on
/// the piece) maps only keys that don't navigate (Space, Backspace, PageUp/PageDown, Home, End, Enter);
/// `engaged_key` adds arrows (Right/Down later, Left/Up earlier) and Escape to let go. A print change records how far
/// through the text the reader was; `after_prepare` (once the text is re-paginated) puts them back there.
pub(crate) struct Reader {
    pub page: crate::var::Var<usize>,
    pub engaged: bool,
    pub print: f32,
    reflow_at: std::cell::Cell<Option<f32>>,
    pub flip: Option<Flip>,
    pub flip_two_up: bool,
    pub menu: crate::radial::RadialVar,
    pub menu_request: Option<crate::radial::RadialRequest>,
    copy_ticket: Option<(crate::clipboard::CopyTicket, &'static str)>,
    pub stamp: Option<(String, f32)>,
    pub save_sheet: Option<crate::save_sheet::SaveSheet>,
    pub save_dir: Option<std::path::PathBuf>,
    pub count: std::cell::Cell<usize>,
    pub two_up: std::cell::Cell<bool>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            page: crate::var::Var::new(0),
            engaged: false,
            print: 1.0,
            reflow_at: std::cell::Cell::new(None),
            flip: None,
            flip_two_up: false,
            menu: crate::radial::RadialVar::new(),
            menu_request: None,
            copy_ticket: None,
            stamp: None,
            save_sheet: None,
            save_dir: None,
            count: std::cell::Cell::new(1),
            two_up: std::cell::Cell::new(false),
        }
    }
}

impl Reader {
    /// The page index shown first (clamped; even in a spread).
    pub fn shown(&self) -> usize {
        let p = self.page.get().min(self.count.get().saturating_sub(1));
        if self.two_up.get() { p & !1 } else { p }
    }

    pub fn style(&self, base: PageText) -> PageText {
        PageText { font: base.font * self.print, ..base }
    }

    /// Turn toward later (`forward`) or earlier pages. Returns whether a page turned.
    pub fn turn(&mut self, forward: bool) -> bool {
        let two_up = self.two_up.get();
        let step = if two_up { 2 } else { 1 };
        let last = self.count.get().saturating_sub(1);
        let here = self.shown();
        let next = if forward { (here + step <= last).then_some(here + step) } else { here.checked_sub(step) };
        match next {
            Some(n) => {
                self.flip = Some(Flip { forward, t: 0.0, from: here });
                self.flip_two_up = two_up;
                self.page.set(n);
                true
            }
            None => false,
        }
    }

    /// The one place a `Leaf` changes state. Returns `true` for `Close` (the piece decides what closing means).
    pub fn apply(&mut self, leaf: Leaf) -> bool {
        let last = self.count.get().saturating_sub(1);
        match leaf {
            Leaf::Forward => {
                self.turn(true);
            }
            Leaf::Back => {
                self.turn(false);
            }
            Leaf::First | Leaf::Last => {
                let to = if leaf == Leaf::First { 0 } else { last };
                self.page.set(if self.two_up.get() { to & !1 } else { to });
                self.flip = None;
            }
            Leaf::Engage => self.engaged = true,
            Leaf::LetGo => self.engaged = false,
            Leaf::Close => {
                self.engaged = false;
                return true;
            }
            Leaf::Bigger | Leaf::Smaller => {
                let k = if leaf == Leaf::Bigger { PRINT_STEP } else { 1.0 / PRINT_STEP };
                let print = (self.print * k).clamp(PRINT_RANGE.0, PRINT_RANGE.1);
                if (print - self.print).abs() > 1e-4 {
                    self.reflow_at.set(Some(self.page.get() as f32 / last.max(1) as f32));
                    self.print = print;
                    self.flip = None;
                }
            }
            Leaf::CopyPage | Leaf::CopyAll | Leaf::Save => {}
        }
        false
    }

    /// Keys while the piece has the focus ring (not engaged): nothing that would steal navigation.
    pub fn focus_key(key: crate::piece::Key) -> Option<Leaf> {
        use crate::piece::Key;
        Some(match key {
            Key::Space | Key::PageDown => Leaf::Forward,
            Key::Backspace | Key::PageUp => Leaf::Back,
            Key::Home => Leaf::First,
            Key::End => Leaf::Last,
            Key::Enter => Leaf::Engage,
            _ => return None,
        })
    }

    /// Keys while engaged: arrows turn too (Right and Down later, Left and Up earlier), Escape lets go.
    pub fn engaged_key(key: crate::piece::Key) -> Option<Leaf> {
        use crate::piece::Key;
        Some(match key {
            Key::Right | Key::Down => Leaf::Forward,
            Key::Left | Key::Up => Leaf::Back,
            Key::Escape => Leaf::LetGo,
            other => return Self::focus_key(other),
        })
    }

    /// Open the star menu at `at`. `close` is the first petal's label ("Close book", "Close notebook").
    pub fn open_menu(&mut self, at: Vec2, title: &str, close: &str) {
        use crate::glyph;
        use crate::radial::RadialNode;
        let nodes = vec![
            RadialNode::leaf(close, CMD_CLOSE).with_glyph(glyph::close),
            RadialNode::leaf("Prior page", CMD_PRIOR).with_glyph(glyph::undo),
            RadialNode::leaf("Next page", CMD_NEXT).with_glyph(glyph::page_turn),
            RadialNode::branch(
                "Size",
                vec![
                    RadialNode::leaf("Larger", CMD_BIGGER).with_glyph(glyph::zoom).with_glyph_state(0),
                    RadialNode::leaf("Smaller", CMD_SMALLER).with_glyph(glyph::zoom).with_glyph_state(1),
                ],
            )
            .with_glyph(glyph::zoom),
            RadialNode::leaf("Copy page", CMD_COPY_PAGE).with_glyph(glyph::copy),
            RadialNode::leaf("Copy all", CMD_COPY_ALL).with_glyph(glyph::copy).with_glyph_state(1),
            RadialNode::leaf("Save .txt", CMD_SAVE).with_glyph(glyph::save),
        ];
        self.menu_request =
            Some(crate::radial::RadialRequest { anchor: at, title: title.to_string(), nodes, target: self.menu.clone() });
    }

    /// Petals picked since last frame, as `Leaf`s.
    pub fn take_menu(&mut self) -> Vec<Leaf> {
        let mut out = Vec::new();
        while let Some(cmd) = self.menu.take() {
            out.push(match cmd.as_str() {
                CMD_CLOSE => Leaf::Close,
                CMD_PRIOR => Leaf::Back,
                CMD_NEXT => Leaf::Forward,
                CMD_BIGGER => Leaf::Bigger,
                CMD_SMALLER => Leaf::Smaller,
                CMD_COPY_PAGE => Leaf::CopyPage,
                CMD_COPY_ALL => Leaf::CopyAll,
                CMD_SAVE => Leaf::Save,
                _ => continue,
            });
        }
        out
    }

    /// After pagination: record the page count and, after a print change, land the reader where they were.
    pub fn after_prepare(&self, count: usize) {
        self.count.set(count.max(1));
        if let Some(at) = self.reflow_at.take() {
            let last = self.count.get() - 1;
            let p = ((at * last as f32).round() as usize).min(last);
            self.page.set(if self.two_up.get() { p & !1 } else { p });
        }
    }

    /// Open the shared inline filename prompt to save this book/notebook as a UTF-8 `.txt` file.
    pub fn open_save(&mut self, title: &str) {
        let dir = crate::save_sheet::base_save_dir(self.save_dir.as_deref());
        let name = crate::save_sheet::default_filename(title, "txt", &dir);
        self.save_sheet = Some(crate::save_sheet::SaveSheet::new(
            format!("Save {title} (.txt)"),
            "txt",
            name,
        ));
    }

    /// Route input to the active inline save prompt, if open.
    pub fn handle_save_input(
        &mut self,
        ev: &crate::piece::Event,
        rect: Rect,
        title: &str,
        text: &str,
    ) -> Option<crate::piece::Touch> {
        let sheet = self.save_sheet.as_mut()?;
        match sheet.input(ev, rect) {
            crate::save_sheet::SheetAction::Stay(t) => Some(t),
            crate::save_sheet::SheetAction::Cancel(_) => {
                self.save_sheet = None;
                Some(crate::piece::Touch::CHANGED)
            }
            crate::save_sheet::SheetAction::Commit(raw) => {
                let path = crate::save_sheet::resolve_save_path(
                    &raw,
                    title,
                    "txt",
                    self.save_dir.as_deref(),
                );
                self.save_sheet = None;
                self.stamp = Some(match crate::save_sheet::write_str_with_parents(&path, text) {
                    Ok(()) => {
                        let shown = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("saved");
                        (format!("Saved {shown}"), 3.5)
                    }
                    Err(e) => (format!("Save failed: {e}"), 4.5),
                });
                Some(crate::piece::Touch::CHANGED)
            }
        }
    }

    pub fn draw_save(&self, c: &mut dyn Canvas, rect: Rect, theme: &crate::piece::Theme) {
        if let Some(sheet) = &self.save_sheet {
            sheet.draw(c, rect, theme);
        }
    }

    /// Copy `text` to the desk's clipboard (falling back to a temp file) and show `label` in the title strip.
    pub fn start_copy(&mut self, text: String, label: &'static str) {
        if text.trim().is_empty() {
            self.stamp = Some(("Nothing to copy".into(), 2.5));
            return;
        }
        self.copy_ticket = Some((crate::clipboard::copy(text), label));
    }

    pub fn step(&mut self, dt: f32) {
        Flip::step(&mut self.flip, dt);
        if let Some(sheet) = &mut self.save_sheet {
            sheet.step(dt);
        }
        if let Some((ticket, label)) = &self.copy_ticket {
            if let Some(outcome) = ticket.outcome() {
                self.stamp = Some(match outcome {
                    crate::clipboard::Copied::Clipboard => (format!("Copied {label}"), 3.0),
                    crate::clipboard::Copied::File(_) => ("Saved copy to file".into(), 4.5),
                    crate::clipboard::Copied::Failed(e) => (format!("Copy failed: {e}"), 5.0),
                });
                self.copy_ticket = None;
            }
        }
        if let Some((_, ttl)) = &mut self.stamp {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.stamp = None;
            }
        }
    }

    pub fn next_frame_in(&self) -> f32 {
        let mut due = if self.flip.is_some() { FLIP_FRAME } else { f32::INFINITY };
        if self.copy_ticket.is_some() {
            due = 0.0;
        }
        if self.save_sheet.is_some() {
            due = due.min(0.5);
        }
        if let Some((_, ttl)) = &self.stamp {
            due = due.min(ttl.clamp(0.05, 0.5));
        }
        due
    }
}

/// The paged pieces' star: a dark star in a yellow disc, meaning "this card has a menu".
pub(crate) fn menu_star(c: &mut dyn Canvas, at: Vec2, ink: [f32; 4]) {
    c.fill_circle(at, 10.0, ink);
    c.fill_circle(at, 9.0, [0.98, 0.80, 0.10, 1.0]);
    crate::widgets::gauge::draw_star(c, at, 5.5, [0.10, 0.10, 0.12, 1.0]);
}

/// A piece's header row: the title (Large, left at `title_at`) and a readout (Small mono, ending at `right_x`).
///
/// Roadmap: one line when both fit. Otherwise a readout with a space ("59 PSI", "0 pts") stacks its number over the
/// rest, halving its width (the corner under a header is usually free: a round face, a plot's margin). If the title
/// still meets the wider of the readout's lines, the title is cut short with "…": the readout is the live value, the
/// title can be read in full elsewhere (spoken, the star menu's banner).
pub(crate) fn header_row(
    c: &mut dyn Canvas,
    title: &str,
    title_at: Vec2,
    title_col: [f32; 4],
    readout: &str,
    right_x: f32,
    readout_col: [f32; 4],
) {
    use crate::text_size::{fit_width, TEXT_LARGE, TEXT_SMALL};
    let gap = 10.0;
    let y = title_at.y;
    let title_w = c.measure_text(FontRole::Ui, title, TEXT_LARGE).x;
    let one_w = c.measure_text(FontRole::Mono, readout, TEXT_SMALL).x;
    let readout_w = if readout.is_empty() {
        0.0
    } else if title_at.x + title_w + gap + one_w <= right_x {
        c.text(FontRole::Mono, readout, Vec2::new(right_x, y), TEXT_SMALL, readout_col, Align::Right);
        one_w
    } else if let Some((first, rest)) = readout.trim().split_once(' ') {
        let line = c.measure_text(FontRole::Mono, "0", TEXT_SMALL).y;
        let rest = rest.trim_start();
        c.text(FontRole::Mono, first, Vec2::new(right_x, y), TEXT_SMALL, readout_col, Align::Right);
        c.text(FontRole::Mono, rest, Vec2::new(right_x, y + line), TEXT_SMALL, readout_col, Align::Right);
        c.measure_text(FontRole::Mono, first, TEXT_SMALL).x.max(c.measure_text(FontRole::Mono, rest, TEXT_SMALL).x)
    } else {
        c.text(FontRole::Mono, readout, Vec2::new(right_x, y), TEXT_SMALL, readout_col, Align::Right);
        one_w
    };
    let room = right_x - if readout_w > 0.0 { readout_w + gap } else { 0.0 } - title_at.x;
    let shown = fit_width(c, FontRole::Ui, title, TEXT_LARGE, room);
    c.text(FontRole::Ui, &shown, title_at, TEXT_LARGE, title_col, Align::Left);
}
