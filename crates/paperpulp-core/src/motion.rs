//! Interruptible analogue motion primitives ("touch wins" — never blocks input).

use std::cell::Cell;

thread_local! {
    static REDUCE_MOTION: Cell<bool> = const { Cell::new(false) };
}

/// The reader asked for less motion (a user preference): springs arrive at once, nothing breathes, and alarms glow
/// steadily instead of flashing. Held for the UI thread (like `var::changes`), so every piece there honours it
/// without being told.
pub fn reduce_motion() -> bool {
    REDUCE_MOTION.with(Cell::get)
}

pub fn set_reduce_motion(on: bool) {
    REDUCE_MOTION.with(|r| r.set(on));
}

/// Frame interval for "breathing" hints (tabs, hub glyphs): a gentle 6 fps is plenty for a hint
/// that something opens or closes, and keeps an otherwise idle desk from redrawing at full rate.
pub const BREATH_FRAME: f32 = 1.0 / 6.0;

/// Critically damped (or gently underdamped) spring for continuous physical UI motion.
/// Changing `target` mid-flight bends smoothly without resetting or locking input.
#[derive(Copy, Clone, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub vel: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring {
    /// Snappy, critically-damped analogue spring (~120ms settle, zero overshoot).
    pub fn snappy(initial: f32) -> Self {
        let stiffness = 360.0_f32;
        let damping = 2.0 * stiffness.sqrt();
        Self { value: initial, target: initial, vel: 0.0, stiffness, damping }
    }

    /// Gently lively spring with subtle physical settle (good for dial needles & folds).
    pub fn tactile(initial: f32) -> Self {
        let stiffness = 280.0_f32;
        let damping = 1.85 * stiffness.sqrt();
        Self { value: initial, target: initial, vel: 0.0, stiffness, damping }
    }

    #[inline]
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Immediate 1:1 snap (used when the user's hand directly grabs a control).
    #[inline]
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.vel = 0.0;
    }

    pub fn step(&mut self, dt: f32) {
        if reduce_motion() {
            self.value = self.target;
            self.vel = 0.0;
            return;
        }
        let dt = dt.clamp(0.0, 0.05);
        if dt == 0.0 {
            return;
        }
        // Substep once for rock-solid stability even at 20 fps on Pi 5.
        let h = dt * 0.5;
        for _ in 0..2 {
            let acc = (self.target - self.value) * self.stiffness - self.vel * self.damping;
            self.vel += acc * h;
            self.value += self.vel * h;
        }
        if (self.target - self.value).abs() < 1e-4 && self.vel.abs() < 1e-3 {
            self.value = self.target;
            self.vel = 0.0;
        }
    }

    #[inline]
    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() < 1e-4 && self.vel.abs() < 1e-3
    }
}

/// Non-blocking visual flourish (e.g. cap press flash, detent click ring).
/// Decays exponentially from 1.0 -> 0.0 and never delays or blocks the next touch.
#[derive(Copy, Clone, Debug, Default)]
pub struct Impulse {
    pub level: f32,
    pub decay: f32,
}

impl Impulse {
    pub const fn new(decay_per_sec: f32) -> Self {
        Self { level: 0.0, decay: decay_per_sec }
    }

    #[inline]
    pub fn trigger(&mut self) {
        self.level = 1.0;
    }

    /// Faded out completely.
    #[inline]
    pub fn is_settled(&self) -> bool {
        self.level == 0.0
    }

    #[inline]
    pub fn step(&mut self, dt: f32) {
        if self.level > 0.0 {
            self.level *= (-self.decay * dt.clamp(0.0, 0.1)).exp();
            if self.level < 1e-3 {
                self.level = 0.0;
            }
        }
    }
}

/// Stepped magnetic detent helper: tracks smoothly while dragged, clicks into nearest notch.
#[derive(Copy, Clone, Debug)]
pub struct Detent {
    pub steps: usize,
    pub index: usize,
    pub visual: Spring,
    pub click: Impulse,
}

impl Detent {
    pub fn new(steps: usize, initial: usize) -> Self {
        let steps = steps.max(2);
        let index = initial.min(steps - 1);
        let norm = index as f32 / (steps - 1) as f32;
        Self {
            steps,
            index,
            visual: Spring::tactile(norm),
            click: Impulse::new(9.0),
        }
    }

    /// Clicked into its notch and the click has faded.
    pub fn is_settled(&self) -> bool {
        self.visual.is_settled() && self.click.is_settled()
    }

    pub fn set_index(&mut self, next: usize) -> bool {
        let next = next.min(self.steps - 1);
        let changed = next != self.index;
        self.index = next;
        self.visual.set_target(self.norm());
        if changed {
            self.click.trigger();
        }
        changed
    }

    /// Direct drag in 0..=1: snaps index immediately on the current frame and tracks tight.
    pub fn drag_norm(&mut self, t: f32) -> bool {
        let t = t.clamp(0.0, 1.0);
        let next = (t * (self.steps - 1) as f32).round() as usize;
        let changed = self.set_index(next);
        // Gently pull visual right toward finger while keeping detent feel.
        self.visual.value = self.visual.value + (t - self.visual.value) * 0.75;
        changed
    }

    #[inline]
    pub fn norm(&self) -> f32 {
        self.index as f32 / (self.steps - 1) as f32
    }

    #[inline]
    pub fn step(&mut self, dt: f32) {
        self.visual.step(dt);
        self.click.step(dt);
    }
}
