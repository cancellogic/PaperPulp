//! Industrial & instrumentation hardware switches:
//! - `WaferSwitch`: multi-position rotary wafer detent selector (replaces dropdowns)
//! - `GuardSwitch`: hinged flip-up translucent red safety guard over a heavy toggle
//! - `LockoutSwitch`: industrial LOTO disconnect switch with physical brass padlock & red tag

use std::f32::consts::{FRAC_PI_2, PI};

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::glyph;
use crate::motion::{Impulse, Spring};
use crate::pages::menu_star;
use crate::piece::{BoundPiece, Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::text::{Align, FontRole};
use crate::var::Var;
use crate::text_size::{TEXT_LARGE, TEXT_SMALL};

// ============================================================================
// 1c. WaferSwitch — Rotary Wafer Multi-Position Detent Selector
// ============================================================================

/// Multi-position rotary wafer selector switch (`Var<usize>`), showing all
/// positions simultaneously around a brass-detent arc instead of hiding them in a dropdown.
pub struct WaferSwitch {
    title: String,
    positions: Vec<String>,
    index: Var<usize>,
    angle: Spring,
    on_change: Option<Box<dyn FnMut(usize)>>,
}

impl WaferSwitch {
    pub fn new<I, S>(title: impl Into<String>, positions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut pos: Vec<String> = positions.into_iter().map(Into::into).collect();
        if pos.is_empty() {
            pos.push("OFF".into());
        }
        let a0 = Self::angle_for(0, pos.len());
        Self {
            title: title.into(),
            positions: pos,
            index: Var::new(0),
            angle: Spring::snappy(a0),
            on_change: None,
        }
    }

    pub fn with_initial(mut self, idx: usize) -> Self {
        let clamped = idx.min(self.positions.len().saturating_sub(1));
        self.index.set(clamped);
        self.angle = Spring::snappy(Self::angle_for(clamped, self.positions.len()));
        self
    }

    /// Optional beginner-friendly callback invoked whenever the wafer position changes.
    pub fn on_change(mut self, f: impl FnMut(usize) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn current_label(&self) -> &str {
        let i = self.index.get().min(self.positions.len() - 1);
        &self.positions[i]
    }

    fn angle_for(idx: usize, count: usize) -> f32 {
        if count <= 1 {
            return -FRAC_PI_2;
        }
        // 210° top arc: -195° (left-low) through -90° (top) to +15° (right-low)
        let start = -PI * 1.08;
        let sweep = PI * 1.16;
        start + (idx as f32 / (count - 1) as f32) * sweep
    }

    fn polar(c: Vec2, a: f32, r: f32) -> Vec2 {
        Vec2::new(c.x + a.cos() * r, c.y + a.sin() * r)
    }

    fn select(&mut self, next: usize) -> bool {
        let clamped = next.min(self.positions.len() - 1);
        if self.index.get() != clamped {
            self.index.set(clamped);
            self.angle.set_target(Self::angle_for(clamped, self.positions.len()));
            if let Some(cb) = &mut self.on_change {
                cb(clamped);
            }
            true
        } else {
            false
        }
    }

    fn dial_geom(rect: Rect) -> (Vec2, f32) {
        let top = 22.0;
        let h = (rect.h - top - 16.0).max(20.0);
        let w = (rect.w - 16.0).max(20.0);
        let r = (w.min(h) * 0.44).max(12.0);
        let center = Vec2::new(rect.center().x, rect.y + top + h * 0.56);
        (center, r)
    }
}

impl BoundPiece for WaferSwitch {
    type Value = usize;
    fn var(&self) -> Var<usize> {
        self.index.clone()
    }
}

impl Piece for WaferSwitch {
    fn wordiness(&self) -> f32 {
        0.6 // mostly drawing sized to itself: only the title row grows with the reader's text
    }

    fn describe(&self) -> crate::describe::Description {
        let i = self.index.get();
        let pos = self.positions.get(i).cloned().unwrap_or_default();
        let last = self.positions.len().saturating_sub(1);
        crate::describe::Description::new(crate::describe::Role::Slider, self.title.clone()).value(pos).numeric(i as f64, 0.0, last as f64, 1.0).steppable()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        "dial"
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(178.0, 168.0),
            Fold::Compact => Vec2::new(112.0, 104.0),
            Fold::Spine => Vec2::new(32.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        if self.index.get() == 0 { theme.ink_muted } else { theme.accent }
    }

    fn key(&mut self, key: Key, _rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        let n = self.positions.len();
        let cur = self.index.get().min(n - 1);
        let next = match key {
            Key::Space | Key::Enter => (cur + 1) % n,
            Key::Right | Key::Up | Key::Char('+' | '=') => (cur + 1).min(n - 1),
            Key::Left | Key::Down | Key::Char('-' | '_') => cur.saturating_sub(1),
            _ => return Touch::NONE,
        };
        if self.select(next) { Touch::CHANGED } else { Touch::CONSUMED }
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
        let (center, r) = Self::dial_geom(rect);
        let n = self.positions.len();
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                // Click near any position detent/label jumps straight to it; click center knob steps next.
                let d = p.dist(center);
                if d <= r * 0.48 {
                    let next = (self.index.get() + 1) % n;
                    self.select(next);
                    return Touch::CHANGED;
                }
                let mut best = 0usize;
                let mut best_d = f32::INFINITY;
                for i in 0..n {
                    let a = Self::angle_for(i, n);
                    let pip = Self::polar(center, a, r * 0.92);
                    let dist = p.dist(pip);
                    if dist < best_d {
                        best_d = dist;
                        best = i;
                    }
                }
                self.select(best);
                Touch::CHANGED
            }
            Event::Scroll(p, dy) if rect.contains(p) => {
                let cur = self.index.get().min(n - 1);
                let next = if dy > 0.0 { cur.saturating_sub(1) } else { (cur + 1).min(n - 1) };
                if self.select(next) { Touch::CHANGED } else { Touch::CONSUMED }
            }
            _ => Touch::NONE,
        }
    }

    fn step(&mut self, dt: f32) {
        let cur = self.index.get().min(self.positions.len() - 1);
        self.angle.set_target(Self::angle_for(cur, self.positions.len()));
        self.angle.step(dt);
    }

    fn next_frame_in(&self) -> f32 {
        if self.angle.is_settled() { f32::INFINITY } else { 0.0 }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let n = self.positions.len();
        let cur = self.index.get().min(n - 1);
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), self.indicator_color(theme));
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, theme.rim);
                c.fill_circle(rect.center(), 9.0, theme.track);
                c.stroke_circle(rect.center(), 9.0, 1.0, theme.brass);
                let a = self.angle.value;
                c.stroke_line(rect.center(), Self::polar(rect.center(), a, 7.5), 2.0, theme.accent);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                c.stroke_rounded_rect(rect, theme.radius, 1.2, theme.rim);
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 10.0, rect.y + 14.0), TEXT_LARGE, theme.accent, Align::Left);
                c.text(FontRole::Mono, &self.positions[cur], Vec2::new(rect.right() - 10.0, rect.y + 14.0), TEXT_SMALL, theme.brass, Align::Right);

                let (center, r) = Self::dial_geom(rect);
                // Detent pips + labels around the arc
                for i in 0..n {
                    let a = Self::angle_for(i, n);
                    let active = i == cur;
                    let pip = Self::polar(center, a, r * 0.72);
                    c.fill_circle(pip, if active { 3.4 } else { 2.2 }, if active { theme.accent } else { theme.rim });
                    if matches!(fold, Fold::Open) || r >= 34.0 {
                        let lp = Self::polar(center, a, r * 1.06);
                        let sz = TEXT_SMALL;
                        c.text(
                            FontRole::Mono,
                            &self.positions[i],
                            lp,
                            sz,
                            if active { theme.ink } else { theme.ink_muted },
                            Align::Center,
                        );
                    }
                }

                // Knurled bakelite wafer knob + white chicken-head pointer bar
                let kr = r * 0.52;
                c.fill_circle(center, kr + 2.0, [0.06, 0.06, 0.08, 0.9]);
                c.fill_circle(center, kr, [0.18, 0.19, 0.22, 1.0]);
                c.stroke_circle(center, kr, 1.3, theme.brass);
                let a = self.angle.value;
                c.stroke_line(
                    Self::polar(center, a + PI, kr * 0.55),
                    Self::polar(center, a, kr * 0.85),
                    (kr * 0.26).clamp(3.2, 6.0),
                    [0.28, 0.29, 0.33, 1.0],
                );
                c.stroke_line(
                    center,
                    Self::polar(center, a, kr * 0.84),
                    (kr * 0.12).clamp(1.8, 3.0),
                    [0.96, 0.94, 0.88, 1.0],
                );
                c.fill_circle(center, (kr * 0.18).max(2.5), theme.brass);
            }
        }
    }
}

// ============================================================================
// 1d. GuardSwitch — Flip-Up Missile / Aviation Safety Cover Toggle
// ============================================================================

/// Heavy toggle switch under a spring-hinged translucent red safety cover.
/// First click flips the guard open; second click toggles the switch; closing the guard
/// optionally snaps the switch safely OFF (`auto_off = true` by default).
pub struct GuardSwitch {
    title: String,
    state: Var<bool>,
    guard_open: Var<bool>,
    auto_off: bool,
    cover_anim: Spring,
    lever_anim: Spring,
    on_change: Option<Box<dyn FnMut(bool)>>,
}

impl GuardSwitch {
    pub fn new(title: impl Into<String>, initial: bool) -> Self {
        let init_f = if initial { 1.0 } else { 0.0 };
        Self {
            title: title.into(),
            state: Var::new(initial),
            guard_open: Var::new(initial),
            auto_off: true,
            cover_anim: Spring::snappy(init_f),
            lever_anim: Spring::snappy(init_f),
            on_change: None,
        }
    }

    pub fn with_auto_off(mut self, yes: bool) -> Self {
        self.auto_off = yes;
        self
    }

    pub fn on_change(mut self, f: impl FnMut(bool) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn is_guard_open(&self) -> bool {
        self.guard_open.get()
    }

    fn set_state(&mut self, next: bool) {
        if self.state.get() != next {
            self.state.set(next);
            self.lever_anim.set_target(if next { 1.0 } else { 0.0 });
            if let Some(cb) = &mut self.on_change {
                cb(next);
            }
        }
    }

    fn close_guard(&mut self) {
        self.guard_open.set(false);
        self.cover_anim.set_target(0.0);
        if self.auto_off {
            self.set_state(false);
        }
    }
}

impl BoundPiece for GuardSwitch {
    type Value = bool;
    fn var(&self) -> Var<bool> {
        self.state.clone()
    }
}

impl Piece for GuardSwitch {
    fn describe(&self) -> crate::describe::Description {
        let guard = if self.guard_open.get() { "guard open" } else { "guard closed" };
        crate::describe::Description::new(crate::describe::Role::Switch, self.title.clone()).toggled(self.state.get()).value(guard).clickable()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        "control"
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(118.0, 96.0),
            Fold::Compact => Vec2::new(86.0, 68.0),
            Fold::Spine => Vec2::new(30.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        if self.state.get() {
            [0.95, 0.24, 0.18, 1.0]
        } else if self.guard_open.get() {
            [0.95, 0.72, 0.18, 1.0]
        } else {
            [0.52, 0.16, 0.14, 1.0]
        }
    }

    fn key(&mut self, key: Key, _rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        match key {
            Key::Space | Key::Enter => {
                if !self.guard_open.get() {
                    self.guard_open.set(true);
                    self.cover_anim.set_target(1.0);
                } else {
                    let next = !self.state.get();
                    self.set_state(next);
                }
                Touch::CHANGED
            }
            Key::Escape if self.guard_open.get() => {
                self.close_guard();
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if !rect.contains(p) {
                return Touch::NONE;
            }
            if matches!(fold, Fold::Spine | Fold::Pip) {
                return Touch::UNFOLD;
            }
            if !self.guard_open.get() {
                // First click flips the red safety guard up; switch cannot accidentally fire.
                self.guard_open.set(true);
                self.cover_anim.set_target(1.0);
                return Touch::CHANGED;
            }
            // Clicking the top hinge lip closes the guard (and snaps OFF if auto_off).
            let hinge_zone = Rect::new(rect.x, rect.y + 18.0, rect.w, 18.0);
            if hinge_zone.contains(p) {
                self.close_guard();
                return Touch::CHANGED;
            }
            let next = !self.state.get();
            self.set_state(next);
            return Touch::CHANGED;
        }
        Touch::NONE
    }

    fn step(&mut self, dt: f32) {
        self.cover_anim.set_target(if self.guard_open.get() { 1.0 } else { 0.0 });
        self.lever_anim.set_target(if self.state.get() { 1.0 } else { 0.0 });
        self.cover_anim.step(dt);
        self.lever_anim.step(dt);
    }

    fn next_frame_in(&self) -> f32 {
        if self.cover_anim.is_settled() && self.lever_anim.is_settled() {
            f32::INFINITY
        } else {
            0.0
        }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let armed = self.state.get();
        let open = self.cover_anim.value.clamp(0.0, 1.0);
        let lever = self.lever_anim.value.clamp(0.0, 1.0);
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), self.indicator_color(theme));
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, self.indicator_color(theme));
                let box_r = rect.inset(6.0, 10.0);
                c.fill_rounded_rect(box_r, 3.0, [0.80, 0.16, 0.14, 0.85]);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                let rim_col = if armed {
                    [0.95, 0.24, 0.18, 1.0]
                } else if open > 0.5 {
                    [0.95, 0.72, 0.18, 1.0]
                } else {
                    theme.rim
                };
                c.stroke_rounded_rect(rect, theme.radius, if armed { 1.8 } else { 1.2 }, rim_col);
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.center().x, rect.y + 12.0), TEXT_LARGE, theme.accent, Align::Center);

                let bay_w = (rect.w * 0.52).clamp(32.0, 66.0);
                let bay_h = (rect.h - 50.0).clamp(26.0, 82.0);
                let bay_y = rect.y + 24.0 + ((rect.h - 48.0) - bay_h).max(0.0) * 0.5;
                let bay = Rect::new(rect.center().x - bay_w * 0.5, bay_y, bay_w, bay_h);
                // Caution collar + recessed switch well
                c.fill_rounded_rect(bay, 4.0, [0.12, 0.13, 0.16, 1.0]);
                c.stroke_rounded_rect(bay, 4.0, 1.2, [0.92, 0.72, 0.14, 0.8]);

                // Metallic toggle bat underneath
                let pivot = bay.center();
                let tip_y = pivot.y + (0.5 - lever) * (bay.h * 0.56);
                c.fill_circle(pivot, 5.0, [0.46, 0.48, 0.52, 1.0]);
                c.stroke_line(pivot, Vec2::new(pivot.x, tip_y), 4.2, [0.82, 0.84, 0.88, 1.0]);
                c.fill_circle(Vec2::new(pivot.x, tip_y), 4.0, if armed { [0.98, 0.30, 0.22, 1.0] } else { [0.76, 0.78, 0.82, 1.0] });

                // Hinged translucent red safety cover (flips upward as `open` goes 0 -> 1)
                let hinge_y = bay.y - 2.0;
                let cover_h = bay.h * (1.0 - 0.80 * open);
                let cover_r = Rect::new(bay.x - 2.0, hinge_y, bay.w + 4.0, cover_h.max(7.0));
                c.fill_rounded_rect(cover_r, 4.0, [0.86, 0.14, 0.12, 0.82 - 0.15 * open]);
                c.stroke_rounded_rect(cover_r, 4.0, 1.3, [0.98, 0.42, 0.36, 0.92]);
                // Hinge pin
                c.stroke_line(Vec2::new(cover_r.x + 3.0, hinge_y + 2.0), Vec2::new(cover_r.right() - 3.0, hinge_y + 2.0), 2.0, theme.brass);

                let status = if armed {
                    "ARMED"
                } else if open > 0.5 {
                    "OPEN"
                } else {
                    "GUARDED"
                };
                c.text(FontRole::Mono, status, Vec2::new(rect.center().x, rect.bottom() - 9.0), TEXT_SMALL, rim_col, Align::Center);
            }
        }
    }
}

// ============================================================================
// 1d (bonus). LockoutSwitch — Industrial LOTO Padlock Disconnect Switch
// ============================================================================

const CMD_LOTO_TOGGLE: &str = "loto.toggle_lock";

/// Industrial Lockout/Tagout (LOTO) switch with a physical brass padlock & red tag.
/// While locked out, throwing the lever is physically blocked (clicking jiggles the lock).
/// Unlock or re-lock via the padlock badge, the `★` star menu, or programmatically via `locked_var()`.
pub struct LockoutSwitch {
    title: String,
    state: Var<bool>,
    locked: Var<bool>,
    lever: Spring,
    shackle: Spring,
    jiggle: Impulse,
    menu: RadialVar,
    menu_request: Option<RadialRequest>,
    on_change: Option<Box<dyn FnMut(bool)>>,
}

impl LockoutSwitch {
    pub fn new(title: impl Into<String>, initial: bool) -> Self {
        Self {
            title: title.into(),
            state: Var::new(initial),
            locked: Var::new(true),
            lever: Spring::snappy(if initial { 1.0 } else { 0.0 }),
            shackle: Spring::snappy(1.0),
            jiggle: Impulse::new(8.0),
            menu: RadialVar::new(),
            menu_request: None,
            on_change: None,
        }
    }

    pub fn with_locked(mut self, locked: bool) -> Self {
        self.locked.set(locked);
        self.shackle = Spring::snappy(if locked { 1.0 } else { 0.0 });
        self
    }

    pub fn locked_var(&self) -> Var<bool> {
        self.locked.clone()
    }

    pub fn is_locked(&self) -> bool {
        self.locked.get()
    }

    pub fn on_change(mut self, f: impl FnMut(bool) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn star_at(rect: Rect) -> Vec2 {
        Vec2::new(rect.right() - 14.0, rect.y + 13.0)
    }

    fn padlock_rect(rect: Rect) -> Rect {
        Rect::new(rect.right() - 28.0, rect.bottom() - 32.0, 22.0, 24.0)
    }

    fn open_menu(&mut self, at: Vec2) {
        let label = if self.locked.get() { "Remove lock" } else { "Lock out" };
        let nodes = vec![RadialNode::leaf(label, CMD_LOTO_TOGGLE).with_glyph(glyph::lock)];
        self.menu_request = Some(RadialRequest {
            anchor: at,
            title: self.title.clone(),
            nodes,
            target: self.menu.clone(),
        });
    }

    fn toggle_lock(&mut self) {
        let next = !self.locked.get();
        self.locked.set(next);
        self.shackle.set_target(if next { 1.0 } else { 0.0 });
    }

    fn try_throw(&mut self) -> bool {
        if self.locked.get() {
            self.jiggle.trigger();
            return false;
        }
        let next = !self.state.get();
        self.state.set(next);
        self.lever.set_target(if next { 1.0 } else { 0.0 });
        if let Some(cb) = &mut self.on_change {
            cb(next);
        }
        true
    }
}

impl BoundPiece for LockoutSwitch {
    type Value = bool;
    fn var(&self) -> Var<bool> {
        self.state.clone()
    }
}

impl Piece for LockoutSwitch {
    fn describe(&self) -> crate::describe::Description {
        let lock = if self.locked.get() { "locked out" } else { "unlocked" };
        crate::describe::Description::new(crate::describe::Role::Switch, self.title.clone()).toggled(self.state.get()).value(lock).clickable()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn stack_kind(&self) -> &'static str {
        "control"
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(136.0, 96.0),
            Fold::Compact => Vec2::new(96.0, 68.0),
            Fold::Spine => Vec2::new(30.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn indicator_color(&self, _theme: &Theme) -> [f32; 4] {
        if self.locked.get() {
            [0.92, 0.24, 0.20, 1.0]
        } else if self.state.get() {
            [0.24, 0.84, 0.44, 1.0]
        } else {
            [0.52, 0.56, 0.62, 1.0]
        }
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.menu_request.take()
    }

    fn key(&mut self, key: Key, rect: Rect, fold: Fold) -> Touch {
        if matches!(fold, Fold::Spine | Fold::Pip) {
            return if matches!(key, Key::Enter | Key::Space) { Touch::UNFOLD } else { Touch::NONE };
        }
        match key {
            Key::Space | Key::Enter => {
                self.try_throw();
                Touch::CHANGED
            }
            Key::Char('l' | 'L') => {
                self.toggle_lock();
                Touch::CHANGED
            }
            Key::Char('m' | 'M') => {
                self.open_menu(Self::star_at(rect));
                Touch::CONSUMED
            }
            _ => Touch::NONE,
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if !rect.contains(p) {
                return Touch::NONE;
            }
            if matches!(fold, Fold::Spine | Fold::Pip) {
                return Touch::UNFOLD;
            }
            if p.dist(Self::star_at(rect)) <= 12.0 {
                self.open_menu(p);
                return Touch::CONSUMED;
            }
            if Self::padlock_rect(rect).contains(p) {
                self.toggle_lock();
                return Touch::CHANGED;
            }
            self.try_throw();
            return Touch::CHANGED;
        }
        Touch::NONE
    }

    fn step(&mut self, dt: f32) {
        while let Some(cmd) = self.menu.take() {
            if cmd == CMD_LOTO_TOGGLE {
                self.toggle_lock();
            }
        }
        self.lever.set_target(if self.state.get() { 1.0 } else { 0.0 });
        self.shackle.set_target(if self.locked.get() { 1.0 } else { 0.0 });
        self.lever.step(dt);
        self.shackle.step(dt);
        self.jiggle.step(dt);
    }

    fn next_frame_in(&self) -> f32 {
        if self.lever.is_settled() && self.shackle.is_settled() && self.jiggle.is_settled() {
            f32::INFINITY
        } else {
            0.0
        }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let on = self.state.get();
        let locked = self.locked.get();
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), self.indicator_color(theme));
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 6.0, theme.spine);
                c.stroke_rounded_rect(rect, 6.0, 1.1, self.indicator_color(theme));
                c.fill_rounded_rect(rect.inset(8.0, 12.0), 2.0, theme.brass);
            }
            Fold::Compact | Fold::Open => {
                c.fill_rounded_rect(rect, theme.radius, theme.sheet);
                let rim = if locked { [0.92, 0.24, 0.20, 1.0] } else if on { [0.24, 0.84, 0.44, 1.0] } else { theme.rim };
                c.stroke_rounded_rect(rect, theme.radius, if locked || on { 1.7 } else { 1.2 }, rim);
                c.text(FontRole::Ui, &self.title, Vec2::new(rect.x + 10.0, rect.y + 13.0), TEXT_LARGE, theme.accent, Align::Left);
                menu_star(c, Self::star_at(rect), theme.ink);

                // Heavy disconnect lever box (vertically centered in the panel)
                let well_h = (rect.h - 54.0).clamp(26.0, 74.0);
                let well_y = rect.y + 26.0 + ((rect.h - 52.0) - well_h).max(0.0) * 0.5;
                let well = Rect::new(rect.x + 12.0, well_y, (rect.w - 46.0).max(24.0), well_h);
                c.fill_rounded_rect(well, 4.0, theme.desk);
                c.stroke_rounded_rect(well, 4.0, 1.1, theme.rim);
                let t = self.lever.value.clamp(0.0, 1.0);
                let bar_h = (well.h * 0.36).clamp(8.0, 16.0);
                let bar_y = well.bottom() - bar_h - 3.0 - t * (well.h - bar_h - 6.0);
                let handle = Rect::new(well.x + 4.0, bar_y, (well.w - 8.0).max(12.0), bar_h);
                c.fill_rounded_rect(handle, 3.0, if on { [0.24, 0.82, 0.42, 1.0] } else { [0.56, 0.58, 0.62, 1.0] });
                // The family's LED, a pilot light under the well: lit while energized, following the lever.
                let pilot = Rect::new(well.x + 2.0, well.bottom() + 3.0, well.w - 4.0, (well.h * 0.06).max(2.0));
                if pilot.bottom() <= rect.bottom() - 16.0 {
                    crate::widgets::controls::led_bar(c, pilot, t);
                }
                c.text(
                    FontRole::Mono,
                    if on { "ON" } else { "OFF" },
                    handle.center(),
                    TEXT_SMALL,
                    [0.08, 0.09, 0.11, 1.0],
                    Align::Center,
                );

                // Physical brass padlock & red LOTO tag (jiggles if clicked while locked)
                let shake = (self.jiggle.level * 16.0).sin() * self.jiggle.level * 3.0;
                let pr = Self::padlock_rect(rect);
                let shackle_lift = (1.0 - self.shackle.value.clamp(0.0, 1.0)) * 5.0;
                let body = Rect::new(pr.x + 3.0 + shake, pr.y + 9.0, 16.0, 13.0);
                let sc = Vec2::new(body.center().x, body.y - shackle_lift);
                c.stroke_circle(sc, 5.2, 2.0, [0.80, 0.82, 0.86, 1.0]);
                c.fill_rounded_rect(body, 2.5, if locked { [0.90, 0.22, 0.18, 1.0] } else { theme.brass });
                c.stroke_rounded_rect(body, 2.5, 1.0, [0.12, 0.10, 0.08, 0.9]);
                c.fill_circle(body.center(), 1.8, [0.12, 0.10, 0.08, 1.0]);

                let status = if locked { "LOCKED OUT" } else if on { "ENERGIZED" } else { "SAFE / OFF" };
                c.text(FontRole::Mono, status, Vec2::new(rect.x + 12.0, rect.bottom() - 8.0), TEXT_SMALL, rim, Align::Left);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Desk;
    use crate::testkit::assert_scrunch_safe;

    #[test]
    fn wafer_guard_and_lockout_switches_work_and_scrunch_safely() {
        let mut w = WaferSwitch::new("Mode", ["OFF", "MAN", "AUTO", "CAL"]);
        let wv = w.var();
        let rect = Rect::new(0.0, 0.0, 178.0, 168.0);
        w.key(Key::Right, rect, Fold::Open);
        assert_eq!(wv.get(), 1);
        assert_eq!(w.current_label(), "MAN");

        // GuardSwitch: first click opens cover without arming; second click arms; Esc closes & snaps OFF
        let mut g = GuardSwitch::new("Purge", false);
        let gv = g.var();
        let grect = Rect::new(0.0, 0.0, 118.0, 96.0);
        g.input(&Event::PointerDown(grect.center()), grect, Fold::Open);
        assert!(g.is_guard_open() && !gv.get(), "first click opens guard without firing");
        g.input(&Event::PointerDown(grect.center()), grect, Fold::Open);
        assert!(gv.get(), "second click arms switch");
        g.key(Key::Escape, grect, Fold::Open);
        assert!(!g.is_guard_open() && !gv.get(), "closing guard snaps auto_off switch OFF");

        // LockoutSwitch: blocked while locked, throws once padlock clicked
        let mut l = LockoutSwitch::new("Main", false);
        let lv = l.var();
        let lrect = Rect::new(0.0, 0.0, 136.0, 96.0);
        l.input(&Event::PointerDown(Vec2::new(30.0, 48.0)), lrect, Fold::Open);
        assert!(!lv.get(), "locked out switch cannot throw");
        l.input(&Event::PointerDown(LockoutSwitch::padlock_rect(lrect).center()), lrect, Fold::Open);
        assert!(!l.is_locked());
        l.input(&Event::PointerDown(Vec2::new(30.0, 48.0)), lrect, Fold::Open);
        assert!(lv.get(), "unlocked switch throws");

        let mut desk = Desk::new();
        desk.add(w);
        desk.add(g);
        desk.add(l);
        assert_scrunch_safe(&mut desk);
    }
}
