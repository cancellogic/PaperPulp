//! Tree-driven radial spoke wheel (`RadialNode`, `RadialWheel`, `RadialTrigger`, `RadialVar`).
//!
//! Click an actionable trigger and a ring of vector glyph spokes blooms right around the pointer.
//! Clicking a branch spoke walks deeper into the Rust tree (with a center back hub to climb up);
//! clicking a leaf spoke triggers its command ID and collapses the wheel smoothly.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::{Arc, Mutex};

use crate::canvas::Canvas;
use crate::geom::{Rect, Vec2};
use crate::glyph::{self, GlyphCtx, GlyphFn};
use crate::text::{Align, FontRole};
use crate::motion::Spring;
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::var::Var;

#[inline]
fn dist(a: Vec2, b: Vec2) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

#[inline]
fn draw_glyph(
    c: &mut dyn Canvas,
    gfn: GlyphFn,
    center: Vec2,
    radius: f32,
    state: usize,
    t: f32,
    flash: f32,
    theme: &Theme,
    accent: [f32; 4],
) {
    let ctx = GlyphCtx {
        rect: Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0),
        state,
        states: 2.max(state + 1),
        smooth: state as f32,
        t,
        flash,
        theme,
        accent,
    };
    gfn(c, &ctx);
}

/// Either a terminal action ID or a nested sub-wheel of child spokes.
#[derive(Clone)]
pub enum RadialAction {
    /// Leaf command: selecting this spoke delivers its ID via `RadialVar::take()`.
    Command(String),
    /// Branch node: selecting this spoke blooms its children as a nested radial wheel.
    Branch(Vec<RadialNode>),
}

/// One node in a Rust radial action tree.
#[derive(Clone)]
pub struct RadialNode {
    pub label: String,
    pub glyph: Option<GlyphFn>,
    pub glyph_state: Option<usize>,
    pub color: Option<[f32; 3]>,
    pub action: RadialAction,
}

impl RadialNode {
    /// Create a leaf command spoke.
    pub fn leaf(label: impl Into<String>, command_id: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            glyph: None,
            glyph_state: None,
            color: None,
            action: RadialAction::Command(command_id.into()),
        }
    }

    /// Create a branch spoke that unfolds a nested wheel of child nodes.
    pub fn branch(label: impl Into<String>, children: Vec<RadialNode>) -> Self {
        Self {
            label: label.into(),
            glyph: None,
            glyph_state: None,
            color: None,
            action: RadialAction::Branch(children),
        }
    }

    pub fn with_glyph(mut self, g: GlyphFn) -> Self {
        self.glyph = Some(g);
        self
    }

    /// Lock a stateful stock glyph (e.g. `glyph::zoom` `0` = `+`, `1` = `-`) to a fixed state.
    pub fn with_glyph_state(mut self, state: usize) -> Self {
        self.glyph_state = Some(state);
        self
    }

    pub fn with_color(mut self, rgb: [f32; 3]) -> Self {
        self.color = Some(rgb);
        self
    }

    pub fn is_branch(&self) -> bool {
        matches!(self.action, RadialAction::Branch(_))
    }
}

/// Pointer travel (px) after opening before a release counts as drag-to-select.
const DRAG_SELECT_MIN: f32 = 8.0;

/// Shared handle returning the command ID picked from a `RadialWheel`.
#[derive(Clone, Default)]
pub struct RadialVar {
    picked: Arc<Mutex<Option<String>>>,
}

impl RadialVar {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a chosen command ID (called internally by `RadialWheel`).
    pub fn send(&self, id: impl Into<String>) {
        if let Ok(mut g) = self.picked.lock() {
            *g = Some(id.into());
        }
    }

    /// Consume the most recently chosen radial command ID, if any.
    pub fn take(&self) -> Option<String> {
        self.picked.lock().ok().and_then(|mut g| g.take())
    }

    /// Peek at the pending command ID without consuming it.
    pub fn peek(&self) -> Option<String> {
        self.picked.lock().ok().and_then(|g| g.clone())
    }
}

/// A piece's request for the desk to bloom a radial menu (see `Piece::take_radial_request`).
/// The chosen leaf's command ID arrives in `target`, which the piece keeps and polls.
#[derive(Clone)]
pub struct RadialRequest {
    pub anchor: Vec2,
    pub title: String,
    pub nodes: Vec<RadialNode>,
    pub target: RadialVar,
}

/// Computed screen geometry for one petal on the active radial ring.
#[derive(Copy, Clone, Debug)]
pub struct SpokeSlot {
    pub center: Vec2,
    pub radius: f32,
    pub angle: f32,
}

/// Top-level Desk overlay rendering a blooming tree-based wheel/spoke radial menu.
pub struct RadialWheel {
    open: bool,
    title: String,
    root: Vec<RadialNode>,
    path: Vec<usize>,
    target: Option<RadialVar>,
    anchor: Vec2,
    hub: Vec2,
    ring_radius: f32,
    petal_radius: f32,
    hub_radius: f32,
    bloom: Spring,
    breath_clock: f32,
    /// Window has focus: breathing advances. Unfocused, the breath holds still and asks for no frames.
    awake: bool,
    hovered_spoke: Option<usize>,
    hovered_hub: bool,
    drag_armed: bool,
    /// Up to 3 recent spoken/thought lines from this piece within the last 24h: `(age_tag, message)`.
    context_notes: Vec<(String, String)>,
}

impl Default for RadialWheel {
    fn default() -> Self {
        Self::new()
    }
}

impl RadialWheel {
    pub fn new() -> Self {
        Self {
            open: false,
            title: String::new(),
            root: Vec::new(),
            path: Vec::new(),
            target: None,
            anchor: Vec2::ZERO,
            hub: Vec2::ZERO,
            ring_radius: 78.0,
            petal_radius: 26.0,
            hub_radius: 20.0,
            bloom: Spring::snappy(0.0),
            breath_clock: 0.0,
            awake: true,
            hovered_spoke: None,
            hovered_hub: false,
            drag_armed: false,
            context_notes: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn depth(&self) -> usize {
        self.path.len()
    }

    /// Open a radial wheel anchored at `anchor`, clamped safely inside `viewport`.
    pub fn open(
        &mut self,
        title: impl Into<String>,
        anchor: Vec2,
        viewport: Vec2,
        nodes: Vec<RadialNode>,
        target: RadialVar,
    ) {
        self.title = title.into();
        self.root = nodes;
        self.path.clear();
        self.target = Some(target);
        self.anchor = anchor;
        self.open = !self.root.is_empty();
        self.hovered_spoke = None;
        self.hovered_hub = false;
        self.drag_armed = true;
        self.context_notes.clear();
        self.bloom = Spring::snappy(0.18);
        self.bloom.set_target(1.0);
        self.fit_to_viewport(viewport);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.path.clear();
        self.hovered_spoke = None;
        self.hovered_hub = false;
        self.drag_armed = false;
        self.context_notes.clear();
        self.bloom.set_target(0.0);
    }

    /// Attach up to 3 recent dialogue notes `(age_tag, text)` to show in a translucent slip under the wheel.
    pub fn set_context_notes(&mut self, notes: Vec<(String, String)>) {
        self.context_notes = notes;
    }

    /// Currently attached recent dialogue notes on this open wheel (for tests & inspection).
    pub fn context_notes(&self) -> &[(String, String)] {
        &self.context_notes
    }

    /// Returns the active slice of nodes for the current tree `path`, plus the active branch title.
    pub fn active_level(&self) -> (&str, &[RadialNode]) {
        let mut nodes: &[RadialNode] = &self.root;
        let mut label: &str = &self.title;
        for &idx in &self.path {
            if let Some(node) = nodes.get(idx) {
                label = &node.label;
                if let RadialAction::Branch(ref children) = node.action {
                    nodes = children;
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        (label, nodes)
    }

    /// Recompute hub position and radii so every spoke stays completely inside `viewport`.
    pub fn fit_to_viewport(&mut self, viewport: Vec2) {
        if !self.open {
            return;
        }
        let count = self.active_level().1.len().max(1);
        let min_dim = viewport.x.min(viewport.y).max(60.0);
        let max_outer = (min_dim * 0.44).clamp(48.0, 148.0);
        // Scale petal size nicely for dense rings (e.g. 7-8 spokes) vs airy rings (3-6 spokes)
        let density_scale = if count <= 6 {
            1.0
        } else {
            (6.0 / count as f32).clamp(0.76, 1.0)
        };
        self.petal_radius = (31.0 * density_scale).min(max_outer * 0.27).max(15.0);
        self.hub_radius = (22.0_f32).min(max_outer * 0.20).max(12.0);
        // Keep enough chord clearance between adjacent petals
        let min_ring_for_chord = if count >= 2 {
            let half_sin = (std::f32::consts::PI / count as f32).sin().max(0.2);
            (self.petal_radius + 6.5) / half_sin
        } else {
            self.hub_radius + self.petal_radius + 14.0
        };
        self.ring_radius = min_ring_for_chord
            .max(92.0_f32.min(max_outer - self.petal_radius - 8.0))
            .min((max_outer - self.petal_radius - 8.0).max(self.hub_radius + self.petal_radius + 6.0));

        let margin_x = self.ring_radius + self.petal_radius * 1.15 + 14.0;
        let margin_top = self.ring_radius + self.petal_radius * 1.15 + 34.0;
        let margin_bot = self.ring_radius + self.petal_radius * 1.15 + 14.0;
        let min_x = margin_x.min(viewport.x * 0.5);
        let max_x = (viewport.x - margin_x).max(viewport.x * 0.5);
        let min_y = margin_top.min(viewport.y * 0.5);
        let max_y = (viewport.y - margin_bot).max(viewport.y * 0.5);
        self.hub = Vec2::new(
            self.anchor.x.clamp(min_x, max_x),
            self.anchor.y.clamp(min_y, max_y),
        );
    }

    /// Compute current petal positions (incorporating bloom animation).
    pub fn spoke_slots(&self) -> Vec<SpokeSlot> {
        let (_, nodes) = self.active_level();
        let n = nodes.len();
        if n == 0 {
            return Vec::new();
        }
        let k = self.bloom.value.clamp(0.0, 1.15);
        let r = self.ring_radius * k;
        let pr = self.petal_radius * (0.45 + 0.55 * k.min(1.0));
        let start_angle = if n == 2 { 0.0 } else { -FRAC_PI_2 };
        (0..n)
            .map(|i| {
                let angle = start_angle + (i as f32) * (TAU / n as f32);
                SpokeSlot {
                    center: Vec2::new(
                        self.hub.x + angle.cos() * r,
                        self.hub.y + angle.sin() * r,
                    ),
                    radius: pr,
                    angle,
                }
            })
            .collect()
    }

    fn hit_test_spoke(&self, p: Vec2) -> Option<usize> {
        let slots = self.spoke_slots();
        let mut best: Option<(usize, f32)> = None;
        for (i, s) in slots.iter().enumerate() {
            let d = dist(p, s.center);
            if d <= s.radius + 4.0 {
                if best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((i, d));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    fn activate_spoke(&mut self, idx: usize, viewport: Vec2) -> Touch {
        let action = {
            let (_, nodes) = self.active_level();
            nodes.get(idx).map(|n| n.action.clone())
        };
        match action {
            Some(RadialAction::Command(id)) => {
                if let Some(ref target) = self.target {
                    target.send(id);
                }
                self.close();
                Touch::CHANGED
            }
            Some(RadialAction::Branch(children)) if !children.is_empty() => {
                self.path.push(idx);
                self.hovered_spoke = None;
                self.hovered_hub = false;
                self.bloom = Spring::snappy(0.22);
                self.bloom.set_target(1.0);
                self.fit_to_viewport(viewport);
                Touch::CHANGED
            }
            _ => Touch::CONSUMED,
        }
    }

    pub fn step(&mut self, dt: f32) {
        if self.awake {
            self.breath_clock += dt;
        }
        self.bloom.step(dt);
    }

    pub fn set_awake(&mut self, awake: bool) {
        self.awake = awake;
    }

    /// Closed: idle. Blooming: every frame. Open and settled: breathe at `BREATH_FRAME` while focused.
    pub fn next_frame_in(&self) -> f32 {
        if !self.open {
            f32::INFINITY
        } else if !self.bloom.is_settled() {
            0.0
        } else if self.awake {
            crate::motion::BREATH_FRAME
        } else {
            f32::INFINITY
        }
    }

    /// Intercept events while the wheel is open. Returns `Touch::CONSUMED`/`CHANGED` when handled.
    pub fn input(&mut self, ev: &Event, viewport: Vec2) -> Touch {
        if !self.open {
            return Touch::NONE;
        }
        self.fit_to_viewport(viewport);
        match *ev {
            Event::PointerMove(p) => {
                self.hovered_spoke = self.hit_test_spoke(p);
                self.hovered_hub = dist(p, self.hub) <= self.hub_radius + 3.0;
                Touch::CONSUMED
            }
            Event::PointerUp(p) => {
                // Press-drag-release onto a spoke right after opening, but only for a real drag. The wheel
                // blooms beside the pointer, so a plain click's release point can already sit over a petal;
                // treating that as a choice would fire a command nobody picked.
                if self.drag_armed {
                    self.drag_armed = false;
                    if dist(p, self.anchor) > DRAG_SELECT_MIN {
                        if let Some(idx) = self.hit_test_spoke(p) {
                            return self.activate_spoke(idx, viewport);
                        }
                    }
                }
                Touch::CONSUMED
            }
            Event::PointerDown(p) => {
                self.drag_armed = false;
                if let Some(idx) = self.hit_test_spoke(p) {
                    return self.activate_spoke(idx, viewport);
                }
                if dist(p, self.hub) <= self.hub_radius + 3.0 {
                    if self.path.pop().is_some() {
                        self.bloom = Spring::snappy(0.25);
                        self.bloom.set_target(1.0);
                        self.fit_to_viewport(viewport);
                        return Touch::CHANGED;
                    } else {
                        self.close();
                        return Touch::CONSUMED;
                    }
                }
                // Click outside wheel -> close cleanly
                self.close();
                Touch::CONSUMED
            }
            Event::Key(Key::Escape) => {
                if self.path.pop().is_some() {
                    self.bloom = Spring::snappy(0.25);
                    self.bloom.set_target(1.0);
                    self.fit_to_viewport(viewport);
                } else {
                    self.close();
                }
                Touch::CONSUMED
            }
            // Keyboard: arrows (and Tab) walk the petals, Enter or Space picks the highlighted one.
            Event::Key(k @ (Key::Right | Key::Down | Key::Tab | Key::Left | Key::Up | Key::BackTab)) => {
                let n = self.spoke_slots().len();
                if n > 0 {
                    let forward = matches!(k, Key::Right | Key::Down | Key::Tab);
                    self.hovered_spoke = Some(match (self.hovered_spoke, forward) {
                        (None, true) => 0,
                        (None, false) => n - 1,
                        (Some(i), true) => (i + 1) % n,
                        (Some(i), false) => (i + n - 1) % n,
                    });
                    self.hovered_hub = false;
                }
                Touch::CHANGED
            }
            Event::Key(Key::Enter | Key::Space) => match self.hovered_spoke {
                Some(i) if i < self.spoke_slots().len() => self.activate_spoke(i, viewport),
                _ => {
                    self.hovered_spoke = (!self.spoke_slots().is_empty()).then_some(0);
                    Touch::CHANGED
                }
            },
            Event::Key(Key::Backspace) => {
                if self.path.pop().is_some() {
                    self.bloom = Spring::snappy(0.25);
                    self.bloom.set_target(1.0);
                    self.fit_to_viewport(viewport);
                } else {
                    self.close();
                }
                Touch::CONSUMED
            }
            _ => Touch::CONSUMED,
        }
    }

    pub fn draw(&self, c: &mut dyn Canvas, viewport: Vec2, theme: &Theme) {
        if !self.open {
            return;
        }
        let k = self.bloom.value.clamp(0.0, 1.15);
        if k < 0.04 {
            return;
        }
        let (level_title, nodes) = self.active_level();
        let slots = self.spoke_slots();
        let breath = (self.breath_clock * TAU / 3.0).sin();
        let inhale = 0.5 + 0.5 * breath;

        // Soft backdrop vignette behind the wheel (stays non-blocking visually while lifting contrast)
        c.fill_rect(
            Rect::new(0.0, 0.0, viewport.x, viewport.y),
            [0.03, 0.04, 0.06, 0.42 * k.min(1.0)],
        );

        // Delicate brass tether line if hub was nudged away from a window edge
        if dist(self.hub, self.anchor) > self.hub_radius + 6.0 {
            c.stroke_line(
                self.anchor,
                self.hub,
                1.4,
                [theme.brass[0], theme.brass[1], theme.brass[2], 0.55],
            );
            c.fill_circle(self.anchor, 3.5, theme.brass);
        }

        // Subtle orbit guide ring connecting all spokes
        let orbit_r = self.ring_radius * k;
        c.stroke_circle(
            self.hub,
            orbit_r,
            1.1,
            [theme.rim[0], theme.rim[1], theme.rim[2], 0.45 * k.min(1.0)],
        );

        // Spokes (lines from hub to each petal)
        for (i, s) in slots.iter().enumerate() {
            let hovered = self.hovered_spoke == Some(i);
            let spoke_col = if hovered {
                theme.accent
            } else {
                [theme.brass[0], theme.brass[1], theme.brass[2], 0.52]
            };
            c.stroke_line(self.hub, s.center, if hovered { 2.4 } else { 1.4 }, spoke_col);
        }

        // Petals
        for (i, (node, slot)) in nodes.iter().zip(slots.iter()).enumerate() {
            let hovered = self.hovered_spoke == Some(i);
            let pr = slot.radius * if hovered { 1.12 } else { 1.0 };
            let accent = node
                .color
                .map(|rgb| [rgb[0], rgb[1], rgb[2], 1.0])
                .unwrap_or(theme.accent);

            // Drop shadow & disc fill
            c.fill_circle(
                Vec2::new(slot.center.x, slot.center.y + 2.5),
                pr + 1.5,
                [0.02, 0.03, 0.05, 0.48],
            );
            let fill = if hovered { theme.spine } else { theme.sheet };
            c.fill_circle(slot.center, pr, fill);
            c.stroke_circle(
                slot.center,
                pr,
                if hovered { 2.1 } else { 1.4 },
                if hovered { accent } else { theme.rim },
            );

            let external_label = node.label.len() > 8 || node.label.contains('\n');

            // Vector glyph or crisp initial inside petal
            let icon_r = pr * if external_label { 0.54 } else { 0.42 };
            let icon_center = if external_label {
                slot.center
            } else {
                Vec2::new(slot.center.x, slot.center.y - pr * 0.18)
            };
            if let Some(gfn) = node.glyph {
                let gstate = node.glyph_state.unwrap_or(if hovered { 1 } else { 0 });
                draw_glyph(
                    c,
                    gfn,
                    icon_center,
                    icon_r,
                    gstate,
                    self.breath_clock,
                    0.0,
                    theme,
                    accent,
                );
            } else {
                let first: String = node.label.chars().take(2).collect();
                c.text(
                    FontRole::Mono,
                    &first,
                    icon_center,
                    (pr * 0.44).clamp(9.0, 13.0),
                    theme.ink,
                    Align::Center,
                );
            }

            if external_label {
                // Multi-word or multi-line label in a crisp floating paper badge below the petal
                let lines: Vec<&str> = node.label.lines().collect();
                let sz = 10.0;
                let line_h = 13.0;
                let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1);
                let pw = (max_chars as f32 * 6.8 + 16.0).clamp(64.0, (viewport.x * 0.44).max(96.0));
                let ph = lines.len() as f32 * line_h + 8.0;
                let px = (slot.center.x - pw * 0.5).clamp(6.0, (viewport.x - pw - 6.0).max(6.0));
                let py = (slot.center.y + pr + 7.0).clamp(6.0, (viewport.y - ph - 6.0).max(6.0));
                let pill = Rect::new(px, py, pw, ph);
                c.fill_rounded_rect(pill, 6.0, theme.pocket);
                c.stroke_rounded_rect(
                    pill,
                    6.0,
                    if hovered { 1.4 } else { 1.0 },
                    if hovered { accent } else { theme.rim },
                );
                for (li, line) in lines.iter().enumerate() {
                    let ly = pill.y + 4.0 + (li as f32 + 0.5) * line_h;
                    c.text(
                        if li == 0 { FontRole::Ui } else { FontRole::Mono },
                        line,
                        Vec2::new(pill.center().x, ly),
                        if li == 0 { sz } else { sz - 0.8 },
                        if li == 0 {
                            theme.ink
                        } else if hovered {
                            accent
                        } else {
                            theme.brass
                        },
                        Align::Center,
                    );
                }
            } else {
                // Compact label beneath glyph inside the petal
                let label_sz = (pr * 0.31).clamp(8.0, 10.2);
                let label_pos = Vec2::new(slot.center.x, slot.center.y + pr * 0.44);
                c.text(
                    FontRole::Ui,
                    &node.label,
                    label_pos,
                    label_sz,
                    if hovered { theme.ink } else { theme.ink_muted },
                    Align::Center,
                );
            }

            // Branch indicator pips on outer rim of petals that unfold a deeper sub-wheel
            if node.is_branch() {
                let dir = Vec2::new(slot.angle.cos(), slot.angle.sin());
                let pip = Vec2::new(
                    slot.center.x + dir.x * (pr + 4.0),
                    slot.center.y + dir.y * (pr + 4.0),
                );
                c.fill_circle(pip, 2.8, theme.brass);
            }
        }

        // Center hub (Back arrow when nested in a branch, breathing `×` at root)
        let hr = self.hub_radius * (0.94 + inhale * 0.10) * if self.hovered_hub { 1.08 } else { 1.0 };
        c.fill_circle(self.hub, hr + 2.0, [0.02, 0.03, 0.05, 0.52]);
        c.fill_circle(self.hub, hr, theme.pocket);
        c.stroke_circle(
            self.hub,
            hr,
            if self.hovered_hub { 2.0 } else { 1.5 },
            if self.path.is_empty() { theme.accent } else { theme.brass },
        );

        if self.path.is_empty() {
            // Breathing close `×` at root hub
            let arm = (hr * 0.28 + inhale * 1.4).min(hr * 0.46);
            let sw = 1.6 + inhale * 0.45;
            c.stroke_line(
                Vec2::new(self.hub.x - arm, self.hub.y - arm),
                Vec2::new(self.hub.x + arm, self.hub.y + arm),
                sw,
                theme.accent,
            );
            c.stroke_line(
                Vec2::new(self.hub.x - arm, self.hub.y + arm),
                Vec2::new(self.hub.x + arm, self.hub.y - arm),
                sw,
                theme.accent,
            );
        } else {
            // Crisp undo/back glyph in hub to climb up the tree
            draw_glyph(c, glyph::undo, self.hub, hr * 0.62, usize::from(self.hovered_hub), self.breath_clock, 0.0, theme, theme.brass);
        }

        // Active tree level title banner tucked cleanly above the wheel
        let banner_y = (self.hub.y - orbit_r - self.petal_radius * 1.16 - 18.0).max(15.0);
        let banner_text = if self.path.is_empty() {
            level_title.to_string()
        } else {
            format!("‹ {level_title}")
        };
        let bw = (banner_text.len() as f32 * 7.5 + 22.0).max(68.0);
        let br = Rect::new(self.hub.x - bw * 0.5, banner_y - 11.0, bw, 22.0);
        c.fill_rounded_rect(br, 6.0, theme.pocket);
        c.stroke_rounded_rect(br, 6.0, 1.1, theme.brass);
        c.text(
            FontRole::Mono,
            &banner_text,
            br.center(),
            10.5,
            theme.ink,
            Align::Center,
        );

        // Translucent per-speaker recent dialogue slip (up to 3 messages from the last 24h)
        // tucked cleanly beneath the radial wheel (or above the banner if near the bottom edge).
        if !self.context_notes.is_empty() && k >= 0.35 && viewport.y >= 160.0 {
            let alpha = ((k - 0.35) / 0.65).clamp(0.0, 1.0);
            let max_slip_w = (viewport.x - 24.0).clamp(140.0, 340.0);
            let row_h = 17.0;
            let pad_x = 10.0;
            let pad_y = 6.0;
            let age_col_w = 34.0;
            let text_w = (max_slip_w - pad_x * 2.0 - age_col_w - 6.0).max(60.0);
            let max_chars = ((text_w / 6.3).floor() as usize).max(12);

            let mut prepared: Vec<(&str, String)> = Vec::with_capacity(self.context_notes.len().min(3));
            let mut widest_chars = 14usize;
            for (age, msg) in self.context_notes.iter().take(3) {
                let flat: String = msg.split_whitespace().collect::<Vec<_>>().join(" ");
                let clipped = if flat.chars().count() > max_chars {
                    let take = max_chars.saturating_sub(3);
                    let mut s: String = flat.chars().take(take).collect();
                    s.push_str("...");
                    s
                } else {
                    flat
                };
                widest_chars = widest_chars.max(clipped.chars().count());
                prepared.push((age.as_str(), clipped));
            }

            let slip_w = (pad_x * 2.0 + age_col_w + 6.0 + widest_chars as f32 * 6.35)
                .clamp(168.0, max_slip_w);
            let slip_h = pad_y * 2.0 + prepared.len() as f32 * row_h;
            let slip_x = (self.hub.x - slip_w * 0.5)
                .clamp(8.0, (viewport.x - slip_w - 8.0).max(8.0));

            let mut wheel_bottom = self.hub.y + self.hub_radius + 10.0;
            for (slot, node) in slots.iter().zip(nodes.iter()) {
                let pr_s = self.petal_radius * k.min(1.0);
                let extra = if node.label.contains('\n') || node.label.len() > 8 {
                    let lines = node.label.lines().count().max(1) as f32;
                    lines * 13.0 + 18.0
                } else {
                    4.0
                };
                wheel_bottom = wheel_bottom.max(slot.center.y + pr_s + extra);
            }
            let below_y = wheel_bottom + 4.0;
            let above_y = br.y - slip_h - 6.0;
            let slip_y = if below_y + slip_h <= viewport.y - 8.0 {
                below_y
            } else if above_y >= 8.0 {
                above_y
            } else {
                (viewport.y - slip_h - 8.0).max(8.0)
            };

            let slip = Rect::new(slip_x, slip_y, slip_w, slip_h);
            // Soft translucent dark slate card with brass hairline so it recedes behind the wheel
            c.fill_rounded_rect(slip, 7.0, [0.07, 0.08, 0.11, 0.76 * alpha]);
            c.stroke_rounded_rect(
                slip,
                7.0,
                1.0,
                [theme.brass[0], theme.brass[1], theme.brass[2], 0.48 * alpha],
            );

            for (i, (age, line)) in prepared.iter().enumerate() {
                let cy = slip.y + pad_y + (i as f32 + 0.5) * row_h;
                if i > 0 {
                    c.stroke_line(
                        Vec2::new(slip.x + pad_x, cy - row_h * 0.5),
                        Vec2::new(slip.right() - pad_x, cy - row_h * 0.5),
                        0.6,
                        [theme.rim[0], theme.rim[1], theme.rim[2], 0.25 * alpha],
                    );
                }
                c.text(
                    FontRole::Mono,
                    age,
                    Vec2::new(slip.x + pad_x + age_col_w - 4.0, cy),
                    9.2,
                    [theme.brass[0], theme.brass[1], theme.brass[2], 0.88 * alpha],
                    Align::Right,
                );
                c.text(
                    FontRole::Ui,
                    line,
                    Vec2::new(slip.x + pad_x + age_col_w + 4.0, cy),
                    10.2,
                    [0.95, 0.94, 0.90, 0.90 * alpha],
                    Align::Left,
                );
            }
        }
    }
}

/// Compact stackable Desk instrument that blooms a `RadialWheel` tree right beside your click!
pub struct RadialTrigger {
    title: String,
    nodes: Vec<RadialNode>,
    glyph: GlyphFn,
    color: Option<Var<[f32; 3]>>,
    choice: RadialVar,
    pending: Option<RadialRequest>,
    flash: Spring,
}

impl RadialTrigger {
    pub fn new(title: impl Into<String>, nodes: Vec<RadialNode>) -> Self {
        Self {
            title: title.into(),
            nodes,
            glyph: glyph::star,
            color: None,
            choice: RadialVar::new(),
            pending: None,
            flash: Spring::snappy(0.0),
        }
    }

    pub fn with_glyph(mut self, g: GlyphFn) -> Self {
        self.glyph = g;
        self
    }

    pub fn with_color(mut self, color: Var<[f32; 3]>) -> Self {
        self.color = Some(color);
        self
    }

    /// Shared `RadialVar` handle delivering chosen leaf command IDs.
    pub fn choice_var(&self) -> RadialVar {
        self.choice.clone()
    }



    fn accent(&self, theme: &Theme) -> [f32; 4] {
        self.color
            .as_ref()
            .map(|c| {
                let rgb = c.get();
                [rgb[0], rgb[1], rgb[2], 1.0]
            })
            .unwrap_or(theme.brass)
    }
}

impl Piece for RadialTrigger {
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
            Fold::Open => Vec2::new(112.0, 88.0),
            Fold::Compact => Vec2::new(72.0, 48.0),
            Fold::Spine => Vec2::new(26.0, 26.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }

    fn is_stackable(&self) -> bool {
        true
    }

    fn indicator_color(&self, theme: &Theme) -> [f32; 4] {
        self.accent(theme)
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if let Event::PointerDown(p) = *ev {
            if rect.contains(p) {
                if matches!(fold, Fold::Pip) {
                    return Touch::UNFOLD;
                }
                self.flash.value = 1.0;
                self.flash.set_target(0.0);
                self.pending = Some(RadialRequest {
                    anchor: p,
                    title: self.title.clone(),
                    nodes: self.nodes.clone(),
                    target: self.choice.clone(),
                });
                return Touch::CHANGED;
            }
        }
        Touch::NONE
    }

    fn step(&mut self, dt: f32) {
        self.flash.step(dt);
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.pending.take()
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        let accent = self.accent(theme);
        match fold {
            Fold::Pip => {
                c.fill_circle(rect.center(), (rect.min_dim() * 0.42).max(2.5), accent);
            }
            Fold::Spine => {
                c.fill_rounded_rect(rect, 5.0, theme.spine);
                c.stroke_rounded_rect(rect, 5.0, 1.1, theme.brass);
                let r = (rect.min_dim() * 0.34).min(11.0);
                draw_glyph(c, self.glyph, rect.center(), r, 0, 0.0, self.flash.value, theme, accent);
                // Tiny 3-dot radial motif in top-right corner
                let dot = Vec2::new(rect.right() - 5.5, rect.y + 5.5);
                c.fill_circle(dot, 2.0, theme.brass);
            }
            Fold::Open | Fold::Compact => {
                let k = self.flash.value.clamp(0.0, 1.0);
                let mut bg = theme.sheet;
                for i in 0..3 {
                    bg[i] = bg[i] + (accent[i] - bg[i]) * (k * 0.25);
                }
                c.fill_rounded_rect(rect, theme.radius, bg);
                c.stroke_rounded_rect(rect, theme.radius, 1.3, theme.brass);

                if rect.h >= 68.0 {
                    // Subtle radial spoke halo behind glyph to signal wheel trigger
                    let icon_c = Vec2::new(rect.center().x, rect.center().y);
                    let halo_r = (rect.min_dim() * 0.19).clamp(11.0, 16.5);
                    for s in 0..6 {
                        let a = (s as f32 + 0.5) * (TAU / 6.0);
                        let p1 = Vec2::new(icon_c.x + a.cos() * (halo_r * 0.68), icon_c.y + a.sin() * (halo_r * 0.68));
                        let p2 = Vec2::new(icon_c.x + a.cos() * (halo_r + 3.0), icon_c.y + a.sin() * (halo_r + 3.0));
                        c.stroke_line(p1, p2, 1.1, [theme.brass[0], theme.brass[1], theme.brass[2], 0.48]);
                        c.fill_circle(p2, 1.6, [theme.brass[0], theme.brass[1], theme.brass[2], 0.72]);
                    }
                    draw_glyph(c, self.glyph, icon_c, halo_r * 0.72, 0, 0.0, self.flash.value, theme, accent);

                    c.text(
                        FontRole::Ui,
                        &self.title,
                        Vec2::new(rect.center().x, rect.y + 13.0),
                        10.5,
                        theme.ink_muted,
                        Align::Center,
                    );
                    let count_str = format!("{} spokes", self.nodes.len());
                    c.text(
                        FontRole::Mono,
                        &count_str,
                        Vec2::new(rect.center().x, rect.bottom() - 12.0),
                        9.5,
                        theme.brass,
                        Align::Center,
                    );
                } else {
                    // Compact horizontal bar mode
                    let icon_r = (rect.h * 0.26).clamp(7.0, 12.0);
                    let icon_c = Vec2::new(rect.x + icon_r + 10.0, rect.center().y);
                    draw_glyph(c, self.glyph, icon_c, icon_r, 0, 0.0, self.flash.value, theme, accent);
                    c.text(
                        FontRole::Ui,
                        &self.title,
                        Vec2::new(icon_c.x + icon_r + 8.0, rect.center().y),
                        11.0,
                        theme.ink,
                        Align::Left,
                    );
                }
            }
        }
    }
}
