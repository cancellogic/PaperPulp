//! `InTray`: drop files on it. The tray on a paper desk where documents land, so nobody has to type a path.
//!
//! Function roadmap
//! ----------------
//! *Taking files.* The host reports a drop (`Desk::drop_files`), and the desk hands it to the tray under the pointer,
//! else the focused one, else the first. Each path is checked: a folder only if `.folders(true)`, a file only if its
//! extension is on the `accept` list (any, if the list is empty), and it has to exist. Good paths land as slips in a
//! shared `ListVar<PathBuf>` (replacing the slip in a single tray, appended without duplicates in a `.multiple` one);
//! anything refused makes the tray shake once and say why for a moment. Nothing is opened or read here: the tray holds
//! paths, the app decides what to do with them.
//!
//! *Showing it's a target.* While files are dragged over the window, every tray glows (a spring, so it eases in and
//! out), whether or not the pointer is over it: on some platforms the pointer position isn't reported mid-drag.
//!
//! *Slips.* One row per path: the file name (long names lose their middle, never their extension) over its folder in
//! small type, and a × that takes the slip out. Rows that don't fit collapse into "+ N more". Delete or Backspace on a
//! focused tray takes out the newest slip. Slip geometry comes from one function used by both drawing and clicks.

use std::path::{Path, PathBuf};

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::{Impulse, Spring};
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::var::ListVar;
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL, TEXT_SMALL};

/// A refusal is said in this colour (the tray's own; the theme has no "no" colour).
const NOPE: [f32; 4] = [0.62, 0.08, 0.05, 1.0];
const ROW_H: f32 = 30.0;
const TITLE_H: f32 = 24.0;

pub struct InTray {
    title: String,
    accept: Vec<String>,
    multiple: bool,
    folders: bool,
    hint: String,
    files: ListVar<PathBuf>,
    hovering: bool,
    glow: Spring,
    landed: Impulse,
    refused: Impulse,
    refusal: String,
}

impl InTray {
    /// A tray for one file of any kind. Narrow it with `accept`, widen it with `multiple` / `folders`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            accept: Vec::new(),
            multiple: false,
            folders: false,
            hint: String::new(),
            files: ListVar::new(),
            hovering: false,
            glow: Spring::snappy(0.0),
            landed: Impulse::new(2.5),
            refused: Impulse::new(0.6),
            refusal: String::new(),
        }
    }

    /// Only these extensions (without the dot, any case): `.accept(&["pdf", "txt"])`.
    pub fn accept(mut self, extensions: &[&str]) -> Self {
        self.accept = extensions.iter().map(|e| e.trim_start_matches('.').to_ascii_lowercase()).collect();
        self
    }

    /// Keep every file dropped (default: a new drop replaces the one slip).
    pub fn multiple(mut self, yes: bool) -> Self {
        self.multiple = yes;
        self
    }

    /// Take folders too (a batch directory, say).
    pub fn folders(mut self, yes: bool) -> Self {
        self.folders = yes;
        self
    }

    /// What the empty tray says (default: "Drop a file here", naming the accepted kinds).
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// The paths in the tray, shared: read it, `take()` it, or `clear()` it from app code.
    pub fn files(&self) -> ListVar<PathBuf> {
        self.files.clone()
    }

    fn hint_text(&self) -> String {
        if !self.hint.is_empty() {
            return self.hint.clone();
        }
        let what = match (self.accept.as_slice(), self.folders) {
            ([], false) => "a file".to_string(),
            ([], true) => "a file or folder".to_string(),
            (exts, folders) => {
                let list = exts.iter().map(|e| e.to_ascii_uppercase()).collect::<Vec<_>>().join(" or ");
                if folders { format!("a {list} or a folder") } else { format!("a {list}") }
            }
        };
        format!("Drop {what} here")
    }

    /// Why `path` can't go in, or `None` if it can.
    fn refuse(&self, path: &Path) -> Option<String> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        if path.is_dir() {
            return (!self.folders).then(|| format!("{name} is a folder"));
        }
        if !path.exists() {
            return Some(format!("{name} isn't there"));
        }
        if self.accept.is_empty() {
            return None;
        }
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        (!self.accept.contains(&ext)).then(|| {
            let list = self.accept.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(" ");
            format!("{name}: only {list}")
        })
    }

    fn body(rect: Rect) -> Rect {
        Rect::new(rect.x + 8.0, rect.y + TITLE_H, (rect.w - 16.0).max(10.0), (rect.h - TITLE_H - 8.0).max(10.0))
    }

    /// Slip rows that fit, and whether a "+ N more" row replaced the last one.
    fn slip_rects(rect: Rect, count: usize) -> (Vec<Rect>, bool) {
        let body = Self::body(rect).inset(5.0, 5.0);
        let fit = ((body.h + 3.0) / (ROW_H + 3.0)).floor().max(1.0) as usize;
        let shown = count.min(fit);
        let more = count > fit;
        let rows = (0..shown).map(|k| Rect::new(body.x, body.y + k as f32 * (ROW_H + 3.0), body.w, ROW_H)).collect();
        (rows, more)
    }

    fn close_rect(slip: Rect) -> Rect {
        Rect::new(slip.right() - 24.0, slip.y, 24.0, slip.h)
    }

    // roadmap: cut characters from the middle of the stem until name + "…" fits, keeping the extension whole.
    fn fit_name(c: &mut dyn Canvas, name: &str, size: f32, width: f32) -> String {
        if c.measure_text(FontRole::Ui, name, size).x <= width {
            return name.to_string();
        }
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => (&name[..i], &name[i..]),
            _ => (name, ""),
        };
        let chars: Vec<char> = stem.chars().collect();
        let mut keep = chars.len();
        while keep > 2 {
            keep -= 1;
            let head: String = chars[..keep.div_ceil(2)].iter().collect();
            let tail: String = chars[chars.len() - keep / 2..].iter().collect();
            let candidate = format!("{head}…{tail}{ext}");
            if c.measure_text(FontRole::Ui, &candidate, size).x <= width {
                return candidate;
            }
        }
        format!("…{ext}")
    }

    fn draw_slip(&self, c: &mut dyn Canvas, slip: Rect, path: &Path, theme: &Theme) {
        c.fill_rounded_rect(Rect::new(slip.x + 1.5, slip.y + 1.5, slip.w, slip.h), 3.0, theme.rim);
        c.fill_rounded_rect(slip, 3.0, theme.sheet);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        let room = (slip.w - 36.0).max(10.0);
        let shown = Self::fit_name(c, &name, TEXT_NORMAL, room);
        c.text(FontRole::Ui, &shown, Vec2::new(slip.x + 8.0, slip.y + 10.0), TEXT_NORMAL, theme.ink, Align::Left);
        let folder = Self::fit_name(c, &folder, TEXT_SMALL, room);
        c.text(FontRole::Mono, &folder, Vec2::new(slip.x + 8.0, slip.y + 22.0), TEXT_SMALL, theme.ink_muted, Align::Left);
        let x = Self::close_rect(slip);
        c.text(FontRole::Ui, "×", x.center(), TEXT_LARGE, theme.ink_muted, Align::Center);
    }
}

impl Piece for InTray {
    fn describe(&self) -> crate::describe::Description {
        let names: Vec<String> = self.files.with(|f| {
            f.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).collect()
        });
        let value = if names.is_empty() { self.hint_text() } else { names.join(", ") };
        crate::describe::Description::new(crate::describe::Role::Group, self.title.clone()).value(value)
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(230.0, 112.0),
            Fold::Compact => Vec2::new(150.0, 48.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn accepts_files(&self) -> bool {
        true
    }

    fn drop_files(&mut self, paths: &[PathBuf], _at: Option<Vec2>, _rect: Rect, fold: Fold) -> Touch {
        let mut good = Vec::new();
        let mut why = None;
        for p in paths {
            match self.refuse(p) {
                None => good.push(p.clone()),
                Some(reason) => why = why.or(Some(reason)),
            }
        }
        if let Some(reason) = why {
            let others = paths.len() - good.len() - 1;
            self.refusal = if others > 0 { format!("{reason} (and {others} more)") } else { reason };
            self.refused.trigger();
        }
        if good.is_empty() {
            return Touch::CONSUMED;
        }
        if self.multiple {
            let mut list = self.files.get();
            for p in good {
                if !list.contains(&p) {
                    list.push(p);
                }
            }
            self.files.set(list);
        } else if let Some(last) = good.pop() {
            self.files.set(vec![last]);
        }
        self.landed.trigger();
        Touch { consumed: true, changed: true, unfold: !matches!(fold, Fold::Open | Fold::Compact) }
    }

    fn files_hovering(&mut self, on: bool) {
        self.hovering = on;
        self.glow.set_target(if on { 1.0 } else { 0.0 });
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        let Event::PointerDown(p) = *ev else { return Touch::NONE };
        if !rect.contains(p) {
            return Touch::NONE;
        }
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return Touch::UNFOLD;
        }
        if fold == Fold::Open {
            let (rows, _) = Self::slip_rects(rect, self.files.len());
            if let Some(k) = rows.iter().position(|r| Self::close_rect(*r).contains(p)) {
                self.files.remove(k);
                return Touch::CHANGED;
            }
        }
        Touch::CONSUMED
    }

    fn key(&mut self, key: Key, _rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Enter | Key::Space if !matches!(fold, Fold::Open | Fold::Compact) => Touch::UNFOLD,
            Key::Delete | Key::Backspace if !self.files.is_empty() => {
                self.files.remove(self.files.len() - 1);
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, dt: f32) {
        self.glow.step(dt);
        self.landed.step(dt);
        self.refused.step(dt);
    }

    fn next_frame_in(&self) -> f32 {
        if self.glow.is_settled() && self.landed.is_settled() && self.refused.is_settled() { f32::INFINITY } else { 0.0 }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let glow = self.glow.value.clamp(0.0, 1.0);
        let lit = |a: f32| [theme.accent[0], theme.accent[1], theme.accent[2], theme.accent[3] * a];
        let count = self.files.len();
        match fold {
            Fold::Pip => {
                let col = if count > 0 { theme.accent } else { theme.ink_muted };
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), col);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, theme.radius * 0.6, theme.spine);
                // A little tray: a shallow open box, with the count of slips in it.
                let tray = Rect::new(rect.x + rect.w * 0.2, rect.center().y - 2.0, rect.w * 0.6, rect.h * 0.28);
                c.stroke_line(Vec2::new(tray.x, tray.y), Vec2::new(tray.x, tray.bottom()), 1.6, theme.ink_muted);
                c.stroke_line(Vec2::new(tray.x, tray.bottom()), Vec2::new(tray.right(), tray.bottom()), 1.6, theme.ink_muted);
                c.stroke_line(Vec2::new(tray.right(), tray.bottom()), Vec2::new(tray.right(), tray.y), 1.6, theme.ink_muted);
                if count > 0 {
                    let n = count.to_string();
                    c.text(FontRole::Mono, &n, Vec2::new(rect.center().x, tray.y - 6.0), TEXT_SMALL, theme.accent, Align::Center);
                }
                if glow > 0.01 {
                    c.stroke_rounded_rect(rect, theme.radius * 0.6, 2.0, lit(glow));
                }
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 12.0, rect.y + 13.0), TEXT_LARGE, theme.accent, Align::Left);
                let body = Self::body(rect);
                c.fill_rounded_rect(body, 4.0, theme.track);
                c.stroke_rounded_rect(body, 4.0, 1.0, theme.rim);
                if fold == Fold::Open {
                    let (rows, more) = Self::slip_rects(rect, count);
                    let shown = if more { rows.len().saturating_sub(1) } else { rows.len() };
                    self.files.with(|files| {
                        for (slip, path) in rows.iter().zip(files.iter()).take(shown) {
                            self.draw_slip(c, *slip, path, theme);
                        }
                    });
                    if more {
                        let r = rows[shown];
                        let label = format!("+ {} more", count - shown);
                        c.text(FontRole::Ui, &label, Vec2::new(r.x + 8.0, r.center().y), TEXT_NORMAL, theme.ink_muted, Align::Left);
                    }
                } else if let Some(first) = self.files.first() {
                    let name = first.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let name = if count > 1 { format!("{name} + {}", count - 1) } else { name };
                    let shown = Self::fit_name(c, &name, 10.5, body.w - 10.0);
                    c.text(FontRole::Ui, &shown, Vec2::new(body.x + 6.0, body.center().y), TEXT_NORMAL, theme.ink, Align::Left);
                }
                if count == 0 {
                    let words = if self.hovering { "Let go to drop".to_string() } else { self.hint_text() };
                    let size = TEXT_NORMAL;
                    let shown = Self::fit_name(c, &words, size, body.w - 10.0);
                    c.text(FontRole::Ui, &shown, body.center(), size, if self.hovering { theme.accent } else { theme.ink_muted }, Align::Center);
                }
                if glow > 0.01 {
                    c.stroke_rounded_rect(body.inset(-1.0, -1.0), 5.0, 1.0 + 2.0 * glow, lit(glow));
                }
                if self.landed.level > 0.0 {
                    c.stroke_rounded_rect(rect.inset(1.5, 1.5), theme.radius, 2.4, lit(self.landed.level));
                }
                if self.refused.level > 0.0 {
                    // One short shake, then the reason fades.
                    let k = self.refused.level;
                    let shake = (k * 40.0).sin() * 4.0 * (k - 0.6).max(0.0) / 0.4;
                    let strip = Rect::new(body.x + shake, body.bottom() - 18.0, body.w, 18.0);
                    c.fill_rounded_rect(strip, 3.0, [theme.sheet[0], theme.sheet[1], theme.sheet[2], k.min(1.0)]);
                    let shown = Self::fit_name(c, &self.refusal, 9.5, strip.w - 8.0);
                    c.text(FontRole::Ui, &shown, Vec2::new(strip.x + 5.0, strip.center().y), TEXT_SMALL, [NOPE[0], NOPE[1], NOPE[2], k.min(1.0)], Align::Left);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::{Desk, LayoutStyle};
    use crate::widgets::Button;

    fn scratch(names: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("paperpulp_tray_{}_{}", std::process::id(), names.join("_").len()));
        let _ = std::fs::create_dir_all(&dir);
        let files = names
            .iter()
            .map(|n| {
                let p = dir.join(n);
                std::fs::write(&p, b"%PDF-1.4 a dry technical paper").unwrap();
                p
            })
            .collect();
        (dir, files)
    }

    fn frames(desk: &mut Desk, vp: Vec2, n: usize) {
        for _ in 0..n {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    #[test]
    fn a_drop_lands_in_the_tray_under_the_pointer_and_wrong_kinds_bounce() {
        let (_dir, f) = scratch(&["paper.pdf", "notes.docx", "Readme.TXT"]);
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let left = InTray::new("Papers").accept(&["pdf", "txt"]);
        let papers = left.files();
        let a = desk.add(left);
        let right = InTray::new("Anything");
        let anything = right.files();
        let _b = desk.add(right);
        let vp = Vec2::new(700.0, 200.0);
        frames(&mut desk, vp, 30);
        let over_a = desk.main.placements()[a].rect.center();
        assert!(desk.drop_files(&f, Some(over_a)));
        assert_eq!(papers.get(), vec![f[2].clone()], "single tray: the last good file wins; .TXT counts as .txt");
        assert!(anything.is_empty(), "the other tray wasn't under the pointer");
        assert_eq!(desk.focus(), Some(a), "the tray that took the drop has the focus");
    }

    #[test]
    fn without_a_position_the_focused_tray_then_the_first_takes_it() {
        let (_dir, f) = scratch(&["one.pdf"]);
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let _btn = desk.add(Button::new("Go"));
        let first = InTray::new("First");
        let first_files = first.files();
        desk.add(first);
        let second = InTray::new("Second");
        let second_files = second.files();
        let s = desk.add(second);
        let vp = Vec2::new(800.0, 200.0);
        frames(&mut desk, vp, 30);
        assert!(desk.drop_files(&f, None));
        assert_eq!(first_files.len(), 1, "nothing focused: the first tray in Tab order");
        desk.set_focus(Some(s));
        assert!(desk.drop_files(&f, None));
        assert_eq!(second_files.len(), 1, "the focused tray");
    }

    #[test]
    fn a_multiple_tray_keeps_each_file_once_and_slips_come_out() {
        let (_dir, f) = scratch(&["a.pdf", "b.pdf"]);
        let mut desk = Desk::new();
        let tray = InTray::new("Batch").accept(&["pdf"]).multiple(true);
        let files = tray.files();
        let id = desk.add(tray);
        let vp = Vec2::new(400.0, 300.0);
        frames(&mut desk, vp, 30);
        desk.drop_files(&f, None);
        desk.drop_files(&f[..1], None);
        assert_eq!(files.len(), 2, "no duplicates");
        frames(&mut desk, vp, 2);
        // The × on the first slip.
        let rect = desk.main.placements()[id].rect;
        let (rows, _) = InTray::slip_rects(rect, 2);
        let x = InTray::close_rect(rows[0]).center();
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(x), Event::PointerUp(x)]);
        assert_eq!(files.get(), vec![f[1].clone()], "the × took the first slip out");
        let _ = desk.frame(vp, 0.016, &[Event::Key(Key::Delete)]);
        assert!(files.is_empty(), "Delete on the focused tray takes the newest out");
    }

    #[test]
    fn folders_only_when_asked_and_the_tray_glows_during_a_drag() {
        let (dir, _) = scratch(&["x.pdf"]);
        let mut desk = Desk::new();
        let tray = InTray::new("Papers");
        let files = tray.files();
        desk.add(tray);
        let vp = Vec2::new(400.0, 300.0);
        frames(&mut desk, vp, 60);
        assert_eq!(desk.next_frame_in(), f32::INFINITY, "a still tray sleeps");
        desk.files_hovering(true);
        frames(&mut desk, vp, 1);
        assert_eq!(desk.next_frame_in(), 0.0, "glowing in");
        desk.drop_files(std::slice::from_ref(&dir), None);
        assert!(files.is_empty(), "a folder bounces off a file tray");
        let mut batch = Desk::new();
        let t = InTray::new("Batch").folders(true);
        let bf = t.files();
        batch.add(t);
        frames(&mut batch, vp, 30);
        batch.drop_files(std::slice::from_ref(&dir), None);
        assert_eq!(bf.get(), vec![dir.clone()]);
    }

    #[test]
    fn render_for_a_look() {
        if std::env::var_os("PAPERPULP_SAVE_RENDERS").is_none() {
            return;
        }
        let (_dir, f) = scratch(&["Attention Is All You Need (a very long title indeed).pdf", "dry.pdf", "drier.pdf", "driest.txt"]);
        let mut desk = Desk::new().with_layout(LayoutStyle::Shelf);
        let one = InTray::new("Paper to read aloud").accept(&["pdf", "txt"]);
        desk.add(one);
        let many = InTray::new("Overnight batch").accept(&["pdf", "txt"]).multiple(true);
        let many_files = many.files();
        desk.add(many);
        let vp = Vec2::new(640.0, 200.0);
        frames(&mut desk, vp, 30);
        many_files.set(f.clone());
        desk.files_hovering(true);
        frames(&mut desk, vp, 30);
        let list = desk.frame(vp, 0.016, &[]);
        let fb = crate::testkit::Framebuffer::rasterize(&list, 1280, 400);
        let _ = fb.save_png(std::env::temp_dir().join("paperpulp_in_tray.png"));
    }
}
