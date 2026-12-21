//! Tinsel-inspired vector T-shirt studio:
//! - Live-editable `"edit_me"` text right inside the chest stripe bar (key-by-key mode)
//! - Subtle rotated-plaid `"edit on enter"` bar near the bottom that updates the chest bar on Enter
//! - Clickable T-shirt colour circles (Body, Collar, Stripe) with tether connectors + top-right
//!   `glyph::folded_map` fold-out button that launches the Plaid Loom colour picker / editor.

use std::f32::consts::TAU;

use lyon::math::point;
use lyon::path::Path;
use lyon::tessellation::FillRule;

use crate::canvas::{Canvas, Vertex};
use crate::drag::lean;
use crate::geom::{nearest, Rect, Vec2};
use crate::glyph::{self, GlyphCtx};
use crate::motion::Impulse;
use crate::oklch::{self, Lch};
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::plaid::{Plaid, Sett};
use crate::text::{Align, FontRole};
use crate::var::{PulseVar, TextVar, Var};
use crate::widgets::wheel::WHEEL_SPIN;
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL, TEXT_SMALL};

const RIM_STEPS: usize = 64;
const PART_NAMES: [&str; 3] = ["Body", "Collar", "Stripe"];

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum ShirtFocus {
    None,
    /// Typing directly onto the blue chest stripe bar (key-by-key live).
    ChestLive,
    /// Typing in the bottom "edit on enter" bar (updates chest bar when Enter is pressed).
    BottomEnter,
}

/// Vector T-shirt specimen with dual live/on-enter text editing, clickable swatch circles,
/// and a `folded_map` fold-out trigger for the Plaid Loom colour picker.
pub struct TShirtPalette {
    pub title: String,
    /// Live shared colours — bind any `Label`, `PolygonGlyph`, or `PlaidLoom` directly!
    pub body: Var<[f32; 3]>,
    pub collar: Var<[f32; 3]>,
    pub stripe: Var<[f32; 3]>,
    /// Which T-shirt swatch is selected (`0` = Body, `1` = Collar, `2` = Stripe).
    pub active_part: Var<usize>,
    /// Live text displayed on the T-shirt chest stripe (starts as `"edit_me"`).
    pub chest_text: TextVar,
    /// Draft text in the bottom `"edit on enter"` bar; pressing Enter copies it into `chest_text`.
    pub enter_text: TextVar,
    /// Live tartan sett index shared with `PlaidLoom` (0..6 = tartans, 6 = Solid).
    pub sett: Var<usize>,
    /// Live plaid weave bias rotation in radians shared with `PlaidLoom`.
    pub angle: Var<f32>,
    /// Fires when the user clicks the `folded_map` fold-out button OR any T-shirt colour circle.
    pub open_loom: PulseVar,
    focus: ShirtFocus,
    cursor: usize,
    blink: f32,
    submit_flash: Impulse,
    loom_flash: Impulse,
    pub inline_wheel: bool,
    hovered_circle: Option<usize>,
    dragging: Option<usize>,
    rim_cache: Vec<Lch>,
}

impl TShirtPalette {
    pub fn new(
        title: impl Into<String>,
        body: Var<[f32; 3]>,
        collar: Var<[f32; 3]>,
        stripe: Var<[f32; 3]>,
    ) -> Self {
        Self {
            title: title.into(),
            body,
            collar,
            stripe,
            active_part: Var::new(0),
            chest_text: TextVar::new("edit_me"),
            enter_text: TextVar::new(""),
            sett: Var::new(0), // starts woven in Royal tartan; cycles through Solid in PlaidLoom
            angle: Var::new(0.34),
            open_loom: PulseVar::new(),
            focus: ShirtFocus::None,
            cursor: 0,
            blink: 0.0,
            submit_flash: Impulse::new(6.5),
            loom_flash: Impulse::new(7.0),
            inline_wheel: false,
            hovered_circle: None,
            dragging: None,
            rim_cache: oklch::rim(RIM_STEPS),
        }
    }

    pub fn with_active_part(mut self, active_part: Var<usize>) -> Self {
        self.active_part = active_part;
        self
    }

    pub fn active_part_var(&self) -> Var<usize> {
        self.active_part.clone()
    }

    pub fn with_sett(mut self, sett: Var<usize>) -> Self {
        self.sett = sett;
        self
    }

    pub fn with_angle(mut self, angle: Var<f32>) -> Self {
        self.angle = angle;
        self
    }

    pub fn sett_var(&self) -> Var<usize> {
        self.sett.clone()
    }

    pub fn angle_var(&self) -> Var<f32> {
        self.angle.clone()
    }

    pub fn open_loom_var(&self) -> PulseVar {
        self.open_loom.clone()
    }

    pub fn chest_text_var(&self) -> TextVar {
        self.chest_text.clone()
    }

    pub fn enter_text_var(&self) -> TextVar {
        self.enter_text.clone()
    }

    fn active_idx(&self) -> usize {
        self.active_part.get().min(2)
    }

    fn var_for(&self, idx: usize) -> &Var<[f32; 3]> {
        match idx {
            0 => &self.body,
            1 => &self.collar,
            _ => &self.stripe,
        }
    }

    fn lch_for(&self, idx: usize) -> Lch {
        Lch::of(self.var_for(idx).get()).into_gamut()
    }

    /// Top-right fold-out button rect (carries `glyph::folded_map` to open the Plaid Loom).
    fn foldout_button_rect(rect: Rect) -> Rect {
        let w = if rect.w >= 230.0 { 72.0 } else { 32.0 };
        Rect::new(rect.right() - w - 8.0, rect.y + 6.0, w, 24.0)
    }

    /// Bottom `"edit on enter"` input bar rect (subtle rotated plaid background).
    fn enter_bar_rect(rect: Rect) -> Rect {
        let h = 28.0_f32.min((rect.h * 0.16).max(22.0));
        Rect::new(
            rect.x + 10.0,
            rect.bottom() - h - 8.0,
            (rect.w - 20.0).max(16.0),
            h,
        )
    }

    /// Stage rect between the top header and the bottom `"edit on enter"` bar.
    fn stage_rect(rect: Rect) -> Rect {
        let top = rect.y + 34.0;
        let bottom = Self::enter_bar_rect(rect).y - 6.0;
        Rect::new(
            rect.x + 10.0,
            top,
            (rect.w - 20.0).max(16.0),
            (bottom - top).max(28.0),
        )
    }

    /// Layout for wide `Open` (>= 350 dp): left = T-shirt, right = inline OKLCH wheel.
    fn split_open_stage(rect: Rect) -> (Rect, Vec2, f32) {
        let stage = Self::stage_rect(rect);
        let (shirt_box, wheel_box) = stage.split_left(stage.w * 0.50, 8.0);
        let wheel_c = wheel_box.center();
        let wheel_r = (wheel_box.min_dim() * 0.42).max(18.0);
        (shirt_box, wheel_c, wheel_r)
    }

    /// Layout for swatch-circle mode (`Compact` or narrow `Open` < 350 dp): left = T-shirt, right = 3 colour circles.
    fn split_swatch_stage(rect: Rect) -> (Rect, [(Vec2, f32); 3]) {
        let stage = Self::stage_rect(rect);
        let (shirt_box, swatch_col) = stage.split_left(stage.w * 0.64, 6.0);
        let step = swatch_col.h / 3.0;
        let r = (step * 0.34).min(swatch_col.w * 0.40).clamp(10.0, 26.0);
        let cx = swatch_col.center().x;
        let circles = [
            (Vec2::new(cx, swatch_col.y + step * 2.5), r), // Body (bottom)
            (Vec2::new(cx, swatch_col.y + step * 0.5), r), // Collar (top)
            (Vec2::new(cx, swatch_col.y + step * 1.5), r), // Stripe (middle)
        ];
        (shirt_box, circles)
    }

    /// Returns `(body_path, collar_path, stripe_rect, [body_dot, collar_dot, stripe_dot])`.
    fn shirt_geometry(box_: Rect) -> (Path, Path, Rect, [Vec2; 3]) {
        let s = (box_.w.min(box_.h) * 0.92).max(32.0);
        let cx = box_.center().x;
        let cy = box_.center().y + s * 0.02;
        let pt = |nx: f32, ny: f32| point(cx + nx * s, cy + ny * s);

        let mut b = Path::builder();
        b.begin(pt(-0.16, -0.44));
        b.quadratic_bezier_to(pt(0.0, -0.32), pt(0.16, -0.44));
        b.line_to(pt(0.32, -0.40));
        b.line_to(pt(0.50, -0.18));
        b.line_to(pt(0.36, -0.02));
        b.line_to(pt(0.28, -0.10));
        b.line_to(pt(0.28, 0.44));
        b.line_to(pt(-0.28, 0.44));
        b.line_to(pt(-0.28, -0.10));
        b.line_to(pt(-0.36, -0.02));
        b.line_to(pt(-0.50, -0.18));
        b.line_to(pt(-0.32, -0.40));
        b.end(true);
        let body_path = b.build();

        let mut cb = Path::builder();
        cb.begin(pt(-0.19, -0.44));
        cb.quadratic_bezier_to(pt(0.0, -0.26), pt(0.19, -0.44));
        cb.line_to(pt(0.15, -0.44));
        cb.quadratic_bezier_to(pt(0.0, -0.33), pt(-0.15, -0.44));
        cb.end(true);
        let collar_path = cb.build();

        // Generous chest stripe so `"edit_me"` sits comfortably inside it
        let stripe_rect = Rect::new(cx - 0.275 * s, cy - 0.06 * s, 0.55 * s, 0.175 * s);
        let dots = [
            Vec2::new(cx + 0.20 * s, cy + 0.28 * s),  // Body dot
            Vec2::new(cx + 0.08 * s, cy - 0.34 * s),  // Collar dot
            Vec2::new(cx + 0.26 * s, cy + 0.025 * s), // Stripe dot
        ];
        (body_path, collar_path, stripe_rect, dots)
    }

    /// Exact convex decomposition of the T-shirt body (`torso`, `left_sleeve`, `right_sleeve`)
    /// plus a crew-neck cutout path so rotated plaids clip razor-clean to sleeves & torso.
    fn shirt_convex_parts(box_: Rect) -> ([Vec2; 6], [Vec2; 5], [Vec2; 5], Path, Vec2, f32) {
        let s = (box_.w.min(box_.h) * 0.92).max(32.0);
        let cx = box_.center().x;
        let cy = box_.center().y + s * 0.02;
        let v = |nx: f32, ny: f32| Vec2::new(cx + nx * s, cy + ny * s);
        let pt = |nx: f32, ny: f32| point(cx + nx * s, cy + ny * s);

        let torso = [
            v(-0.16, -0.44),
            v(0.16, -0.44),
            v(0.28, -0.41),
            v(0.28, 0.44),
            v(-0.28, 0.44),
            v(-0.28, -0.41),
        ];
        let right_sleeve = [
            v(0.28, -0.41),
            v(0.32, -0.40),
            v(0.50, -0.18),
            v(0.36, -0.02),
            v(0.28, -0.10),
        ];
        let left_sleeve = [
            v(-0.28, -0.10),
            v(-0.36, -0.02),
            v(-0.50, -0.18),
            v(-0.32, -0.40),
            v(-0.28, -0.41),
        ];
        let mut nb = Path::builder();
        nb.begin(pt(-0.165, -0.445));
        nb.line_to(pt(0.165, -0.445));
        nb.quadratic_bezier_to(pt(0.0, -0.32), pt(-0.165, -0.445));
        nb.end(true);
        (torso, left_sleeve, right_sleeve, nb.build(), Vec2::new(cx, cy), s)
    }

    fn pin_tips_and_heads(&self, wheel_c: Vec2, wheel_r: f32) -> ([Vec2; 3], Vec<Vec2>) {
        let mut tips = [Vec2::ZERO; 3];
        for (i, slot) in tips.iter_mut().enumerate() {
            let lch = self.lch_for(i);
            let cusp = oklch::cusp(lch.h);
            let frac = (lch.c / cusp.c.max(0.01)).clamp(0.0, 1.0);
            let ang = lch.h + WHEEL_SPIN;
            *slot = Vec2::new(
                wheel_c.x + ang.cos() * frac * wheel_r,
                wheel_c.y + ang.sin() * frac * wheel_r,
            );
        }
        let heads = lean(&tips, &[9.0, 8.0, 8.0], wheel_c, 16.0, 4.0);
        (tips, heads)
    }

    fn apply_wheel_pos(&self, idx: usize, p: Vec2, wheel_c: Vec2, wheel_r: f32) {
        let d = p.sub(wheel_c);
        let dist = d.len().min(wheel_r);
        let ang = d.y.atan2(d.x) - WHEEL_SPIN;
        let hue = ang.rem_euclid(TAU);
        let frac = (dist / wheel_r.max(1.0)).clamp(0.0, 1.0);
        let cur = self.lch_for(idx);
        let cusp = oklch::cusp(hue);
        let max_c = oklch::max_chroma(cur.l, hue).max(cusp.c * 0.4);
        let next = Lch { l: cur.l, c: frac * max_c, h: hue }.into_gamut();
        self.var_for(idx).set(next.rgb());
    }

    fn char_to_byte(s: &str, char_idx: usize) -> usize {
        s.char_indices().nth(char_idx).map(|(b, _)| b).unwrap_or(s.len())
    }

    fn active_text_var(&self) -> Option<&TextVar> {
        match self.focus {
            ShirtFocus::ChestLive => Some(&self.chest_text),
            ShirtFocus::BottomEnter => Some(&self.enter_text),
            ShirtFocus::None => None,
        }
    }

    fn set_focus(&mut self, focus: ShirtFocus) {
        self.focus = focus;
        self.chest_text.set_focused(focus == ShirtFocus::ChestLive);
        self.enter_text.set_focused(focus == ShirtFocus::BottomEnter);
        self.blink = 0.0;
        self.cursor = match focus {
            ShirtFocus::ChestLive => self.chest_text.get().chars().count(),
            ShirtFocus::BottomEnter => self.enter_text.get().chars().count(),
            ShirtFocus::None => 0,
        };
    }

    fn insert_char(&mut self, ch: char) {
        let Some(tv) = self.active_text_var() else { return };
        let mut s = tv.get();
        let len = s.chars().count();
        let pos = self.cursor.min(len);
        let b = Self::char_to_byte(&s, pos);
        s.insert(b, ch);
        tv.set(s);
        self.cursor = pos + 1;
        self.blink = 0.0;
    }

    fn backspace(&mut self) -> bool {
        let Some(tv) = self.active_text_var() else { return false };
        let mut s = tv.get();
        let len = s.chars().count();
        let pos = self.cursor.min(len);
        if pos == 0 {
            return false;
        }
        let b0 = Self::char_to_byte(&s, pos - 1);
        let b1 = Self::char_to_byte(&s, pos);
        s.replace_range(b0..b1, "");
        tv.set(s);
        self.cursor = pos - 1;
        self.blink = 0.0;
        true
    }

    fn delete_forward(&mut self) -> bool {
        let Some(tv) = self.active_text_var() else { return false };
        let mut s = tv.get();
        let len = s.chars().count();
        let pos = self.cursor.min(len);
        if pos >= len {
            return false;
        }
        let b0 = Self::char_to_byte(&s, pos);
        let b1 = Self::char_to_byte(&s, pos + 1);
        s.replace_range(b0..b1, "");
        tv.set(s);
        self.blink = 0.0;
        true
    }

    fn contrasting_ink(rgb: [f32; 3], theme: &Theme) -> [f32; 4] {
        let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        if luma > 0.42 {
            theme.desk
        } else {
            theme.ink
        }
    }

    fn draw_shirt_with_live_text(
        &self,
        c: &mut dyn Canvas,
        shirt_box: Rect,
        theme: &Theme,
    ) -> [Vec2; 3] {
        let body = self.body.get();
        let collar = self.collar.get();
        let stripe = self.stripe.get();
        let body_rgba = [body[0], body[1], body[2], 1.0];
        let collar_rgba = [collar[0], collar[1], collar[2], 1.0];
        let stripe_rgba = [stripe[0], stripe[1], stripe[2], 1.0];

        let (body_path, collar_path, stripe_rect, dots) = Self::shirt_geometry(shirt_box);
        c.fill_path(&body_path, FillRule::NonZero, body_rgba);
        let sett = Sett::from_index(self.sett.get());
        if sett != Sett::Solid {
            let (torso, l_sleeve, r_sleeve, neck_cutout, anchor, s) =
                Self::shirt_convex_parts(shirt_box);
            let weave = Plaid::from_palette(sett, body, collar, stripe)
                .with_angle(self.angle.get())
                .with_period((s * 0.34).max(26.0))
                .with_opacity(0.54);
            weave.draw_in_convex_polygons(c, &[&torso, &l_sleeve, &r_sleeve], anchor);
            // Mask the tiny crew-neck opening cleanly back to card sheet colour
            c.fill_path(&neck_cutout, FillRule::NonZero, theme.sheet);
        }
        c.fill_rect(stripe_rect, stripe_rgba);
        if self.focus == ShirtFocus::ChestLive {
            c.stroke_rounded_rect(stripe_rect, 2.0, 1.6, theme.accent);
        }
        c.fill_path(&collar_path, FillRule::NonZero, collar_rgba);
        c.stroke_path(&body_path, 1.6, theme.ink);
        c.stroke_path(&collar_path, 1.1, theme.desk);

        // Live-editable text right inside the blue chest stripe bar!
        let chest_val = self.chest_text.get();
        let text_ink = Self::contrasting_ink(stripe, theme);
        let font_sz = (stripe_rect.h * 0.64).clamp(10.9, 16.1); // printed on the shirt: sized to its stripe
        let clip = stripe_rect.inset(3.0, 1.0);
        c.push_clip(clip);
        let shown = if chest_val.is_empty() { "edit_me" } else { &chest_val };
        c.text(
            FontRole::Mono,
            shown,
            clip.center(),
            font_sz,
            text_ink,
            Align::Center,
        );
        if self.focus == ShirtFocus::ChestLive && self.blink < 0.55 {
            let full_w = c.measure_text(FontRole::Mono, &chest_val, font_sz).x;
            let prefix_chars = self.cursor.min(chest_val.chars().count());
            let prefix_byte = Self::char_to_byte(&chest_val, prefix_chars);
            let pre_w = c.measure_text(FontRole::Mono, &chest_val[..prefix_byte], font_sz).x;
            let cx = clip.center().x - full_w * 0.5 + pre_w;
            c.stroke_line(
                Vec2::new(cx, clip.y + 3.0),
                Vec2::new(cx, clip.bottom() - 3.0),
                1.6,
                text_ink,
            );
        }
        c.pop_clip();
        dots
    }

    fn draw_enter_bar(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme) {
        let bar = Self::enter_bar_rect(rect);
        let focused = self.focus == ShirtFocus::BottomEnter;
        let accent_rgb = self.stripe.get();
        let accent = [accent_rgb[0], accent_rgb[1], accent_rgb[2], 1.0];

        let mut bg = theme.track;
        if self.submit_flash.level > 0.01 {
            let k = self.submit_flash.level * 0.40;
            for ch in 0..3 {
                bg[ch] = bg[ch] + (accent[ch] - bg[ch]) * k;
            }
        }
        c.fill_rounded_rect(bar, 6.0, bg);
        Plaid::subtle_paper(accent_rgb, theme)
            .with_opacity(0.24)
            .draw_overlay(c, bar.inset(1.0, 1.0));
        c.stroke_rounded_rect(
            bar,
            6.0,
            if focused { 1.5 } else { 1.0 },
            if focused { accent } else { theme.rim },
        );

        let tag_w = if bar.w >= 140.0 { 42.0 } else { 0.0 };
        let clip = Rect::new(
            bar.x + 8.0,
            bar.y + 2.0,
            (bar.w - 16.0 - tag_w).max(8.0),
            (bar.h - 4.0).max(8.0),
        );
        let draft = self.enter_text.get();
        let font_sz = TEXT_NORMAL;
        c.push_clip(clip);
        if draft.is_empty() {
            c.text(
                FontRole::Ui,
                "edit on enter...",
                Vec2::new(clip.x, clip.center().y),
                TEXT_NORMAL,
                theme.ink_muted,
                Align::Left,
            );
        } else {
            c.text(
                FontRole::Mono,
                &draft,
                Vec2::new(clip.x, clip.center().y),
                font_sz,
                theme.ink,
                Align::Left,
            );
        }
        if focused && self.blink < 0.55 {
            let prefix_chars = self.cursor.min(draft.chars().count());
            let prefix_byte = Self::char_to_byte(&draft, prefix_chars);
            let ox = c.measure_text(FontRole::Mono, &draft[..prefix_byte], font_sz).x;
            let cx = (clip.x + ox).min(clip.right() - 2.0);
            c.stroke_line(
                Vec2::new(cx, clip.y + 3.0),
                Vec2::new(cx, clip.bottom() - 3.0),
                1.6,
                accent,
            );
        }
        c.pop_clip();

        if tag_w > 0.0 {
            c.text(
                FontRole::Mono,
                "ENTER",
                Vec2::new(bar.right() - 7.0, bar.center().y),
                TEXT_SMALL,
                accent,
                Align::Right,
            );
        }
    }

    fn draw_foldout_button(&self, c: &mut dyn Canvas, rect: Rect, theme: &Theme) {
        let btn = Self::foldout_button_rect(rect);
        let mut bg = theme.spine;
        if self.loom_flash.level > 0.01 {
            let k = self.loom_flash.level * 0.42;
            for i in 0..3 {
                bg[i] = bg[i] + (theme.brass[i] - bg[i]) * k;
            }
        }
        c.fill_rounded_rect(btn, 5.0, bg);
        c.stroke_rounded_rect(
            btn,
            5.0,
            1.1,
            if self.loom_flash.level > 0.1 { theme.accent } else { theme.brass },
        );

        let g_sz = (btn.h - 4.0).max(14.0);
        let g_rect = if btn.w >= 60.0 {
            Rect::new(btn.x + 4.0, btn.center().y - g_sz * 0.5, g_sz, g_sz)
        } else {
            Rect::new(btn.center().x - g_sz * 0.5, btn.center().y - g_sz * 0.5, g_sz, g_sz)
        };
        let ctx = GlyphCtx {
            rect: g_rect,
            state: 0,
            states: 1,
            smooth: 0.0,
            t: 0.0,
            flash: self.loom_flash.level,
            theme,
            accent: theme.brass,
        };
        glyph::folded_map(c, &ctx);
        if btn.w >= 60.0 {
            c.text(
                FontRole::Ui,
                "Loom",
                Vec2::new(g_rect.right() + 4.0, btn.center().y),
                TEXT_NORMAL,
                theme.ink,
                Align::Left,
            );
        }
    }
}

impl Piece for TShirtPalette {
    fn wordiness(&self) -> f32 {
        0.3 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn wants_keyboard(&self) -> bool {
        self.focus != ShirtFocus::None
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(340.0, 220.0),
            Fold::Compact => Vec2::new(190.0, 160.0),
            Fold::Spine => Vec2::new(32.0, 32.0),
            Fold::Pip => Vec2::new(12.0, 12.0),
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

        let wide_wheel = self.inline_wheel && fold == Fold::Open && rect.w >= 350.0;
        let foldout = Self::foldout_button_rect(rect);
        let enter_bar = Self::enter_bar_rect(rect);

        match *ev {
            Event::PointerDown(p) => {
                if !rect.contains(p) {
                    if self.focus != ShirtFocus::None {
                        self.set_focus(ShirtFocus::None);
                    }
                    return Touch::NONE;
                }

                // 1. Fold-out `folded_map` button launches/toggles the Plaid Loom pocket!
                if foldout.contains(p) {
                    self.set_focus(ShirtFocus::None);
                    self.loom_flash.trigger();
                    self.open_loom.trigger();
                    return Touch::CHANGED;
                }

                // 2. Bottom `"edit on enter"` bar
                if enter_bar.contains(p) {
                    self.set_focus(ShirtFocus::BottomEnter);
                    return Touch::CONSUMED;
                }

                // 3. Stage hit tests: chest stripe ("edit_me") OR colour circles / wheel pins
                if wide_wheel {
                    let (shirt_box, wheel_c, wheel_r) = Self::split_open_stage(rect);
                    let (_, _, stripe_rect, dots) = Self::shirt_geometry(shirt_box);
                    if stripe_rect.contains(p) {
                        self.set_focus(ShirtFocus::ChestLive);
                        return Touch::CONSUMED;
                    }
                    let (_, heads) = self.pin_tips_and_heads(wheel_c, wheel_r);
                    if let Some(idx) = nearest(p, &heads, Some(self.active_idx()), 22.0, 6.0) {
                        self.set_focus(ShirtFocus::None);
                        self.active_part.set(idx);
                        self.dragging = Some(idx);
                        self.apply_wheel_pos(idx, p, wheel_c, wheel_r);
                        return Touch::CHANGED;
                    }
                    if p.dist(wheel_c) <= wheel_r + 10.0 {
                        self.set_focus(ShirtFocus::None);
                        let idx = self.active_idx();
                        self.dragging = Some(idx);
                        self.apply_wheel_pos(idx, p, wheel_c, wheel_r);
                        return Touch::CHANGED;
                    }
                    if let Some(idx) = nearest(p, &dots, Some(self.active_idx()), 22.0, 6.0) {
                        self.set_focus(ShirtFocus::None);
                        self.active_part.set(idx);
                        self.loom_flash.trigger();
                        self.open_loom.trigger();
                        return Touch::CHANGED;
                    }
                } else {
                    let (shirt_box, circles) = Self::split_swatch_stage(rect);
                    let (_, _, stripe_rect, _) = Self::shirt_geometry(shirt_box);
                    if stripe_rect.contains(p) {
                        self.set_focus(ShirtFocus::ChestLive);
                        return Touch::CONSUMED;
                    }
                    for (idx, &(cc, cr)) in circles.iter().enumerate() {
                        if p.dist(cc) <= cr + 6.0 {
                            self.set_focus(ShirtFocus::None);
                            self.active_part.set(idx);
                            self.loom_flash.trigger();
                            self.open_loom.trigger();
                            return Touch::CHANGED;
                        }
                    }
                }

                self.set_focus(ShirtFocus::None);
                Touch::CONSUMED
            }
            Event::PointerMove(p) => {
                if !wide_wheel {
                    let (_, circles) = Self::split_swatch_stage(rect);
                    self.hovered_circle = circles
                        .iter()
                        .enumerate()
                        .find(|(_, &(cc, cr))| p.dist(cc) <= cr + 7.0)
                        .map(|(i, _)| i);
                } else {
                    self.hovered_circle = None;
                }
                if let Some(idx) = self.dragging {
                    if wide_wheel {
                        let (_, wheel_c, wheel_r) = Self::split_open_stage(rect);
                        self.apply_wheel_pos(idx, p, wheel_c, wheel_r);
                        return Touch::CHANGED;
                    }
                }
                Touch::NONE
            }
            Event::PointerUp(_) if self.dragging.is_some() => {
                self.dragging = None;
                Touch::CONSUMED
            }
            Event::Key(k) if self.focus != ShirtFocus::None => match k {
                Key::Escape => {
                    self.set_focus(ShirtFocus::None);
                    Touch::CONSUMED
                }
                Key::Enter => {
                    if self.focus == ShirtFocus::BottomEnter {
                        let val = self.enter_text.get();
                        self.enter_text.mark_submitted();
                        if !val.trim().is_empty() {
                            self.chest_text.set(val);
                        }
                        self.enter_text.set("");
                        self.cursor = 0;
                        self.submit_flash.trigger();
                        Touch::CHANGED
                    } else {
                        self.chest_text.mark_submitted();
                        self.submit_flash.trigger();
                        Touch::CHANGED
                    }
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
                    if let Some(tv) = self.active_text_var() {
                        let len = tv.get().chars().count();
                        self.cursor = (self.cursor + 1).min(len);
                    }
                    self.blink = 0.0;
                    Touch::CONSUMED
                }
                Key::Home => {
                    self.cursor = 0;
                    self.blink = 0.0;
                    Touch::CONSUMED
                }
                Key::End => {
                    if let Some(tv) = self.active_text_var() {
                        self.cursor = tv.get().chars().count();
                    }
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
        if !self.submit_flash.is_settled() || !self.loom_flash.is_settled() {
            return 0.0;
        }
        if self.focus != ShirtFocus::None {
            // The text cursor blinks on a 1 s cycle: wake for the next on/off edge.
            0.5 - self.blink % 0.5
        } else {
            f32::INFINITY
        }
    }

    fn step(&mut self, dt: f32) {
        if self.focus != ShirtFocus::None {
            self.blink = (self.blink + dt) % 1.0;
        } else {
            self.blink = 0.0;
        }
        self.submit_flash.step(dt);
        self.loom_flash.step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let body = self.body.get();
        let collar = self.collar.get();
        let stripe = self.stripe.get();
        let body_rgba = [body[0], body[1], body[2], 1.0];
        let collar_rgba = [collar[0], collar[1], collar[2], 1.0];
        let stripe_rgba = [stripe[0], stripe[1], stripe[2], 1.0];
        let part_cols = [body_rgba, collar_rgba, stripe_rgba];
        let active = self.active_idx();

        match fold {
            Fold::Open | Fold::Compact => {
                let rad = if fold == Fold::Open { theme.radius } else { 7.0 };
                c.fill_rounded_rect(rect, rad, theme.sheet);
                c.stroke_rounded_rect(rect, rad, 1.25, theme.rim);

                // Top header: title tinted by active swatch + fold-out `folded_map` Loom button
                c.text(
                    FontRole::Ui,
                    &self.title,
                    Vec2::new(rect.x + 12.0, rect.y + 18.0),
                    TEXT_LARGE,
                    part_cols[active],
                    Align::Left,
                );
                self.draw_foldout_button(c, rect, theme);

                let wide_wheel = self.inline_wheel && fold == Fold::Open && rect.w >= 350.0;
                if wide_wheel {
                    let (shirt_box, wheel_c, wheel_r) = Self::split_open_stage(rect);
                    let dots = self.draw_shirt_with_live_text(c, shirt_box, theme);
                    let (tips, heads) = self.pin_tips_and_heads(wheel_c, wheel_r);

                    // OKLCH gamut-cusp wheel
                    let mut verts = Vec::with_capacity(RIM_STEPS + 2);
                    let mut indices = Vec::with_capacity(RIM_STEPS * 3);
                    verts.push(Vertex { pos: [wheel_c.x, wheel_c.y], color: [0.35, 0.35, 0.35, 1.0] });
                    for (i, cusp) in self.rim_cache.iter().enumerate() {
                        let ang = cusp.h + WHEEL_SPIN;
                        verts.push(Vertex {
                            pos: [wheel_c.x + ang.cos() * wheel_r, wheel_c.y + ang.sin() * wheel_r],
                            color: cusp.rgba(1.0),
                        });
                        let a = 1 + i as u32;
                        let b = 1 + ((i + 1) % RIM_STEPS) as u32;
                        indices.extend_from_slice(&[0, a, b]);
                    }
                    c.push_raw_triangles(&verts, &indices);
                    c.stroke_circle(wheel_c, wheel_r, 1.4, theme.rim);

                    for i in 0..3 {
                        let is_active = i == active;
                        let mut wire = if is_active { theme.ink } else { theme.brass };
                        wire[3] = if is_active { 0.85 } else { 0.36 };
                        c.stroke_line(dots[i], tips[i], if is_active { 1.6 } else { 1.0 }, wire);
                        c.fill_circle(dots[i], if is_active { 4.8 } else { 3.8 }, part_cols[i]);
                        c.stroke_circle(dots[i], if is_active { 4.8 } else { 3.8 }, 1.4, theme.ink);
                    }
                    for i in 0..3 {
                        let is_active = i == active;
                        c.stroke_line(tips[i], heads[i], if is_active { 2.0 } else { 1.3 }, theme.ink);
                        c.fill_circle(tips[i], 2.3, theme.ink);
                        let hr = if is_active { 8.5 } else { 7.0 };
                        c.fill_circle(heads[i], hr, part_cols[i]);
                        c.stroke_circle(
                            heads[i],
                            hr,
                            if is_active { 2.0 } else { 1.4 },
                            if is_active { theme.accent } else { theme.ink },
                        );
                    }
                } else {
                    let (shirt_box, circles) = Self::split_swatch_stage(rect);
                    let dots = self.draw_shirt_with_live_text(c, shirt_box, theme);
                    for (i, &(cc, cr)) in circles.iter().enumerate() {
                        let is_active = i == active;
                        // Subtle tether line linking each T-shirt zone to its clickable colour circle
                        let mut wire = if is_active { theme.ink } else { theme.brass };
                        wire[3] = if is_active { 0.72 } else { 0.32 };
                        c.stroke_line(dots[i], Vec2::new(cc.x - cr - 4.5, cc.y), if is_active { 1.4 } else { 1.0 }, wire);
                        c.fill_circle(dots[i], 3.2, part_cols[i]);
                        c.stroke_circle(dots[i], 3.2, 1.1, theme.ink);

                        let is_hovered = self.hovered_circle == Some(i);
                        // Tactile outer button bezel plate so the colour circle clearly reads as clickable!
                        let bezel_r = cr + 4.5;
                        c.fill_circle(cc, bezel_r, if is_hovered { theme.spine } else { theme.track });
                        c.stroke_circle(
                            cc,
                            bezel_r,
                            if is_active || is_hovered { 1.9 } else { 1.25 },
                            if is_hovered {
                                theme.accent
                            } else if is_active {
                                theme.brass
                            } else {
                                theme.rim
                            },
                        );
                        // Inner painted enamel swatch disc
                        c.fill_circle(cc, cr, part_cols[i]);
                        c.stroke_circle(cc, cr, 1.25, theme.desk);
                        // Subtle upper-left tactile button sheen dot
                        c.fill_circle(
                            Vec2::new(cc.x - cr * 0.34, cc.y - cr * 0.34),
                            (cr * 0.16).clamp(2.0, 4.0),
                            [1.0, 1.0, 1.0, 0.42],
                        );
                        // Tiny bottom-right clickable action badge ("+") on the rim
                        let badge = Vec2::new(cc.x + cr * 0.72, cc.y + cr * 0.72);
                        let br = (cr * 0.30).clamp(4.5, 6.8);
                        c.fill_circle(badge, br, theme.spine);
                        c.stroke_circle(badge, br, 1.1, if is_active || is_hovered { theme.accent } else { theme.brass });
                        let arm = br * 0.48;
                        c.stroke_line(Vec2::new(badge.x - arm, badge.y), Vec2::new(badge.x + arm, badge.y), 1.3, theme.ink);
                        c.stroke_line(Vec2::new(badge.x, badge.y - arm), Vec2::new(badge.x, badge.y + arm), 1.3, theme.ink);
                        if cr >= 12.0 {
                            let label = PART_NAMES[i];
                            c.text(
                                FontRole::Ui,
                                label,
                                Vec2::new(cc.x, cc.y + bezel_r + 10.5),
                                TEXT_NORMAL,
                                if is_active || is_hovered { theme.ink } else { theme.ink_muted },
                                Align::Center,
                            );
                        }
                    }
                }

                // Bottom subtle-plaid `"edit on enter"` input bar
                self.draw_enter_bar(c, rect, theme);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.0, theme.rim);
                let inner = rect.inset(5.0, 5.0);
                let step = inner.h / 3.0;
                for (i, col) in part_cols.iter().enumerate() {
                    c.fill_rect(
                        Rect::new(inner.x, inner.y + i as f32 * step, inner.w, (step - 1.5).max(2.0)),
                        *col,
                    );
                }
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), body_rgba);
            }
        }
    }
}
