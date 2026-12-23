//! Tactile physical hardware controls (all `is_stackable() == true` for tidy vertical stacks):
//! - `ToggleSwitch`: spring-thrown physical bat-handle toggle (`Var<bool>`)
//! - `RockerSwitch`: beveled hardware rocker switch with pressed-side tilt & lamp (`Var<bool>`)
//! - `LedLight`: old-school jewel/bezel hardware LED indicator light (`Var<bool>`)
//! - `ScrubNumber`: `−  42.0  +` numeric stepper + horizontal drag scrubber (`Var<f32>`)

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::motion::Spring;
use crate::piece::{BoundPiece, Event, Fold, Key, Nudge, Piece, Theme, Touch, ValueKeys};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::{MONO_ADVANCE, TEXT_LARGE, TEXT_NORMAL, TEXT_SMALL, UI_ADVANCE};

/// Tactile bat-handle toggle switch bound to `Var<bool>`.
pub struct ToggleSwitch {
    title: String,
    value: Var<bool>,
    throw: Spring,
    on_label: String,
    off_label: String,
    on_change: Option<Box<dyn FnMut(bool)>>,
}

impl ToggleSwitch {
    pub fn new(title: impl Into<String>, initial: bool) -> Self {
        Self {
            title: title.into(),
            value: Var::new(initial),
            throw: Spring::snappy(if initial { 1.0 } else { 0.0 }),
            on_label: String::from("ON"),
            off_label: String::from("OFF"),
            on_change: None,
        }
    }

    /// Optional callback fired whenever the switch flips.
    pub fn on_change(mut self, f: impl FnMut(bool) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn with_labels(mut self, off: impl Into<String>, on: impl Into<String>) -> Self {
        self.off_label = off.into();
        self.on_label = on.into();
        self
    }

    pub fn value_var(&self) -> Var<bool> {
        self.value.clone()
    }
}

impl BoundPiece for ToggleSwitch {
    type Value = bool;
    fn var(&self) -> Var<bool> {
        self.value.clone()
    }
}

impl Piece for ToggleSwitch {
    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Switch, self.title.clone()).toggled(self.value.get()).clickable()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Space | Key::Enter => crate::piece::click_center(self, rect, fold),
            _ => Touch::NONE,
        }
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        // Wide enough for its own title (estimated from its length: no text engine here), so a long one ("Release
        // build") isn't squeezed into an ellipsis whenever its row is short of room.
        let titled = self.title.chars().count() as f32 * UI_ADVANCE * TEXT_LARGE + 20.0;
        match fold {
            Fold::Open => Vec2::new(titled.max(112.0), 74.0),
            Fold::Compact => Vec2::new(titled.max(76.0), 44.0),
            Fold::Spine => Vec2::new(26.0, 26.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        if self.value.get() { [0.30, 0.82, 0.44, 1.0] } else { theme.rim }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Pip) {
                    return Touch::UNFOLD;
                }
                let next = !self.value.get();
                self.value.set(next);
                self.throw.set_target(if next { 1.0 } else { 0.0 });
                if let Some(cb) = &mut self.on_change {
                    cb(next);
                }
                return Touch::CHANGED;
            }
        }
        Touch::NONE
    }

    fn next_frame_in(&self) -> f32 {
        if !self.throw.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.throw.set_target(if self.value.get() { 1.0 } else { 0.0 });
        self.throw.step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let on = self.value.get();
        let k = self.throw.value.clamp(0.0, 1.0);
        let active_col = [0.30, 0.82, 0.44, 1.0];

        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), if on { active_col } else { theme.rim });
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.1, if on { active_col } else { theme.rim });
                let r = (rect.min_dim() * 0.28).clamp(4.0, 8.0);
                let cy = rect.center().y + (0.5 - k) * r * 1.4;
                c.fill_circle(Vec2::new(rect.center().x, cy), r * 0.65, if on { active_col } else { theme.brass });
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, if on { active_col } else { theme.rim });

                if rect.h >= 62.0 {
                    // Squeezed narrower than its title (a crowded row at large text): end it with "…", don't clip it.
                    let title = crate::text_size::fit_width(c, FontRole::Ui, &self.title, TEXT_LARGE, rect.w - 12.0);
                    c.text(FontRole::Ui, &title, Vec2::new(rect.center().x, rect.y + 13.0), TEXT_LARGE, theme.ink_muted, Align::Center);

                    let slot_w = (rect.w * 0.50).clamp(34.0, 56.0);
                    let slot_h = 18.0;
                    let slot = Rect::new(rect.center().x - slot_w * 0.5, rect.center().y - slot_h * 0.5 + 1.0, slot_w, slot_h);
                    let mut track_col = theme.track;
                    for i in 0..3 {
                        track_col[i] = track_col[i] + (active_col[i] - track_col[i]) * (k * 0.35);
                    }
                    c.fill_rounded_rect(slot, slot_h * 0.5, track_col);
                    c.stroke_rounded_rect(slot, slot_h * 0.5, 1.1, if on { active_col } else { theme.rim });

                    let knob_r = slot_h * 0.46;
                    let kx = slot.x + knob_r + 2.0 + k * (slot.w - knob_r * 2.0 - 4.0);
                    let ky = slot.center().y;
                    c.stroke_line(slot.center(), Vec2::new(kx, ky), 4.0, theme.brass);
                    c.fill_circle(Vec2::new(kx, ky), knob_r, [0.92, 0.90, 0.85, 1.0]);
                    c.stroke_circle(Vec2::new(kx, ky), knob_r, 1.2, theme.brass);
                    // The family's LED (as under the rocker): one bar under the slot, lighting as the knob slides.
                    led_bar(c, Rect::new(slot.x + 2.0, slot.bottom() + 4.0, slot.w - 4.0, (slot_h * 0.12).max(2.0)), k);

                    let state_txt = if on { &self.on_label } else { &self.off_label };
                    c.text(
                        FontRole::Mono,
                        state_txt,
                        Vec2::new(rect.center().x, rect.bottom() - 11.0),
                        TEXT_SMALL,
                        if on { active_col } else { theme.ink_muted },
                        Align::Center,
                    );
                } else {
                    let title = crate::text_size::fit_width(c, FontRole::Ui, &self.title, TEXT_LARGE, rect.w - 58.0);
                    c.text(FontRole::Ui, &title, Vec2::new(rect.x + 10.0, rect.center().y), TEXT_LARGE, theme.ink, Align::Left);
                    let sw = 32.0;
                    let sh = 14.0;
                    let slot = Rect::new(rect.right() - sw - 8.0, rect.center().y - sh * 0.5, sw, sh);
                    c.fill_rounded_rect(slot, sh * 0.5, theme.track);
                    c.stroke_rounded_rect(slot, sh * 0.5, 1.0, if on { active_col } else { theme.rim });
                    let kr = sh * 0.44;
                    let kx = slot.x + kr + 2.0 + k * (slot.w - kr * 2.0 - 4.0);
                    c.fill_circle(Vec2::new(kx, slot.center().y), kr, if on { active_col } else { theme.ink });
                    if slot.bottom() + 5.0 <= rect.bottom() - 2.0 {
                        led_bar(c, Rect::new(slot.x + 2.0, slot.bottom() + 3.0, slot.w - 4.0, 2.0), k);
                    }
                }
            }
        }
    }
}

/// Beveled hardware rocker switch (`I` / `O` or custom labels) with recessed tilt shading & backlit pip.
pub struct RockerSwitch {
    title: String,
    value: Var<bool>,
    tilt: Spring,
    off_mark: String,
    on_mark: String,
    on_change: Option<Box<dyn FnMut(bool)>>,
}

impl RockerSwitch {
    pub fn new(title: impl Into<String>, initial: bool) -> Self {
        Self {
            title: title.into(),
            value: Var::new(initial),
            tilt: Spring::snappy(if initial { 1.0 } else { 0.0 }),
            off_mark: String::from("O"),
            on_mark: String::from("I"),
            on_change: None,
        }
    }

    /// Optional callback fired whenever the rocker changes state.
    pub fn on_change(mut self, f: impl FnMut(bool) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    /// The words on the two halves: off (left) and on (right), "O" / "I" by default. They're switch legends, so keep
    /// them short (1 to 5 characters: "0" / "1", "LO" / "HI", "OFF" / "ON"); a sentence belongs in the title. The
    /// switch widens to fit the longer one at the reader's text size, both halves alike. A debug build says so once
    /// when a mark is longer than five characters.
    pub fn with_marks(mut self, off_mark: impl Into<String>, on_mark: impl Into<String>) -> Self {
        self.off_mark = off_mark.into();
        self.on_mark = on_mark.into();
        #[cfg(debug_assertions)]
        for mark in [&self.off_mark, &self.on_mark] {
            if mark.chars().count() > 5 {
                eprintln!(
                    "PaperPulp: RockerSwitch \"{}\": mark \"{}\" is {} characters; switch legends read best at 1 to 5 \
                     (the switch will widen to fit it, and fold sooner when the window is tight).",
                    self.title,
                    mark,
                    mark.chars().count()
                );
            }
        }
        self
    }

    /// Width (at 1×) that gives each half room for the longer mark: housing insets (12 + 3 a side) and two equal
    /// halves, each the mark's mono width plus `air` px either side (8 open, 4 compact: snug, but never touching).
    fn width_for_marks(&self, air: f32) -> f32 {
        let longest = self.off_mark.chars().count().max(self.on_mark.chars().count()) as f32;
        30.0 + 2.0 * (longest * MONO_ADVANCE * TEXT_NORMAL + 2.0 * air)
    }

    pub fn value_var(&self) -> Var<bool> {
        self.value.clone()
    }
}

impl BoundPiece for RockerSwitch {
    type Value = bool;
    fn var(&self) -> Var<bool> {
        self.value.clone()
    }
}

impl Piece for RockerSwitch {
    fn describe(&self) -> crate::describe::Description {
        let mark = if self.value.get() { &self.on_mark } else { &self.off_mark };
        crate::describe::Description::new(crate::describe::Role::Switch, self.title.clone()).toggled(self.value.get()).value(mark.clone()).clickable()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Space | Key::Enter => crate::piece::click_center(self, rect, fold),
            _ => Touch::NONE,
        }
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(self.width_for_marks(8.0).max(112.0), 74.0),
            Fold::Compact => Vec2::new(self.width_for_marks(4.0).max(76.0), 44.0),
            Fold::Spine => Vec2::new(26.0, 26.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        if self.value.get() { theme.accent } else { theme.rim }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Pip) {
                    return Touch::UNFOLD;
                }
                let next = if rect.w >= 64.0 && (p.x - rect.center().x).abs() > 6.0 {
                    p.x > rect.center().x
                } else {
                    !self.value.get()
                };
                let prev = self.value.get();
                self.value.set(next);
                self.tilt.set_target(if next { 1.0 } else { 0.0 });
                if next != prev {
                    if let Some(cb) = &mut self.on_change {
                        cb(next);
                    }
                }
                return Touch::CHANGED;
            }
        }
        Touch::NONE
    }

    fn next_frame_in(&self) -> f32 {
        if !self.tilt.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.tilt.set_target(if self.value.get() { 1.0 } else { 0.0 });
        self.tilt.step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let on = self.value.get();
        let k = self.tilt.value.clamp(0.0, 1.0);

        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), if on { theme.accent } else { theme.rim });
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.1, if on { theme.accent } else { theme.rim });
                c.text(FontRole::Mono, if on { &self.on_mark } else { &self.off_mark }, rect.center(), TEXT_NORMAL, if on { theme.accent } else { theme.ink_muted }, Align::Center);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, if on { theme.accent } else { theme.rim });

                let pad_top = if rect.h >= 62.0 { 22.0 } else { 6.0 };
                if rect.h >= 62.0 {
                    c.text(FontRole::Ui, &self.title, Vec2::new(rect.center().x, rect.y + 13.0), TEXT_LARGE, theme.ink_muted, Align::Center);
                }

                let avail_h = (rect.h - pad_top - 10.0).max(18.0);
                let hh = avail_h.clamp(18.0, 36.0);
                let housing = Rect::new(
                    rect.x + 12.0,
                    rect.y + pad_top + (avail_h - hh) * 0.5,
                    (rect.w - 24.0).max(24.0),
                    hh,
                );
                c.fill_rounded_rect(housing, 6.0, theme.track);
                c.stroke_rounded_rect(housing, 6.0, 1.2, theme.rim);

                let inner = housing.inset(3.0, 3.0);
                let half_w = inner.w * 0.5;
                let left_r = Rect::new(inner.x, inner.y, half_w, inner.h);
                let right_r = Rect::new(inner.x + half_w, inner.y, half_w, inner.h);

                let left_fill = [
                    theme.spine[0] * (0.72 + 0.38 * k),
                    theme.spine[1] * (0.72 + 0.38 * k),
                    theme.spine[2] * (0.72 + 0.38 * k),
                    1.0,
                ];
                let right_fill = [
                    theme.spine[0] * (1.10 - 0.38 * k),
                    theme.spine[1] * (1.10 - 0.38 * k),
                    theme.spine[2] * (1.10 - 0.38 * k),
                    1.0,
                ];
                c.fill_rounded_rect(left_r, 4.0, left_fill);
                c.fill_rounded_rect(right_r, 4.0, right_fill);

                c.stroke_line(
                    Vec2::new(inner.center().x, inner.y + 1.0),
                    Vec2::new(inner.center().x, inner.bottom() - 1.0),
                    1.6,
                    theme.brass,
                );

                c.text(FontRole::Mono, &self.off_mark, left_r.center(), TEXT_NORMAL, if !on { theme.ink } else { theme.ink_muted }, Align::Center);
                c.text(FontRole::Mono, &self.on_mark, right_r.center(), TEXT_NORMAL, if on { theme.accent } else { theme.ink_muted }, Align::Center);

                // A flat green LED under each side says which one is in: a tenth of the button's height, its full
                // length, just below the housing (inside the button's foot when there's no room below). It follows
                // the rocker's spring, so the light crosses over as the rocker tips.
                let gap = 3.0;
                let bar_h = (left_r.h * 0.1).max(2.0);
                let below = housing.bottom() + gap + bar_h <= rect.bottom() - 2.0;
                let bar_y = if below { housing.bottom() + gap } else { left_r.bottom() - bar_h - 1.0 };
                led_bar(c, Rect::new(left_r.x + 1.0, bar_y, left_r.w - 2.0, bar_h), 1.0 - k);
                led_bar(c, Rect::new(right_r.x + 1.0, bar_y, right_r.w - 2.0, bar_h), k);
            }
        }
    }
}

/// A flat rectangular LED, `lit` 0 (dark green glass) to 1 (lit, with a soft glow around it).
///
/// Roadmap: the glow is two rounded rectangles a little larger than the bar at falling alpha (cheap, no blur); the bar
/// itself blends from unlit to lit green, so a half-tipped rocker shows two half-lit bars rather than a jump.
pub(crate) fn led_bar(c: &mut dyn Canvas, bar: Rect, lit: f32) {
    let lit = lit.clamp(0.0, 1.0);
    let on = LedColor::Green.rgba();
    let off = [0.10, 0.20, 0.13, 1.0];
    if lit > 0.02 {
        for (grow, alpha) in [(5.0, 0.10), (2.5, 0.22)] {
            let halo = bar.inset(-grow, -grow * 0.8);
            c.fill_rounded_rect(halo, (halo.h * 0.5).min(4.0), [on[0], on[1], on[2], alpha * lit]);
        }
    }
    let mix = |i: usize| off[i] + (on[i] - off[i]) * lit;
    c.fill_rounded_rect(bar, (bar.h * 0.5).min(2.0), [mix(0), mix(1), mix(2), 1.0]);
}

/// Classic hardware LED jewel colors.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum LedColor {
    Red,
    Amber,
    Green,
    Cyan,
    Warm,
}

impl LedColor {
    pub fn rgba(self) -> [f32; 4] {
        match self {
            Self::Red => [0.95, 0.24, 0.20, 1.0],
            Self::Amber => [0.98, 0.68, 0.16, 1.0],
            Self::Green => [0.24, 0.88, 0.42, 1.0],
            Self::Cyan => [0.24, 0.78, 0.90, 1.0],
            Self::Warm => [0.98, 0.92, 0.74, 1.0],
        }
    }
}

/// Old-school metallic bezel jewel LED indicator light (`Var<bool>`).
pub struct LedLight {
    title: String,
    lit: Var<bool>,
    color: LedColor,
    glow: Spring,
    clickable: bool,
}

impl LedLight {
    pub fn new(title: impl Into<String>, color: LedColor, lit: Var<bool>) -> Self {
        let on = lit.get();
        Self {
            title: title.into(),
            lit,
            color,
            glow: Spring::snappy(if on { 1.0 } else { 0.0 }),
            clickable: false,
        }
    }

    pub fn with_clickable(mut self, yes: bool) -> Self {
        self.clickable = yes;
        self
    }

    pub fn lit_var(&self) -> Var<bool> {
        self.lit.clone()
    }
}

impl BoundPiece for LedLight {
    type Value = bool;
    fn var(&self) -> Var<bool> {
        self.lit.clone()
    }
}

impl Piece for LedLight {
    fn describe(&self) -> crate::describe::Description {
        let d = crate::describe::Description::new(crate::describe::Role::Indicator, self.title.clone()).value(if self.lit.get() { "lit" } else { "dark" });
        if self.clickable { d.clickable() } else { d }
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(112.0, 56.0),
            Fold::Compact => Vec2::new(74.0, 38.0),
            Fold::Spine => Vec2::new(26.0, 26.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        let base = self.color.rgba();
        if self.lit.get() { base } else { [base[0] * 0.25, base[1] * 0.25, base[2] * 0.25, 1.0] }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Pip) {
                    return Touch::UNFOLD;
                }
                if self.clickable {
                    self.lit.set(!self.lit.get());
                    return Touch::CHANGED;
                }
            }
        }
        Touch::NONE
    }

    fn next_frame_in(&self) -> f32 {
        if !self.glow.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.glow.set_target(if self.lit.get() { 1.0 } else { 0.0 });
        self.glow.step(dt);
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let k = self.glow.value.clamp(0.0, 1.0);
        let rgb = self.color.rgba();
        let lens_col = [
            rgb[0] * (0.18 + 0.82 * k),
            rgb[1] * (0.18 + 0.82 * k),
            rgb[2] * (0.18 + 0.82 * k),
            1.0,
        ];

        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), lens_col);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.1, theme.rim);
                let r = (rect.min_dim() * 0.30).clamp(4.0, 9.0);
                if k > 0.05 {
                    c.fill_circle(rect.center(), r * 1.45, [rgb[0], rgb[1], rgb[2], 0.28 * k]);
                }
                c.fill_circle(rect.center(), r, lens_col);
                c.stroke_circle(rect.center(), r + 1.5, 1.4, theme.brass);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.1, theme.rim);

                let jewel_r = (rect.h * 0.24).clamp(7.0, 13.0);
                let jc = Vec2::new(rect.x + jewel_r + 14.0, rect.center().y);

                if k > 0.04 {
                    c.fill_circle(jc, jewel_r * 1.85, [rgb[0], rgb[1], rgb[2], 0.16 * k]);
                    c.fill_circle(jc, jewel_r * 1.38, [rgb[0], rgb[1], rgb[2], 0.26 * k]);
                }

                c.fill_circle(jc, jewel_r + 3.0, theme.track);
                c.stroke_circle(jc, jewel_r + 2.4, 1.8, theme.brass);
                c.stroke_circle(jc, jewel_r + 0.8, 0.9, theme.rim);

                c.fill_circle(jc, jewel_r, lens_col);
                if k > 0.1 {
                    c.fill_circle(
                        jc,
                        jewel_r * 0.55,
                        [(rgb[0] + 0.45).min(1.0), (rgb[1] + 0.45).min(1.0), (rgb[2] + 0.45).min(1.0), 0.65 * k],
                    );
                }
                c.fill_circle(
                    Vec2::new(jc.x - jewel_r * 0.32, jc.y - jewel_r * 0.34),
                    (jewel_r * 0.24).max(1.8),
                    [1.0, 1.0, 1.0, 0.38 + 0.45 * k],
                );

                c.text(
                    FontRole::Ui,
                    &self.title,
                    Vec2::new(jc.x + jewel_r + 10.0, rect.center().y),
                    TEXT_LARGE,
                    if k > 0.5 { theme.ink } else { theme.ink_muted },
                    Align::Left,
                );
            }
        }
    }
}

/// Tactile `−  42.0  +` numeric stepper & horizontal drag scrubber (`Var<f32>`).
pub struct ScrubNumber {
    title: String,
    value: Var<f32>,
    min_val: f32,
    max_val: f32,
    step_val: f32,
    precision: usize,
    unit: String,
    dragging: bool,
    drag_start_x: f32,
    drag_start_val: f32,
    keys: ValueKeys,
    on_change: Option<Box<dyn FnMut(f32)>>,
}

impl ScrubNumber {
    pub fn new(title: impl Into<String>, initial: f32, min_val: f32, max_val: f32, step_val: f32) -> Self {
        let clamped = initial.clamp(min_val, max_val);
        Self {
            title: title.into(),
            value: Var::new(clamped),
            min_val,
            max_val,
            step_val: step_val.abs().max(1e-4),
            precision: if step_val.fract().abs() < 1e-4 { 0 } else { 1 },
            unit: String::new(),
            dragging: false,
            drag_start_x: 0.0,
            drag_start_val: clamped,
            keys: ValueKeys::default(),
            on_change: None,
        }
    }

    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn with_precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    /// Optional callback fired whenever the user steps or scrubs to a new value.
    pub fn on_change(mut self, f: impl FnMut(f32) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn value_var(&self) -> Var<f32> {
        self.value.clone()
    }

    fn set_clamped(&mut self, v: f32) {
        let clamped = v.clamp(self.min_val, self.max_val);
        let prev = self.value.get();
        self.value.set(clamped);
        if (clamped - prev).abs() > 1e-6 {
            if let Some(cb) = &mut self.on_change {
                cb(clamped);
            }
        }
    }

    // roadmap: a step is `step_val`, a page ten of them; the result lands on the step grid (counted from zero, as
    // the drag snaps) and is clamped to the range.
    fn nudge(&mut self, n: Nudge) -> bool {
        let before = self.value.get();
        let next = match n {
            Nudge::By(k) => ((before + k as f32 * self.step_val) / self.step_val).round() * self.step_val,
            Nudge::ToMin => self.min_val,
            Nudge::ToMax => self.max_val,
        };
        self.set_clamped(next);
        self.value.get() != before
    }

    fn button_rects(rect: Rect) -> (Rect, Rect, Rect) {
        let top_pad = if rect.h >= 62.0 { 22.0 } else { 5.0 };
        let avail_h = (rect.h - top_pad - 8.0).max(20.0);
        let row_h = avail_h.clamp(20.0, 34.0);
        let row_y = rect.y + top_pad + (avail_h - row_h) * 0.5;
        let row = Rect::new(rect.x + 8.0, row_y, (rect.w - 16.0).max(24.0), row_h);
        let bw = (row.h * 0.92).clamp(18.0, 28.0).min(row.w * 0.28);
        let minus = Rect::new(row.x, row.y, bw, row.h);
        let plus = Rect::new(row.right() - bw, row.y, bw, row.h);
        let mid = Rect::new(minus.right() + 3.0, row.y, (plus.x - minus.right() - 6.0).max(8.0), row.h);
        (minus, mid, plus)
    }
}

impl BoundPiece for ScrubNumber {
    type Value = f32;
    fn var(&self) -> Var<f32> {
        self.value.clone()
    }
}

impl Piece for ScrubNumber {
    fn describe(&self) -> crate::describe::Description {
        let v = self.value.get();
        let unit = if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) };
        crate::describe::Description::new(crate::describe::Role::Number, self.title.clone())
            .value(format!("{v:.*}{unit}", self.precision))
            .numeric(v as f64, self.min_val as f64, self.max_val as f64, self.step_val as f64)
            .steppable()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(124.0, 68.0),
            Fold::Compact => Vec2::new(84.0, 40.0),
            Fold::Spine => Vec2::new(28.0, 26.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        theme.brass
    }

fn wants_keyboard(&self) -> bool {
        self.keys.engaged
    }

    fn key(&mut self, key: Key, _rect: Rect, fold: Fold) -> Touch {
        if !matches!(fold, Fold::Open | Fold::Compact) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        match self.keys.focus_key(key) {
            Ok(n) => {
                self.nudge(n);
                Touch::CHANGED
            }
            Err(t) => t,
        }
    }

        fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if self.keys.engaged {
            match self.keys.engaged_event(ev, rect) {
                Ok(n) => return if self.nudge(n) { Touch::CHANGED } else { Touch::CONSUMED },
                Err(t) if t.consumed => return t,
                Err(_) => {}
            }
        }
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                if matches!(fold, Fold::Spine | Fold::Pip) {
                    return Touch::UNFOLD;
                }
                let (minus, _mid, plus) = Self::button_rects(rect);
                if minus.contains(p) {
                    self.set_clamped(self.value.get() - self.step_val);
                    return Touch::CHANGED;
                }
                if plus.contains(p) {
                    self.set_clamped(self.value.get() + self.step_val);
                    return Touch::CHANGED;
                }
                self.dragging = true;
                self.drag_start_x = p.x;
                self.drag_start_val = self.value.get();
                Touch::CONSUMED
            }
            Event::PointerMove(p) if self.dragging => {
                let dx = p.x - self.drag_start_x;
                let span = (self.max_val - self.min_val).max(self.step_val);
                let delta = (dx / 140.0) * span;
                let snapped = ((self.drag_start_val + delta) / self.step_val).round() * self.step_val;
                self.set_clamped(snapped);
                Touch::CHANGED
            }
            Event::PointerUp(_) if self.dragging => {
                self.dragging = false;
                Touch::CONSUMED
            }
            Event::Scroll(p, dy) if rect.contains(p) => {
                let dir = if dy > 0.0 { 1.0 } else { -1.0 };
                self.set_clamped(self.value.get() + dir * self.step_val);
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, _dt: f32) {}

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let val = self.value.get();
        let num_str = format!("{val:.*}", self.precision);
        let full_str = if self.unit.is_empty() {
            num_str.clone()
        } else {
            format!("{num_str} {}", self.unit)
        };

        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), theme.brass);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.1, theme.rim);
                c.text(FontRole::Mono, &num_str, rect.center(), TEXT_SMALL, theme.brass, Align::Center);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(
                    rect,
                    theme.radius,
                    if self.dragging { 1.6 } else { 1.2 },
                    if self.dragging { theme.accent } else { theme.rim },
                );
                if rect.h >= 62.0 {
                    c.text(FontRole::Ui, &self.title, Vec2::new(rect.center().x, rect.y + 13.0), TEXT_LARGE, theme.ink_muted, Align::Center);
                }

                let (minus, mid, plus) = Self::button_rects(rect);
                c.fill_rounded_rect(minus, 5.0, theme.spine);
                c.stroke_rounded_rect(minus, 5.0, 1.0, theme.rim);
                c.text(FontRole::Mono, "−", minus.center(), TEXT_NORMAL, theme.ink, Align::Center);

                c.fill_rounded_rect(plus, 5.0, theme.spine);
                c.stroke_rounded_rect(plus, 5.0, 1.0, theme.rim);
                c.text(FontRole::Mono, "+", plus.center(), TEXT_NORMAL, theme.ink, Align::Center);

                c.fill_rounded_rect(mid, 5.0, theme.track);
                c.stroke_rounded_rect(mid, 5.0, 1.0, if self.dragging { theme.accent } else { theme.rim });

                let norm = ((val - self.min_val) / (self.max_val - self.min_val).max(1e-5)).clamp(0.0, 1.0);
                let bar = Rect::new(mid.x + 3.0, mid.bottom() - 3.0, (mid.w - 6.0) * norm, 2.0);
                if bar.w > 1.0 {
                    c.fill_rect(bar, theme.brass);
                }
                // Too short for the title above but wide enough: name on the left of the well, value on the right
                // (two steppers side by side must still say which is which).
                let title_w = c.measure_text(FontRole::Ui, &self.title, TEXT_NORMAL).x;
                let value_w = c.measure_text(FontRole::Mono, &full_str, TEXT_NORMAL).x;
                if rect.h < 62.0 && mid.w >= title_w + value_w + 26.0 {
                    let y = mid.center().y - 1.0;
                    c.text(FontRole::Ui, &self.title, Vec2::new(mid.x + 8.0, y), TEXT_NORMAL, theme.ink_muted, Align::Left);
                    c.text(FontRole::Mono, &full_str, Vec2::new(mid.right() - 8.0, y), TEXT_NORMAL, theme.ink, Align::Right);
                } else {
                    c.text(FontRole::Mono, &full_str, Vec2::new(mid.center().x, mid.center().y - 1.0), TEXT_NORMAL, theme.ink, Align::Center);
                }
            }
        }
        if matches!(fold, Fold::Open | Fold::Compact) {
            self.keys.draw(c, rect, theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Canvas, MeshCanvas};

    #[test]
    fn a_toggle_asks_for_room_for_its_own_title() {
        let mut text = crate::text::TextEngine::new();
        let mut c = MeshCanvas::with_text_scale(Vec2::new(400.0, 400.0), &mut text, 1.0);
        for title in ["Release build", "Power", "Program arguments", "Fan"] {
            let s = ToggleSwitch::new(title, true);
            let need = c.measure_text(FontRole::Ui, title, TEXT_LARGE).x + 12.0;
            for fold in [Fold::Open, Fold::Compact] {
                assert!(s.size_hint(fold).x >= need, "{title} {fold:?}: asks {} for a {need} title", s.size_hint(fold).x);
            }
        }
        assert_eq!(ToggleSwitch::new("Fan", true).size_hint(Fold::Open).x, 112.0, "short titles keep the old size");
    }
}
