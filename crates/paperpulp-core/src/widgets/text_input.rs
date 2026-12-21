//! Vector text input widget with two submit modes (`Live` and `OnEnter`),
//! optional word-wrapping (`with_wrapped(true)` / `TextInput::tartan_note`),
//! and square-ruled or bias-tilted PaperPulp tartan paper backgrounds.

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::Impulse;
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::plaid::Plaid;
use crate::text::{Align, FontRole};
use crate::var::{TextVar, Var};
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum InputMode {
    /// Echoes keystrokes live above the input line as the user types.
    Live,
    /// Waits until Enter is pressed, then displays the submitted text & signals `take_submitted()`.
    OnEnter,
}

pub struct TextInput {
    pub title: String,
    pub placeholder: String,
    pub mode: InputMode,
    pub text: TextVar,
    pub color: Option<Var<[f32; 3]>>,
    /// Optional custom plaid weave; when `None` and `plaid_enabled` is true, renders either
    /// a square ruled-notebook tartan (when `wrapped`) or subtle bias paper plaid.
    pub plaid: Option<Plaid>,
    pub plaid_enabled: bool,
    /// Show "LIVE" / "ENTER" in the corner (how the text reaches the app). Default on.
    pub mode_tag: bool,
    /// When `true`, wraps both the note readout and the input field cleanly within the frame
    /// and squares the tartan grid directly to the text line height!
    pub wrapped: bool,
    cursor: usize, // char index
    blink: f32,
    submit_flash: Impulse,
}

impl TextInput {
    /// Key-by-key live text input: echoes keystrokes above the input box on the exact frame typed.
    pub fn live(title: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self::with_mode(title, placeholder, InputMode::Live, TextVar::default())
    }

    /// Hit-Enter text input: waits until Enter, then displays the submitted input & fills `take_submitted()`.
    pub fn on_enter(title: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self::with_mode(title, placeholder, InputMode::OnEnter, TextVar::default())
    }

    /// Wrapped, square-ruled Tartan Note card (`InputMode::OnEnter` + word wrap + grid-aligned plaid).
    pub fn tartan_note(title: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self::on_enter(title, placeholder).with_wrapped(true)
    }

    pub fn with_mode(
        title: impl Into<String>,
        placeholder: impl Into<String>,
        mode: InputMode,
        text: TextVar,
    ) -> Self {
        let len = text.get().chars().count();
        Self {
            title: title.into(),
            placeholder: placeholder.into(),
            mode,
            text,
            color: None,
            plaid: None,
            plaid_enabled: true,
            mode_tag: true,
            wrapped: false,
            cursor: len,
            blink: 0.0,
            submit_flash: Impulse::new(6.0),
        }
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }

    /// Enable or disable word-wrapping + square tartan notebook ruling aligned to text rows.
    pub fn with_wrapped(mut self, wrapped: bool) -> Self {
        self.wrapped = wrapped;
        self
    }

    /// Override the default plaid with a custom `Plaid` weave.
    pub fn with_plaid(mut self, plaid: Plaid) -> Self {
        self.plaid = Some(plaid);
        self.plaid_enabled = true;
        self
    }

    /// Disable the plaid background (plain flat paper).
    /// Hide the "LIVE" / "ENTER" corner tag: it's for developers, and an app's users rarely need it.
    pub fn with_mode_tag(mut self, show: bool) -> Self {
        self.mode_tag = show;
        self
    }

    pub fn without_plaid(mut self) -> Self {
        self.plaid = None;
        self.plaid_enabled = false;
        self
    }

    pub fn with_initial(mut self, initial: impl Into<String>) -> Self {
        let s = initial.into();
        self.cursor = s.chars().count();
        self.text.set(s);
        self
    }

    pub fn var(&self) -> TextVar {
        self.text.clone()
    }

    fn char_to_byte(s: &str, char_idx: usize) -> usize {
        s.char_indices().nth(char_idx).map(|(b, _)| b).unwrap_or(s.len())
    }

    fn insert_char(&mut self, ch: char) {
        let mut s = self.text.get();
        let len = s.chars().count();
        let pos = self.cursor.min(len);
        let b = Self::char_to_byte(&s, pos);
        s.insert(b, ch);
        self.text.set(s);
        self.cursor = pos + 1;
        self.blink = 0.0;
    }

    fn backspace(&mut self) -> bool {
        let mut s = self.text.get();
        let len = s.chars().count();
        let pos = self.cursor.min(len);
        if pos == 0 {
            return false;
        }
        let b0 = Self::char_to_byte(&s, pos - 1);
        let b1 = Self::char_to_byte(&s, pos);
        s.replace_range(b0..b1, "");
        self.text.set(s);
        self.cursor = pos - 1;
        self.blink = 0.0;
        true
    }

    fn delete_forward(&mut self) -> bool {
        let mut s = self.text.get();
        let len = s.chars().count();
        let pos = self.cursor.min(len);
        if pos >= len {
            return false;
        }
        let b0 = Self::char_to_byte(&s, pos);
        let b1 = Self::char_to_byte(&s, pos + 1);
        s.replace_range(b0..b1, "");
        self.text.set(s);
        self.blink = 0.0;
        true
    }

    /// Wrap `text` cleanly inside `max_w` (preferring word boundaries, falling back to character breaks).
    /// Returns `(start_char_idx, end_char_idx, line_string)` for each visual row.
    pub fn wrap_lines(
        c: &mut dyn Canvas,
        role: FontRole,
        text: &str,
        font_size: f32,
        max_w: f32,
    ) -> Vec<(usize, usize, String)> {
        let max_w = max_w.max(24.0);
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return vec![(0, 0, String::new())];
        }
        let mut lines = Vec::new();
        let mut line_start = 0usize;
        while line_start < chars.len() {
            let mut end = line_start;
            let mut last_space: Option<usize> = None;
            let mut cur = String::new();
            while end < chars.len() {
                let ch = chars[end];
                if ch == '\n' {
                    lines.push((line_start, end, cur));
                    line_start = end + 1;
                    break;
                }
                cur.push(ch);
                let w = c.measure_text(role, &cur, font_size).x;
                if w > max_w && end > line_start {
                    if let Some(sp) = last_space.filter(|&sp| sp > line_start) {
                        let line_s: String = chars[line_start..sp].iter().collect();
                        lines.push((line_start, sp, line_s));
                        line_start = sp + 1;
                    } else {
                        cur.pop();
                        lines.push((line_start, end, cur));
                        line_start = end;
                    }
                    break;
                }
                if ch.is_whitespace() {
                    last_space = Some(end);
                }
                end += 1;
                if end == chars.len() {
                    lines.push((line_start, end, cur));
                    line_start = end;
                    break;
                }
            }
        }
        if lines.is_empty() {
            lines.push((0, 0, String::new()));
        }
        lines
    }

    fn draw_wrapped_notebook(
        &self,
        c: &mut dyn Canvas,
        rect: Rect,
        fold: Fold,
        theme: &Theme,
        focused: bool,
        live_val: &str,
        accent: [f32; 4],
    ) {
        let rad = if fold == Fold::Open { theme.radius } else { 7.0 };
        let font_size: f32 = TEXT_NORMAL;
        let line_h = (font_size * 1.75).max(20.0);
        let pad_x = 12.0;
        let header_bottom = rect.y + 30.0;
        let first_rule_y = header_bottom + line_h;
        let margin_x = rect.x + pad_x - 3.0;

        c.fill_rounded_rect(rect, rad, theme.sheet);
        if self.plaid_enabled {
            let accent_rgb = [accent[0], accent[1], accent[2]];
            let weave = self.plaid.clone().unwrap_or_else(|| {
                Plaid::ruled_notebook(accent_rgb, theme, line_h, Vec2::new(margin_x, first_rule_y))
            });
            let rule_col = [theme.rim[0], theme.rim[1], theme.rim[2], 0.55];
            let margin_col = [accent[0], accent[1], accent[2], 0.42];
            weave.draw_ruled_notebook_overlay(
                c,
                rect.inset(1.0, 1.0),
                first_rule_y,
                line_h,
                margin_x,
                rule_col,
                margin_col,
            );
        }
        c.stroke_rounded_rect(
            rect,
            rad,
            if focused { 1.6 } else { 1.2 },
            if focused { accent } else { theme.rim },
        );

        // Header
        c.text(
            FontRole::Ui,
            &self.title,
            Vec2::new(rect.x + pad_x, rect.y + 15.0),
            TEXT_LARGE,
            theme.ink,
            Align::Left,
        );
        if rect.w >= 140.0 && self.mode_tag {
            let tag = match self.mode {
                InputMode::Live => "LIVE",
                InputMode::OnEnter => "ENTER",
            };
            c.text(
                FontRole::Mono,
                tag,
                Vec2::new(rect.right() - pad_x, rect.y + 15.0),
                TEXT_NORMAL,
                accent,
                Align::Right,
            );
        }

        // Input box aligned cleanly to integer notebook rows at bottom
        let input_rows = if rect.h >= 240.0 { 3 } else { 2 };
        let field_h = (input_rows as f32 * line_h + 10.0).min((rect.h * 0.44).max(line_h + 10.0));
        let field = Rect::new(
            rect.x + 8.0,
            rect.bottom() - field_h - 8.0,
            (rect.w - 16.0).max(16.0),
            field_h,
        );

        // Upper wrapped note area (sits squarely on the ruled grid lines!)
        let note_rect = Rect::new(
            rect.x + pad_x,
            header_bottom,
            (rect.w - pad_x * 2.0).max(16.0),
            (field.y - header_bottom - 6.0).max(line_h),
        );
        let (readout_text, readout_col) = match self.mode {
            InputMode::Live => {
                if live_val.is_empty() {
                    ("(empty)".to_string(), theme.ink_muted)
                } else {
                    (live_val.to_string(), accent)
                }
            }
            InputMode::OnEnter => match self.text.last_submitted() {
                Some(s) if !s.is_empty() => (s, accent),
                Some(_) => ("(empty)".to_string(), theme.ink_muted),
                None => ("(waiting for Enter)".to_string(), theme.ink_muted),
            },
        };
        let note_lines = Self::wrap_lines(c, FontRole::Mono, &readout_text, font_size, note_rect.w);
        c.push_clip(note_rect);
        for (row, (_, _, line)) in note_lines.iter().enumerate() {
            let cy = header_bottom + (row as f32 + 0.5) * line_h;
            if cy - line_h * 0.5 > note_rect.bottom() {
                break;
            }
            c.text(
                FontRole::Mono,
                line,
                Vec2::new(note_rect.x, cy),
                font_size,
                readout_col,
                Align::Left,
            );
        }
        c.pop_clip();

        // Lower recessed wrapped input box (squared tartan rules inside too!)
        let mut field_bg = theme.track;
        field_bg[3] = 0.88;
        if self.submit_flash.level > 0.01 {
            let k = self.submit_flash.level * 0.35;
            for ch in 0..3 {
                field_bg[ch] = field_bg[ch] + (accent[ch] - field_bg[ch]) * k;
            }
        }
        c.fill_rounded_rect(field, 6.0, field_bg);
        if self.plaid_enabled {
            let accent_rgb = [accent[0], accent[1], accent[2]];
            let weave = self.plaid.clone().unwrap_or_else(|| {
                Plaid::ruled_notebook(accent_rgb, theme, line_h, Vec2::new(field.x + 8.0, field.y + 5.0 + line_h))
                    .with_opacity(0.18)
            });
            weave.draw_ruled_notebook_overlay(
                c,
                field.inset(1.0, 1.0),
                field.y + 5.0 + line_h,
                line_h,
                field.x + 8.0,
                [theme.rim[0], theme.rim[1], theme.rim[2], 0.45],
                [accent[0], accent[1], accent[2], 0.35],
            );
        }
        c.stroke_rounded_rect(
            field,
            6.0,
            if focused { 1.5 } else { 1.0 },
            if focused { accent } else { theme.rim },
        );

        let text_clip = field.inset(8.0, 4.0);
        let max_vis_rows = ((text_clip.h / line_h).floor() as usize).max(1);
        c.push_clip(text_clip);
        if live_val.is_empty() {
            let ph_lines =
                Self::wrap_lines(c, FontRole::Ui, &self.placeholder, font_size, text_clip.w);
            for (row, (_, _, line)) in ph_lines.iter().take(max_vis_rows).enumerate() {
                let cy = text_clip.y + (row as f32 + 0.5) * line_h;
                c.text(
                    FontRole::Ui,
                    line,
                    Vec2::new(text_clip.x, cy),
                    font_size,
                    theme.ink_muted,
                    Align::Left,
                );
            }
            if focused && self.blink < 0.55 {
                let cy = text_clip.y + 0.5 * line_h;
                c.stroke_line(
                    Vec2::new(text_clip.x, cy - line_h * 0.36),
                    Vec2::new(text_clip.x, cy + line_h * 0.36),
                    1.8,
                    accent,
                );
            }
        } else {
            let wrapped = Self::wrap_lines(c, FontRole::Mono, live_val, font_size, text_clip.w);
            let cur_pos = self.cursor.min(live_val.chars().count());
            // Locate which wrapped row holds `cur_pos` so we scroll vertically if needed
            let mut caret_row = wrapped.len().saturating_sub(1);
            let mut caret_col_str = String::new();
            for (r, (s_idx, e_idx, line)) in wrapped.iter().enumerate() {
                if cur_pos >= *s_idx && cur_pos <= *e_idx {
                    caret_row = r;
                    caret_col_str = line.chars().take(cur_pos - *s_idx).collect();
                    break;
                }
            }
            let first_row = caret_row.saturating_sub(max_vis_rows.saturating_sub(1));
            for (vis_idx, (_, _, line)) in wrapped
                .iter()
                .skip(first_row)
                .take(max_vis_rows)
                .enumerate()
            {
                let cy = text_clip.y + (vis_idx as f32 + 0.5) * line_h;
                c.text(
                    FontRole::Mono,
                    line,
                    Vec2::new(text_clip.x, cy),
                    font_size,
                    theme.ink,
                    Align::Left,
                );
            }
            if focused && self.blink < 0.55 && caret_row >= first_row {
                let vis_r = caret_row - first_row;
                if vis_r < max_vis_rows {
                    let ox = c.measure_text(FontRole::Mono, &caret_col_str, font_size).x;
                    let cx = (text_clip.x + ox).min(text_clip.right() - 2.0);
                    let cy = text_clip.y + (vis_r as f32 + 0.5) * line_h;
                    c.stroke_line(
                        Vec2::new(cx, cy - line_h * 0.36),
                        Vec2::new(cx, cy + line_h * 0.36),
                        1.8,
                        accent,
                    );
                }
            }
        }
        c.pop_clip();
    }
}

impl Piece for TextInput {
    fn describe(&self) -> crate::describe::Description {
        let text = self.text.get();
        let shown = if text.is_empty() { format!("empty, {}", self.placeholder) } else { text };
        crate::describe::Description::new(crate::describe::Role::TextField, self.title.clone()).value(shown)
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            // Enter engages the field (typing goes to it); Escape inside lets go again.
            Key::Enter => crate::piece::click_center(self, rect, fold),
            _ => Touch::NONE,
        }
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn wants_keyboard(&self) -> bool {
        self.text.is_focused()
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(205.0, 120.0),
            Fold::Compact => Vec2::new(132.0, 64.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        match *ev {
            Event::PointerDown(p) => {
                if rect.contains(p) {
                    if fold == Fold::Spine {
                        self.text.set_focused(true);
                        self.blink = 0.0;
                        return Touch::UNFOLD;
                    }
                    self.text.set_focused(true);
                    self.cursor = self.text.get().chars().count();
                    self.blink = 0.0;
                    return Touch::CONSUMED;
                } else if self.text.is_focused() {
                    self.text.set_focused(false);
                    return Touch::NONE;
                }
                Touch::NONE
            }
            Event::Key(k) if self.text.is_focused() => match k {
                Key::Escape => {
                    self.text.set_focused(false);
                    Touch::CONSUMED
                }
                Key::Enter => {
                    self.text.mark_submitted();
                    self.submit_flash.trigger();
                    self.blink = 0.0;
                    Touch::CHANGED
                }
                Key::Backspace => {
                    let changed = self.backspace();
                    Touch { consumed: true, changed, unfold: false }
                }
                Key::Delete => {
                    let changed = self.delete_forward();
                    Touch { consumed: true, changed, unfold: false }
                }
                Key::Left => {
                    self.cursor = self.cursor.saturating_sub(1);
                    self.blink = 0.0;
                    Touch::CONSUMED
                }
                Key::Right => {
                    let len = self.text.get().chars().count();
                    self.cursor = (self.cursor + 1).min(len);
                    self.blink = 0.0;
                    Touch::CONSUMED
                }
                Key::Home => {
                    self.cursor = 0;
                    self.blink = 0.0;
                    Touch::CONSUMED
                }
                Key::End => {
                    self.cursor = self.text.get().chars().count();
                    self.blink = 0.0;
                    Touch::CONSUMED
                }
                Key::Space => {
                    self.insert_char(' ');
                    Touch::CHANGED
                }
                Key::Char(ch) if !ch.is_control() => {
                    self.insert_char(ch);
                    Touch::CHANGED
                }
                _ => Touch::NONE,
            },
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        if !self.submit_flash.is_settled() {
            return 0.0;
        }
        if self.text.is_focused() {
            // The text cursor blinks on a 1 s cycle: wake for the next on/off edge.
            0.5 - self.blink % 0.5
        } else {
            f32::INFINITY
        }
    }

    fn step(&mut self, dt: f32) {
        if self.text.is_focused() {
            self.blink = (self.blink + dt) % 1.0;
        } else {
            self.blink = 0.0;
        }
        self.submit_flash.step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let focused = self.text.is_focused();
        let live_val = self.text.get();
        let accent = self
            .color
            .as_ref()
            .map(|v| {
                let [r, g, b] = v.get();
                [r, g, b, 1.0]
            })
            .unwrap_or(theme.accent);

        if self.wrapped && matches!(fold, Fold::Open | Fold::Compact) && rect.h >= 92.0 {
            self.draw_wrapped_notebook(c, rect, fold, theme, focused, &live_val, accent);
            return;
        }

        match fold {
            Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                if self.plaid_enabled {
                    let weave = self.plaid.clone().unwrap_or_else(|| {
                        Plaid::subtle_paper([accent[0], accent[1], accent[2]], theme)
                            .with_opacity(0.18)
                    });
                    weave.draw_overlay(c, rect.inset(1.0, 1.0));
                }
                c.stroke_rounded_rect(
                    rect,
                    theme.radius,
                    if focused { 1.6 } else { 1.2 },
                    if focused { accent } else { theme.rim },
                );

                c.text(
                    FontRole::Ui,
                    &self.title,
                    Vec2::new(rect.x + 12.0, rect.y + 15.0),
                    TEXT_LARGE,
                    theme.ink_muted,
                    Align::Left,
                );
                if self.mode_tag {
                    let tag = match self.mode {
                        InputMode::Live => "LIVE",
                        InputMode::OnEnter => "ENTER",
                    };
                    c.text(
                        FontRole::Mono,
                        tag,
                        Vec2::new(rect.right() - 12.0, rect.y + 15.0),
                        TEXT_NORMAL,
                        accent,
                        Align::Right,
                    );
                }

                let readout_rect = Rect::new(rect.x + 12.0, rect.y + 26.0, (rect.w - 24.0).max(1.0), 22.0);
                let (readout_text, readout_col) = match self.mode {
                    InputMode::Live => {
                        if live_val.is_empty() {
                            ("(empty)".to_string(), theme.ink_muted)
                        } else {
                            (live_val.clone(), accent)
                        }
                    }
                    InputMode::OnEnter => match self.text.last_submitted() {
                        Some(s) if !s.is_empty() => (format!("> {s}"), accent),
                        Some(_) => ("> (empty)".to_string(), theme.ink_muted),
                        None => ("(waiting for Enter)".to_string(), theme.ink_muted),
                    },
                };
                c.push_clip(readout_rect);
                c.text(
                    FontRole::Mono,
                    &readout_text,
                    Vec2::new(readout_rect.x, readout_rect.center().y),
                    TEXT_NORMAL,
                    readout_col,
                    Align::Left,
                );
                c.pop_clip();

                let field_h = 30.0_f32.min((rect.h - 54.0).max(20.0));
                let field = Rect::new(
                    rect.x + 10.0,
                    rect.bottom() - field_h - 10.0,
                    (rect.w - 20.0).max(10.0),
                    field_h,
                );
                let mut field_bg = theme.track;
                if self.submit_flash.level > 0.01 {
                    let k = self.submit_flash.level * 0.35;
                    for ch in 0..3 {
                        field_bg[ch] = field_bg[ch] + (accent[ch] - field_bg[ch]) * k;
                    }
                }
                c.fill_rounded_rect(field, 6.0, field_bg);
                if self.plaid_enabled {
                    let weave = self.plaid.clone().unwrap_or_else(|| {
                        Plaid::subtle_paper([accent[0], accent[1], accent[2]], theme)
                    });
                    weave.draw_overlay(c, field.inset(1.0, 1.0));
                }
                c.stroke_rounded_rect(
                    field,
                    6.0,
                    if focused { 1.5 } else { 1.0 },
                    if focused { accent } else { theme.rim },
                );

                let text_clip = field.inset(8.0, 2.0);
                let font_size = TEXT_NORMAL;
                let prefix_chars = self.cursor.min(live_val.chars().count());
                let prefix_byte = Self::char_to_byte(&live_val, prefix_chars);
                let caret_offset_x = c.measure_text(FontRole::Mono, &live_val[..prefix_byte], font_size).x;
                let scroll_x = (caret_offset_x - (text_clip.w - 6.0)).max(0.0);

                c.push_clip(text_clip);
                if live_val.is_empty() {
                    c.text(
                        FontRole::Ui,
                        &self.placeholder,
                        Vec2::new(text_clip.x, text_clip.center().y),
                        TEXT_NORMAL,
                        theme.ink_muted,
                        Align::Left,
                    );
                } else {
                    c.text(
                        FontRole::Mono,
                        &live_val,
                        Vec2::new(text_clip.x - scroll_x, text_clip.center().y),
                        font_size,
                        theme.ink,
                        Align::Left,
                    );
                }
                if focused && self.blink < 0.55 {
                    let cx = text_clip.x + caret_offset_x - scroll_x;
                    c.stroke_line(
                        Vec2::new(cx, text_clip.y + 4.0),
                        Vec2::new(cx, text_clip.bottom() - 4.0),
                        1.8,
                        accent,
                    );
                }
                c.pop_clip();
            }
            Fold::Compact => {
                c.fill_rounded_rect(rect, 7.0, theme.sheet);
                if self.plaid_enabled {
                    let weave = self.plaid.clone().unwrap_or_else(|| {
                        Plaid::subtle_paper([accent[0], accent[1], accent[2]], theme)
                            .with_opacity(0.22)
                    });
                    weave.draw_overlay(c, rect.inset(1.0, 1.0));
                }
                c.stroke_rounded_rect(
                    rect,
                    7.0,
                    if focused { 1.5 } else { 1.0 },
                    if focused { accent } else { theme.rim },
                );
                // Tall enough: keep the field's name above it, and a well to type in (the name is how a user tells
                // two fields apart; a placeholder vanishes once they type).
                let field = if rect.h >= 44.0 {
                    c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 10.0, rect.y + 11.0), TEXT_LARGE, theme.ink_muted, Align::Left);
                    let fh = (rect.h - 28.0).clamp(16.0, 30.0);
                    let well = Rect::new(rect.x + 7.0, rect.bottom() - fh - 6.0, (rect.w - 14.0).max(10.0), fh);
                    c.fill_rounded_rect(well, 5.0, theme.track);
                    well
                } else {
                    rect
                };
                let clip = field.inset(8.0, 2.0);
                c.push_clip(clip);
                if live_val.is_empty() {
                    c.text(FontRole::Ui, &self.placeholder, Vec2::new(clip.x, clip.center().y), TEXT_NORMAL, theme.ink_muted, Align::Left);
                    if focused && self.blink < 0.5 {
                        c.fill_rect(Rect::new(clip.x, clip.center().y - 7.0, 1.5, 14.0), accent);
                    }
                } else {
                    // Scroll so the caret stays in view, as the open field does.
                    let size = TEXT_NORMAL;
                    let upto = Self::char_to_byte(&live_val, self.cursor.min(live_val.chars().count()));
                    let caret_x = c.measure_text(FontRole::Mono, &live_val[..upto], size).x;
                    let scroll = (caret_x - (clip.w - 6.0)).max(0.0);
                    c.text(FontRole::Mono, &live_val, Vec2::new(clip.x - scroll, clip.center().y), size, theme.ink, Align::Left);
                    if focused && self.blink < 0.5 {
                        c.fill_rect(Rect::new(clip.x - scroll + caret_x, clip.center().y - 7.0, 1.5, 14.0), accent);
                    }
                }
                c.pop_clip();
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, if focused { accent } else { theme.rim });
                c.text(FontRole::Mono, "T", rect.center(), TEXT_NORMAL, accent, Align::Center);
            }
            Fold::Pip => {
                c.fill_circle(
                    rect.center(),
                    (rect.min_dim() * 0.42).max(2.5),
                    if focused { accent } else { theme.ink_muted },
                );
            }
        }
    }
}
