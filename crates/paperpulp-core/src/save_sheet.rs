//! Reusable inline paper filename prompt (`SaveSheet`), timestamped file naming,
//! PNG/text writing helpers, and brief confirmation stamps shared across `RotaryChart`,
//! `Oscilloscope`, `XyPlotter`, `Sparkline`, `Book`, and `Notebook`.

use std::path::{Path as FsPath, PathBuf};

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::piece::{Event, Key, Theme, Touch};
use crate::testkit::Framebuffer;
use crate::text::{Align, FontRole};
use crate::text_size::{TEXT_NORMAL, TEXT_SMALL};

/// Outcome of handling one `Event` on an open `SaveSheet`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SheetAction {
    /// Prompt remains open; return this `Touch` from `Piece::input`.
    Stay(Touch),
    /// User pressed Enter or clicked Save with this raw filename text.
    Commit(String),
    /// User pressed Escape, clicked Cancel, or clicked outside the card.
    Cancel(Touch),
}

/// Geometry of the inline Save sheet inside a piece's card rect.
#[derive(Copy, Clone, Debug)]
pub struct SheetGeom {
    pub panel: Rect,
    pub input: Rect,
    pub clear: Rect,
    pub save_btn: Rect,
    pub cancel_btn: Rect,
}

pub fn sheet_geom(rect: Rect) -> SheetGeom {
    let pad = 7.0;
    let top = 24.0_f32.min(rect.h * 0.25);
    let panel = Rect::new(
        rect.x + pad,
        rect.y + top,
        (rect.w - pad * 2.0).max(12.0),
        (rect.h - top - pad).max(12.0),
    );
    let inner_x = panel.x + 8.0;
    let inner_w = (panel.w - 16.0).max(8.0);
    let input_h = (panel.h * 0.28).clamp(20.0, 28.0);
    let input_y = (panel.y + 24.0).min(panel.bottom() - input_h - 28.0).max(panel.y + 4.0);
    let input = Rect::new(inner_x, input_y, inner_w, input_h);
    let clear_w = (input_h - 4.0).clamp(14.0, 20.0);
    let clear = Rect::new(input.right() - clear_w - 2.0, input.y + 2.0, clear_w, (input.h - 4.0).max(6.0));
    let btn_h = (panel.h * 0.26).clamp(18.0, 26.0);
    let btn_y = (panel.bottom() - btn_h - 8.0).max(input.bottom() + 4.0);
    let gap = 6.0;
    let btn_w = ((inner_w - gap) * 0.5).max(16.0);
    let save_btn = Rect::new(inner_x, btn_y, btn_w, btn_h);
    let cancel_btn = Rect::new(inner_x + btn_w + gap, btn_y, btn_w, btn_h);
    SheetGeom { panel, input, clear, save_btn, cancel_btn }
}

/// Inline paper filename prompt that renders cleanly inside any card rect.
pub struct SaveSheet {
    pub heading: String,
    pub ext: &'static str,
    pub filename: String,
    pub cursor: usize,
    pub caret_clock: f32,
}

impl SaveSheet {
    pub fn new(heading: impl Into<String>, ext: &'static str, filename: String) -> Self {
        let cursor = filename.chars().count();
        Self { heading: heading.into(), ext, filename, cursor, caret_clock: 0.0 }
    }

    pub fn byte_index(&self, char_idx: usize) -> usize {
        self.filename
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.filename.len())
    }

    pub fn insert_char(&mut self, ch: char) {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\') {
            return;
        }
        let b = self.byte_index(self.cursor);
        self.filename.insert(b, ch);
        self.cursor += 1;
        self.caret_clock = 0.0;
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.byte_index(self.cursor);
        let start = self.byte_index(self.cursor - 1);
        self.filename.replace_range(start..end, "");
        self.cursor -= 1;
        self.caret_clock = 0.0;
    }

    pub fn delete(&mut self) {
        let len = self.filename.chars().count();
        if self.cursor >= len {
            return;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.filename.replace_range(start..end, "");
        self.caret_clock = 0.0;
    }

    pub fn clear(&mut self) {
        self.filename.clear();
        self.cursor = 0;
        self.caret_clock = 0.0;
    }

    pub fn step(&mut self, dt: f32) {
        self.caret_clock += dt;
    }

    pub fn input(&mut self, ev: &Event, rect: Rect) -> SheetAction {
        match *ev {
            Event::PointerDown(q) => {
                if !rect.contains(q) {
                    return SheetAction::Cancel(Touch::NONE);
                }
                let g = sheet_geom(rect);
                if g.save_btn.contains(q) {
                    return SheetAction::Commit(self.filename.clone());
                }
                if g.cancel_btn.contains(q) {
                    return SheetAction::Cancel(Touch::CHANGED);
                }
                if g.clear.contains(q) {
                    self.clear();
                    return SheetAction::Stay(Touch::CHANGED);
                }
                SheetAction::Stay(Touch::CONSUMED)
            }
            Event::Key(key) => match key {
                Key::Enter => SheetAction::Commit(self.filename.clone()),
                Key::Escape => SheetAction::Cancel(Touch::CHANGED),
                Key::Backspace => {
                    self.backspace();
                    SheetAction::Stay(Touch::CHANGED)
                }
                Key::Delete => {
                    self.delete();
                    SheetAction::Stay(Touch::CHANGED)
                }
                Key::Left => {
                    self.cursor = self.cursor.saturating_sub(1);
                    self.caret_clock = 0.0;
                    SheetAction::Stay(Touch::CHANGED)
                }
                Key::Right => {
                    let len = self.filename.chars().count();
                    self.cursor = (self.cursor + 1).min(len);
                    self.caret_clock = 0.0;
                    SheetAction::Stay(Touch::CHANGED)
                }
                Key::Home => {
                    self.cursor = 0;
                    self.caret_clock = 0.0;
                    SheetAction::Stay(Touch::CHANGED)
                }
                Key::End => {
                    self.cursor = self.filename.chars().count();
                    self.caret_clock = 0.0;
                    SheetAction::Stay(Touch::CHANGED)
                }
                Key::Space => {
                    self.insert_char(' ');
                    SheetAction::Stay(Touch::CHANGED)
                }
                Key::Char(ch) => {
                    self.insert_char(ch);
                    SheetAction::Stay(Touch::CHANGED)
                }
                _ => SheetAction::Stay(Touch::CONSUMED),
            },
            _ => SheetAction::Stay(Touch::NONE),
        }
    }

    pub fn draw(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme) {
        let g = sheet_geom(rect);
        let panel_bg = [theme.pocket[0], theme.pocket[1], theme.pocket[2], 0.96];
        c.fill_rounded_rect(g.panel, 6.0, panel_bg);
        c.stroke_rounded_rect(g.panel, 6.0, 1.4, theme.accent);
        if g.panel.h < 28.0 || g.panel.w < 40.0 {
            return;
        }
        c.push_clip(g.panel);
        c.text(
            FontRole::Ui,
            &self.heading,
            Vec2::new(g.panel.x + 8.0, g.panel.y + 13.0),
            TEXT_NORMAL,
            theme.brass,
            Align::Left,
        );

        c.fill_rounded_rect(g.input, 4.0, theme.desk);
        c.stroke_rounded_rect(g.input, 4.0, 1.3, theme.accent);

        let text_area = Rect::new(
            g.input.x + 5.0,
            g.input.y,
            (g.clear.x - g.input.x - 8.0).max(4.0),
            g.input.h,
        );
        let font_size = TEXT_NORMAL;
        let prefix_end = self.byte_index(self.cursor);
        let caret_raw_x = c.measure_text(FontRole::Mono, &self.filename[..prefix_end], font_size).x;
        let scroll_x = (caret_raw_x - (text_area.w - 3.0).max(0.0)).max(0.0);
        c.push_clip(text_area);
        if self.filename.is_empty() {
            c.text(
                FontRole::Mono,
                "filename...",
                Vec2::new(text_area.x, text_area.center().y),
                font_size,
                theme.ink_muted,
                Align::Left,
            );
        } else {
            c.text(
                FontRole::Mono,
                &self.filename,
                Vec2::new(text_area.x - scroll_x, text_area.center().y),
                font_size,
                theme.ink,
                Align::Left,
            );
        }
        if (self.caret_clock * 2.0) as u32 % 2 == 0 {
            let cx = (text_area.x + caret_raw_x - scroll_x).clamp(text_area.x, text_area.right() - 1.0);
            c.stroke_line(
                Vec2::new(cx, g.input.y + 4.0),
                Vec2::new(cx, g.input.bottom() - 4.0),
                1.5,
                theme.accent,
            );
        }
        c.pop_clip();

        c.fill_rounded_rect(g.clear, 3.0, theme.spine);
        let cc = g.clear.center();
        let cr = 3.2;
        c.stroke_line(Vec2::new(cc.x - cr, cc.y - cr), Vec2::new(cc.x + cr, cc.y + cr), 1.2, theme.ink_muted);
        c.stroke_line(Vec2::new(cc.x + cr, cc.y - cr), Vec2::new(cc.x - cr, cc.y + cr), 1.2, theme.ink_muted);

        if g.cancel_btn.y - g.input.bottom() >= 18.0 {
            c.text(
                FontRole::Ui,
                "Enter to save · Esc to cancel",
                Vec2::new(g.panel.center().x, (g.input.bottom() + g.save_btn.y) * 0.5),
                TEXT_SMALL,
                theme.ink_muted,
                Align::Center,
            );
        }

        c.fill_rounded_rect(g.save_btn, 4.0, theme.accent);
        c.text(FontRole::Ui, "Save", g.save_btn.center(), TEXT_NORMAL, theme.desk, Align::Center);

        c.fill_rounded_rect(g.cancel_btn, 4.0, theme.spine);
        c.stroke_rounded_rect(g.cancel_btn, 4.0, 1.0, theme.rim);
        c.text(FontRole::Ui, "Cancel", g.cancel_btn.center(), TEXT_NORMAL, theme.ink, Align::Center);
        c.pop_clip();
    }
}

/// Sanitize a piece title into a filesystem-safe stem.
pub fn file_safe(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if s.trim_matches('_').is_empty() {
        "paperpulp".into()
    } else {
        s
    }
}

/// UTC calendar timestamp `YYYY-MM-DD-HHMMSS` (no timezone database required).
pub fn utc_stamp(t: std::time::SystemTime) -> String {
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

pub fn base_save_dir(save_dir: Option<&FsPath>) -> PathBuf {
    save_dir
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Pick a collision-free timestamped filename inside `dir`.
pub fn default_filename(title: &str, ext: &str, dir: &FsPath) -> String {
    let stem = format!("{}-{}", file_safe(title), utc_stamp(std::time::SystemTime::now()));
    (1..1000)
        .map(|k| if k == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{k}.{ext}") })
        .find(|name| !dir.join(name).exists())
        .unwrap_or_else(|| format!("{stem}.{ext}"))
}

/// Sanitize raw user input into a single safe filename confined to `save_dir`.
///
/// Strips any directory prefixes (`/`, `\`), rejects `.` / `..`, control characters,
/// and reserved filesystem characters so inline save prompts can never escape `save_dir`.
fn sanitize_single_filename(raw: &str) -> Option<String> {
    let leaf = raw
        .trim()
        .rsplit(|c| c == '/' || c == '\\')
        .find(|seg| !seg.trim().is_empty())?;
    let mut clean: String = leaf
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\')
        })
        .take(120)
        .collect();
    clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

/// Resolve user-typed filename strictly inside `save_dir`, appending `.ext` if no extension was typed.
pub fn resolve_save_path(raw: &str, title: &str, ext: &str, save_dir: Option<&FsPath>) -> PathBuf {
    let dir = base_save_dir(save_dir);
    let name = match sanitize_single_filename(raw) {
        None => default_filename(title, ext, &dir),
        Some(safe) => {
            if FsPath::new(&safe).extension().is_none() {
                format!("{safe}.{ext}")
            } else {
                safe
            }
        }
    };
    dir.join(name)
}

/// Ensure parent directories exist and write UTF-8 text to `path`, refusing symlinks.
pub fn write_str_with_parents(path: &FsPath, text: &str) -> std::io::Result<()> {
    crate::prefs::reject_if_symlink(path)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            crate::prefs::reject_if_symlink(parent)?;
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, text)
}

/// Save a rasterized `Framebuffer` as PNG (or binary PPM if compiled without PNG support), refusing symlinks.
pub fn save_framebuffer_png(fb: &Framebuffer, path: &FsPath) -> std::io::Result<()> {
    crate::prefs::reject_if_symlink(path)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            crate::prefs::reject_if_symlink(parent)?;
            std::fs::create_dir_all(parent)?;
        }
    }
    #[cfg(any(test, feature = "testkit-png", feature = "save-png", feature = "bitmap-emoji"))]
    {
        fb.save_png(path)
    }
    #[cfg(not(any(test, feature = "testkit-png", feature = "save-png", feature = "bitmap-emoji")))]
    {
        let mut ppm = format!("P6\n{} {}\n255\n", fb.width, fb.height).into_bytes();
        for px in fb.pixels.chunks_exact(4) {
            ppm.extend_from_slice(&px[..3]);
        }
        std::fs::write(path, ppm)
    }
}

/// Draw a brief paper confirmation stamp banner at the bottom of a card.
pub fn draw_stamp(c: &mut dyn Canvas, rect: Rect, theme: &Theme, msg: &str) {
    let h = 18.0;
    let r = Rect::new(rect.x + 8.0, rect.bottom() - h - 5.0, (rect.w - 16.0).max(12.0), h);
    c.fill_rounded_rect(r, 4.0, theme.pocket);
    c.stroke_rounded_rect(r, 4.0, 1.0, theme.brass);
    c.push_clip(r.inset(4.0, 0.0));
    c.text(FontRole::Mono, msg, r.center(), TEXT_SMALL, theme.ink, Align::Center);
    c.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_save_path_confines_traversal_and_absolute_paths_to_save_dir() {
        let dir = std::env::temp_dir().join(format!("paperpulp-ss-sec-{}", std::process::id()));
        for attack in [
            "../../.bashrc",
            "/etc/passwd",
            "../../../tmp/evil.txt",
            "..\\..\\Windows\\System32\\evil.dll",
            "...",
            "/",
        ] {
            let resolved = resolve_save_path(attack, "Notes", "txt", Some(&dir));
            assert_eq!(
                resolved.parent(),
                Some(dir.as_path()),
                "attack `{attack}` escaped save_dir into {:?}",
                resolved
            );
            assert!(
                !resolved.to_string_lossy().contains(".."),
                "resolved path must not contain parent traversal: {:?}",
                resolved
            );
        }
    }

    #[test]
    fn save_sheet_insert_char_rejects_path_separators() {
        let mut sheet = SaveSheet::new("Save", "txt", String::new());
        for ch in ['.', '.', '/', 'a', '\\', 'b', '\0', 'c'] {
            sheet.insert_char(ch);
        }
        assert_eq!(sheet.filename, "..abc");
    }

    #[cfg(unix)]
    #[test]
    fn write_str_with_parents_refuses_symlink_overwrite() {
        let dir = std::env::temp_dir().join(format!("paperpulp-ss-sym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "KEEP_ME").unwrap();
        let link = dir.join("export.txt");
        std::os::unix::fs::symlink(&victim, &link).unwrap();

        let err = write_str_with_parents(&link, "OVERWRITTEN").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "KEEP_ME");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
