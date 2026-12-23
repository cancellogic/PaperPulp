//! Tactile action buttons, multi-state cycle/toggle buttons, and live-coloured text labels.

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::glyph::{GlyphCtx, GlyphFn};
use crate::motion::{Impulse, Spring};
use crate::piece::{BoundPiece, Event, Fold, Key, Piece, Theme, Touch};
use crate::text::{Align, FontRole};
use crate::var::{ListVar, PulseVar, Var};
use crate::text_size::{TEXT_LARGE, TEXT_NORMAL};

/// Momentary tactile action button with optional stock or custom vector glyph.
///
/// Bind it with `let go = desk.add_button(Button::new("Undo").with_glyph(glyph::undo));`
/// and poll `if go.take_pressed() { ... }` in your frame loop.
pub struct Button {
    /// The letters shown when folded to a spine, chosen by the enclosing accordion to be unique among neighbours.
    mark: String,
    pub label: String,
    pub flash: Impulse,
    pub pressed: bool,
    pub color: Option<Var<[f32; 3]>>,
    pub glyph: Option<GlyphFn>,
    pulse: PulseVar,
    on_click: Option<Box<dyn FnMut()>>,
    t: f32,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            mark: String::new(),
            label: label.into(),
            flash: Impulse::new(7.0),
            pressed: false,
            color: None,
            glyph: None,
            pulse: PulseVar::new(),
            on_click: None,
            t: 0.0,
        }
    }

    /// Alias for `Button::new` when emphasizing a one-shot action button.
    pub fn action(label: impl Into<String>) -> Self {
        Self::new(label)
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }

    /// Attach a stock (e.g. `glyph::undo`, `glyph::save`, `glyph::close`) or custom vector glyph.
    pub fn with_glyph(mut self, glyph: GlyphFn) -> Self {
        self.glyph = Some(glyph);
        self
    }

    /// Attach an existing `PulseVar` handle so multiple callers can share it.
    pub fn with_var(mut self, pulse: PulseVar) -> Self {
        self.pulse = pulse;
        self
    }

    /// Optional callback fired whenever the button is clicked (or activated via keyboard).
    pub fn on_click(mut self, f: impl FnMut() + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    pub fn var(&self) -> PulseVar {
        self.pulse.clone()
    }

    pub fn take_clicked(&mut self) -> bool {
        self.pulse.take_pressed()
    }

    fn accent_rgba(&self, theme: &Theme) -> [f32; 4] {
        self.color
            .as_ref()
            .map(|v| {
                let [r, g, b] = v.get();
                [r, g, b, 1.0]
            })
            .unwrap_or(theme.accent)
    }
}

impl Piece for Button {
    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Button, self.label.clone()).clickable()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        match key {
            Key::Space | Key::Enter => crate::piece::click_center(self, rect, fold),
            _ => Touch::NONE,
        }
    }

    fn title(&self) -> &str {
        &self.label
    }

    fn set_mark(&mut self, mark: &str) {
        if self.mark != mark {
            self.mark = mark.to_string();
        }
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => {
                if self.glyph.is_some() {
                    Vec2::new(92.0, 64.0)
                } else {
                    Vec2::new(92.0, 44.0)
                }
            }
            Fold::Compact => Vec2::new(66.0, 38.0),
            Fold::Spine => Vec2::new(30.0, 30.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, _fold: Fold) -> Touch {
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                self.pressed = true;
                self.flash.trigger();
                self.pulse.trigger();
                if let Some(cb) = &mut self.on_click {
                    cb();
                }
                Touch::CHANGED
            }
            Event::PointerUp(_) if self.pressed => {
                self.pressed = false;
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        if !self.flash.is_settled() { 0.0 } else { f32::INFINITY }
    }

    fn step(&mut self, dt: f32) {
        self.flash.step(dt);
        self.t += dt;
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let accent = self.accent_rgba(theme);
        let ink = self.color.as_ref().map(|_| accent).unwrap_or(theme.ink);
        // A coloured button's glyph wears its colour too (its label already does).
        let tinted = Theme { ink, ..*theme };
        let glyph_theme = if self.color.is_some() { &tinted } else { theme };
        let mut bg = theme.spine;
        if self.flash.level > 0.0 {
            let k = self.flash.level * 0.42;
            for i in 0..3 {
                bg[i] = bg[i] + (accent[i] - bg[i]) * k;
            }
        }
        let rim = if self.pressed || self.flash.level > 0.2 { accent } else { theme.rim };

        match fold {
            Fold::Open | Fold::Compact => {
                let rad = if fold == Fold::Open { 8.0 } else { 6.0 };
                c.fill_rounded_rect(rect, rad, bg);
                c.stroke_rounded_rect(rect, rad, 1.3, rim);
                if let Some(draw_glyph) = self.glyph {
                    if rect.h >= 62.0 {
                        let g_sz = (rect.w - 16.0).min(rect.h - 32.0).clamp(22.0, 62.0);
                        let cy = rect.center().y - 8.0;
                        let g_rect = Rect::new(rect.center().x - g_sz * 0.5, cy - g_sz * 0.5, g_sz, g_sz);
                        let ctx = GlyphCtx {
                            rect: g_rect,
                            state: 0,
                            states: 1,
                            smooth: 0.0,
                            t: self.t,
                            flash: self.flash.level,
                            theme: glyph_theme,
                            accent,
                        };
                        draw_glyph(c, &ctx);
                        c.text(
                            FontRole::Ui,
                            &self.label,
                            Vec2::new(rect.center().x, (cy + g_sz * 0.5 + 15.0).min(rect.bottom() - 12.0)),
                            TEXT_LARGE,
                            ink,
                            Align::Center,
                        );
                    } else if rect.w >= 64.0 {
                        let g_sz = (rect.h - 10.0).clamp(16.0, 28.0);
                        let g_rect = Rect::new(rect.x + 7.0, rect.center().y - g_sz * 0.5, g_sz, g_sz);
                        let ctx = GlyphCtx {
                            rect: g_rect,
                            state: 0,
                            states: 1,
                            smooth: 0.0,
                            t: self.t,
                            flash: self.flash.level,
                            theme: glyph_theme,
                            accent,
                        };
                        draw_glyph(c, &ctx);
                        let tx = g_rect.right() + 5.0;
                        let rem_w = (rect.right() - tx - 5.0).max(8.0);
                        c.text(
                            FontRole::Ui,
                            &self.label,
                            Vec2::new(tx + rem_w * 0.5, rect.center().y),
                            TEXT_LARGE,
                            ink,
                            Align::Center,
                        );
                    } else {
                        let ctx = GlyphCtx {
                            rect: rect.inset(4.0, 4.0),
                            state: 0,
                            states: 1,
                            smooth: 0.0,
                            t: self.t,
                            flash: self.flash.level,
                            theme: glyph_theme,
                            accent,
                        };
                        draw_glyph(c, &ctx);
                    }
                } else {
                    c.text(
                        FontRole::Ui,
                        &self.label,
                        rect.center(),
                        TEXT_LARGE,
                        ink,
                        Align::Center,
                    );
                }
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, bg);
                c.stroke_rounded_rect(rect, 5.0, 1.0, rim);
                if let Some(draw_glyph) = self.glyph {
                    let ctx = GlyphCtx {
                        rect: rect.inset(3.0, 3.0),
                        state: 0,
                        states: 1,
                        smooth: 0.0,
                        t: self.t,
                        flash: self.flash.level,
                        theme: glyph_theme,
                        accent,
                    };
                    draw_glyph(c, &ctx);
                } else {
                    let first = crate::piece::spine_letters(&self.mark, &self.label);
                    c.text(FontRole::Mono, &first, rect.center(), TEXT_NORMAL, ink, Align::Center);
                }
            }
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), ink);
            }
        }
    }
}

/// Multi-state cycle or toggle button (e.g. Guided Tour, Traffic Light, Play/Pause).
///
/// Clicking advances `0 -> 1 -> ... -> N-1 -> 0` through `states`, smoothly springs
/// `GlyphCtx.smooth` toward the new state, renders tactile state pips along the bottom,
/// and syncs two-way with a live `Var<usize>` handle via `desk.add_bound(...)`.
pub struct CycleButton {
    pub title: String,
    pub states: Vec<String>,
    bound: Var<usize>,
    smooth: Spring,
    pub flash: Impulse,
    pub pressed: bool,
    pub glyph: Option<GlyphFn>,
    pub state_glyphs: Vec<GlyphFn>,
    pub color: Option<Var<[f32; 3]>>,
    t: f32,
    /// Labels that can change while the app runs, and the list version last copied into `states`.
    labels: Option<(ListVar<String>, u64)>,
}

impl CycleButton {
    /// Create an N-state cycle button. Every click steps to the next state and wraps around.
    pub fn new<S: Into<String>>(
        title: impl Into<String>,
        states: impl IntoIterator<Item = S>,
    ) -> Self {
        let mut states: Vec<String> = states.into_iter().map(Into::into).collect();
        if states.is_empty() {
            states.push("Off".to_string());
            states.push("On".to_string());
        }
        Self {
            title: title.into(),
            states,
            bound: Var::new(0),
            smooth: Spring::snappy(0.0),
            flash: Impulse::new(7.5),
            pressed: false,
            glyph: None,
            state_glyphs: Vec::new(),
            color: None,
            t: 0.0,
            labels: None,
        }
    }

    /// Take the states from a shared list that the app can change while running (targets found on disk, say).
    /// The choice keeps its index, pulled back to the last state if the list got shorter. An empty list shows "—".
    pub fn with_labels(mut self, labels: ListVar<String>) -> Self {
        self.labels = Some((labels, u64::MAX));
        self.sync_labels();
        self
    }

    fn sync_labels(&mut self) {
        let Some((list, seen)) = &mut self.labels else { return };
        if *seen == list.version() {
            return;
        }
        *seen = list.version();
        let mut states = list.get();
        if states.is_empty() {
            states.push("—".to_string());
        }
        self.states = states;
        let last = self.states.len() - 1;
        if self.bound.get() > last {
            self.bound.set(last);
            self.smooth.snap(last as f32);
        }
    }

    /// Shorthand for a 2-state `["Off", "On"]` toggle button.
    pub fn toggle(title: impl Into<String>, initial: bool) -> Self {
        Self::new(title, ["Off", "On"]).with_initial(usize::from(initial))
    }

    pub fn with_initial(mut self, idx: usize) -> Self {
        let clamped = idx.min(self.states.len().saturating_sub(1));
        self.bound.set(clamped);
        self.smooth = Spring::snappy(clamped as f32);
        self
    }

    pub fn with_var(mut self, var: Var<usize>) -> Self {
        let clamped = var.get().min(self.states.len().saturating_sub(1));
        var.set(clamped);
        self.bound = var;
        self.smooth = Spring::snappy(clamped as f32);
        self
    }

    /// Attach a single stateful/animated glyph (e.g. `glyph::compass`, `glyph::traffic_light`).
    pub fn with_glyph(mut self, glyph: GlyphFn) -> Self {
        self.glyph = Some(glyph);
        self
    }

    /// Attach a distinct stock or custom glyph per state (e.g. `[glyph::cut, glyph::graph, glyph::compute]`).
    pub fn with_glyphs(mut self, glyphs: impl IntoIterator<Item = GlyphFn>) -> Self {
        self.state_glyphs = glyphs.into_iter().collect();
        self
    }

    fn active_glyph(&self, cur: usize) -> Option<GlyphFn> {
        if !self.state_glyphs.is_empty() {
            Some(self.state_glyphs[cur % self.state_glyphs.len()])
        } else {
            self.glyph
        }
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }

    pub fn state(&self) -> usize {
        self.bound.get().min(self.states.len().saturating_sub(1))
    }

    pub fn state_label(&self) -> &str {
        self.states
            .get(self.state())
            .map(|s| s.as_str())
            .unwrap_or("")
    }

    fn accent_rgba(&self, theme: &Theme) -> [f32; 4] {
        self.color
            .as_ref()
            .map(|v| {
                let [r, g, b] = v.get();
                [r, g, b, 1.0]
            })
            .unwrap_or(theme.accent)
    }

    fn draw_pips(&self, c: &mut dyn Canvas, cx: f32, y: f32, max_w: f32, accent: [f32; 4], theme: &Theme) {
        let n = self.states.len();
        if n <= 1 {
            return;
        }
        let cur = self.state();
        if n > 12 {
            let w = (max_w - 12.0).max(20.0);
            let track = Rect::new(cx - w * 0.5, y - 2.0, w, 4.0);
            c.fill_rounded_rect(track, 2.0, theme.track);
            let frac = (cur as f32 + 1.0) / n as f32;
            let fill = Rect::new(track.x, track.y, (w * frac).max(4.0), 4.0);
            c.fill_rounded_rect(fill, 2.0, accent);
            return;
        }
        let step = ((max_w - 8.0) / n as f32).clamp(6.0, 12.0);
        let total = step * (n - 1) as f32;
        let start_x = cx - total * 0.5;
        for i in 0..n {
            let p = Vec2::new(start_x + i as f32 * step, y);
            if i == cur {
                c.fill_circle(p, 3.0, if cur > 0 { accent } else { theme.ink });
            } else {
                c.stroke_circle(p, 2.3, 1.1, theme.rim);
            }
        }
    }
}

impl BoundPiece for CycleButton {
    type Value = usize;
    fn var(&self) -> Var<usize> {
        self.bound.clone()
    }
}

impl Piece for CycleButton {
    fn describe(&self) -> crate::describe::Description {
        let state = self.states.get(self.bound.get()).cloned().unwrap_or_default();
        crate::describe::Description::new(crate::describe::Role::Button, self.title.clone()).value(state).clickable()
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

    fn is_stackable(&self) -> bool {
        true
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(108.0, 96.0),
            Fold::Compact => Vec2::new(74.0, 48.0),
            Fold::Spine => Vec2::new(26.0, 26.0),
            Fold::Pip => Vec2::new(12.0, 12.0),
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, _fold: Fold) -> Touch {
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                let n = self.states.len().max(1);
                let next = (self.state() + 1) % n;
                self.bound.set(next);
                self.smooth.target = next as f32;
                self.pressed = true;
                self.flash.trigger();
                Touch::CHANGED
            }
            Event::PointerUp(_) if self.pressed => {
                self.pressed = false;
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn next_frame_in(&self) -> f32 {
        if !self.smooth.is_settled() || !self.flash.is_settled() {
            0.0
        } else if self.states.len() > 1 && self.state() > 0 && (self.glyph.is_some() || !self.state_glyphs.is_empty()) {
            // An "on" glyph wiggles: decorative, frozen when the window loses focus.
            crate::motion::BREATH_FRAME
        } else {
            f32::INFINITY
        }
    }

    fn step(&mut self, dt: f32) {
        self.sync_labels();
        let cur = self.state();
        self.smooth.target = cur as f32;
        self.smooth.step(dt);
        self.flash.step(dt);
        self.t += dt;
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let cur = self.state();
        let active = cur > 0;
        let accent = self.accent_rgba(theme);
        let mut bg = if active { theme.sheet } else { theme.spine };
        if active {
            for i in 0..3 {
                bg[i] = bg[i] + (accent[i] - bg[i]) * 0.08;
            }
        }
        if self.flash.level > 0.0 {
            let k = self.flash.level * 0.35;
            for i in 0..3 {
                bg[i] = bg[i] + (accent[i] - bg[i]) * k;
            }
        }
        let rim = if self.pressed || active { accent } else { theme.rim };

        match fold {
            Fold::Open | Fold::Compact => {
                let rad = if fold == Fold::Open { 9.0 } else { 7.0 };
                c.fill_rounded_rect(rect, rad, bg);
                c.stroke_rounded_rect(rect, rad, if active { 1.6 } else { 1.2 }, rim);

                if rect.h >= 72.0 {
                    // Without a glyph there's room for the title even when short: a bare "Normal" says nothing.
                    let show_title = rect.h >= 84.0 || self.active_glyph(cur).is_none();
                    let top_y = if show_title {
                        c.text(
                            FontRole::Ui,
                            &self.title,
                            Vec2::new(rect.center().x, rect.y + 15.0),
                            TEXT_LARGE,
                            theme.ink_muted,
                            Align::Center,
                        );
                        rect.y + 26.0
                    } else {
                        rect.y + 6.0
                    };

                    let bottom_reserved = 34.0;
                    let avail_h = (rect.bottom() - bottom_reserved - top_y).max(20.0);
                    if let Some(draw_glyph) = self.active_glyph(cur) {
                        let g_sz = (rect.w - 18.0).min(avail_h).clamp(24.0, 68.0);
                        let g_cy = top_y + avail_h * 0.5;
                        let g_rect = Rect::new(
                            rect.center().x - g_sz * 0.5,
                            g_cy - g_sz * 0.5,
                            g_sz,
                            g_sz,
                        );
                        let ctx = GlyphCtx {
                            rect: g_rect,
                            state: cur,
                            states: self.states.len(),
                            smooth: self.smooth.value,
                            t: self.t,
                            flash: self.flash.level,
                            theme,
                            accent,
                        };
                        draw_glyph(c, &ctx);
                    }

                    c.text(
                        FontRole::Mono,
                        self.state_label(),
                        Vec2::new(rect.center().x, rect.bottom() - 22.0),
                        TEXT_NORMAL,
                        if active { accent } else { theme.ink },
                        Align::Center,
                    );
                    self.draw_pips(
                        c,
                        rect.center().x,
                        rect.bottom() - 8.5,
                        rect.w - 16.0,
                        accent,
                        theme,
                    );
                } else {
                    let inner_h = (rect.h - 11.0).max(16.0);
                    if let Some(draw_glyph) = self.active_glyph(cur) {
                        let g_sz = (inner_h - 4.0).clamp(16.0, 30.0);
                        let g_rect = Rect::new(
                            rect.x + 6.0,
                            rect.y + (inner_h - g_sz) * 0.5 + 1.0,
                            g_sz,
                            g_sz,
                        );
                        let ctx = GlyphCtx {
                            rect: g_rect,
                            state: cur,
                            states: self.states.len(),
                            smooth: self.smooth.value,
                            t: self.t,
                            flash: self.flash.level,
                            theme,
                            accent,
                        };
                        draw_glyph(c, &ctx);
                        let tx = g_rect.right() + 4.0;
                        let rem_w = (rect.right() - tx - 4.0).max(8.0);
                        if rem_w >= 26.0 {
                            c.text(
                                FontRole::Mono,
                                self.state_label(),
                                Vec2::new(tx + rem_w * 0.5, rect.y + inner_h * 0.5 + 1.0),
                                TEXT_NORMAL,
                                if active { accent } else { theme.ink },
                                Align::Center,
                            );
                        }
                    } else {
                        // Short and glyph-less: the title on the left, the state on the right, when they both fit.
                        let ink = if active { accent } else { theme.ink };
                        let y = rect.y + inner_h * 0.5 + 1.0;
                        let title_w = c.measure_text(FontRole::Ui, &self.title, TEXT_NORMAL).x;
                        let state_w = c.measure_text(FontRole::Mono, self.state_label(), TEXT_NORMAL).x;
                        if rect.w >= title_w + state_w + 34.0 {
                            c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 12.0, y), TEXT_NORMAL, theme.ink_muted, Align::Left);
                            c.text(FontRole::Mono, self.state_label(), Vec2::new(rect.right() - 12.0, y), TEXT_NORMAL, ink, Align::Right);
                        } else {
                            c.text(FontRole::Mono, self.state_label(), Vec2::new(rect.center().x, y), TEXT_NORMAL, ink, Align::Center);
                        }
                    }
                    self.draw_pips(
                        c,
                        rect.center().x,
                        rect.bottom() - 6.0,
                        rect.w - 10.0,
                        accent,
                        theme,
                    );
                }
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, bg);
                c.stroke_rounded_rect(rect, 5.0, 1.1, rim);
                if let Some(draw_glyph) = self.active_glyph(cur) {
                    let ctx = GlyphCtx {
                        rect: rect.inset(4.0, 4.0),
                        state: cur,
                        states: self.states.len(),
                        smooth: self.smooth.value,
                        t: self.t,
                        flash: self.flash.level,
                        theme,
                        accent,
                    };
                    draw_glyph(c, &ctx);
                } else {
                    let first: String = self.state_label().chars().take(1).collect();
                    c.text(FontRole::Mono, &first, rect.center(), TEXT_NORMAL, if active { accent } else { theme.ink }, Align::Center);
                }
                if active {
                    c.fill_circle(Vec2::new(rect.right() - 5.0, rect.y + 5.0), 2.5, accent);
                }
            }
            Fold::Pip => {
                c.fill_circle(
                    rect.center(),
                    (rect.min_dim() * 0.42).max(2.5),
                    if active { accent } else { theme.ink_muted },
                );
            }
        }
    }
}

pub struct Label {
    pub text: String,
    pub role: FontRole,
    pub color: Option<Var<[f32; 3]>>,
}

impl Label {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), role: FontRole::Ui, color: None }
    }

    pub fn mono(text: impl Into<String>) -> Self {
        Self { text: text.into(), role: FontRole::Mono, color: None }
    }

    /// Bind this label's font colour to a live `Var<[f32; 3]>` (e.g. from a `ColorWheel` or `TShirtPalette`).
    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }
}

impl Piece for Label {
    fn describe(&self) -> crate::describe::Description {
        crate::describe::Description::new(crate::describe::Role::Label, self.text.clone())
    }

    fn title(&self) -> &str {
        &self.text
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(120.0, 32.0),
            Fold::Compact => Vec2::new(72.0, 24.0),
            Fold::Spine => Vec2::new(24.0, 24.0),
            Fold::Pip => Vec2::new(8.0, 8.0),
        }
    }

    fn input(&mut self, _ev: &Event, _rect: Rect, _fold: Fold) -> Touch {
        Touch::NONE
    }

    fn step(&mut self, _dt: f32) {}

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let ink = self
            .color
            .as_ref()
            .map(|v| {
                let [r, g, b] = v.get();
                [r, g, b, 1.0]
            })
            .unwrap_or(theme.ink);
        match fold {
            Fold::Open | Fold::Compact => {
                c.text(
                    self.role,
                    &self.text,
                    rect.center(),
                    TEXT_NORMAL,
                    ink,
                    Align::Center,
                );
            }
            Fold::Spine | Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.3).max(2.0), ink);
            }
        }
    }
}
