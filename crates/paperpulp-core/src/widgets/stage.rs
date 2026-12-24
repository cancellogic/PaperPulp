//! A paper vaudeville stage: props in depth, a curtain, selection by shape.
//!
//! A `Stage` holds *props*: named drawings (any glyph, animated or still) standing on a floor that runs from the
//! footlights back to the backdrop. Each prop has a place across the stage and a smooth depth; depth sets its size and
//! where its feet meet the floor, and props are drawn back to front every frame, so moving one upstage shrinks and
//! lifts it behind the others. A curtain hangs in front and opens and closes on a spring.
//!
//! - **Select** a prop by clicking its shape (its drawn shape, not a box around it); it glows. Tab steps through
//!   props; Escape lets the stage go.
//! - **Move** the selected prop by dragging (sideways across the stage, up and down for depth), with the arrow keys,
//!   or in depth with Q (upstage, away) and E (downstage, nearer), which snap between five depths. The scroll wheel
//!   moves it smoothly in depth.
//! - **Curtain:** C, or a click on the curtain. Closing it and opening it again plays the sequence from the top at
//!   normal speed, until anything is clicked, touched or pressed.
//! - **Timeline:** a bead on a line under the pelmet is the time (20 s in whole frames at 60 per second): drag it to
//!   scrub; Z and X step it back and forward; A and S make the step smaller or larger (`timeline::STEP_LADDER`,
//!   15 frames to start). Whatever you change about the selected prop at the bead's frame is keyed there, that
//!   channel alone (its place, its depth, a puppet's joint); Delete removes its keys at the bead.
//! - **Bumps:** two props meeting at about the same depth both wobble and half-turn, like paper knocked.
//! - **Star menu:** a selected prop wears a small star at its top corner. Its menu holds what every prop can do
//!   (send back, bring forward, key the whole pose here, clear keys) and whatever its look adds (`Look::menu`: a
//!   puppet's faces, say). Whatever a petal changes is keyed at the bead like any other edit.
//!
//! Building one is a short list: `Stage::new`, then `.prop(name, drawing)` with `.at(across, depth)` and
//! `.size(w, h)` for each prop; the stage does the rest.

use std::cell::RefCell;

use crate::canvas::{self, Canvas, Snapshot, Vertex};
use crate::describe::{Description, Role};
use crate::geom::{Rect, Vec2};
use crate::motion::{reduce_motion, Spring};
use crate::piece::{Event, Fold, Key, Piece, Theme, Touch};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::text::{Align, FontRole};
use crate::text_size::{TEXT_NORMAL, TEXT_SMALL};
use crate::widgets::timeline::{self, Blend, Track, DEFAULT_STEP, FPS, SEQUENCE, STEP_LADDER};

// The stage's own star-menu petals (a look's own ids arrive prefixed with LOOK).
const CMD_BACK: &str = "stage.back";
const CMD_FORWARD: &str = "stage.forward";
const CMD_KEY_ALL: &str = "stage.key";
const CMD_CLEAR_HERE: &str = "stage.clear.here";
const CMD_CLEAR_ALL: &str = "stage.clear.all";
const LOOK: &str = "look.";

/// The five depths Q and E snap between, front (0, by the footlights) to back (1, by the backdrop).
pub const DEPTH_STOPS: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// How small a prop gets at the very back, as a fraction of its size at the front.
const FAR_SCALE: f32 = 0.55;
/// Props closer in depth than this can bump into each other.
const BUMP_DEPTH: f32 = 0.08;

/// What a prop's drawing is told each frame.
pub struct PropCtx<'a> {
    /// The box to draw in: the prop's full size, its feet on the bottom edge's middle.
    pub rect: Rect,
    /// Seconds since the stage appeared (held still when the reader asks for less motion): for props that move.
    pub t: f32,
    pub theme: &'a Theme,
    pub selected: bool,
}

/// What a prop is: its drawing, and (for props with parts to handle, like a puppet) how it takes the pointer and
/// keys. A plain drawing function is a `Look` already; implement the trait for more.
///
/// Positions handed to a look are in its box's own pixels (top-left origin, `size` = the box at the front of the
/// stage), whatever its depth, turn or rock on screen.
pub trait Look {
    fn draw(&self, c: &mut dyn Canvas, g: &PropCtx<'_>);

    /// The pointer went down on this prop at `at`. Return `true` to take the drag yourself (a hand, a handle);
    /// `false` lets the stage move the whole prop.
    fn press(&mut self, _at: Vec2, _size: Vec2) -> bool {
        false
    }

    /// The drag you took moved to `at`.
    fn drag(&mut self, _at: Vec2, _size: Vec2) {}

    fn release(&mut self) {}

    /// A key pressed while this prop is selected (after the stage's own: Q, E, C, Tab, arrows). `true`: used.
    fn key(&mut self, _ch: char) -> bool {
        false
    }

    fn step(&mut self, _dt: f32) {}

    /// Still moving on its own (a face blending between expressions): the stage keeps drawing frames.
    fn moving(&self) -> bool {
        false
    }

    /// Its state in words, for Read aloud and screen readers ("happy, eyes closed").
    fn words(&self) -> Option<String> {
        None
    }

    /// Its own channels for the timeline (a puppet's joint angles, gaze, expression), as numbers in a fixed order.
    /// The stage keys whichever of them an edit changes. Default: none (the stage still keys place and depth).
    fn pose(&self) -> Vec<f32> {
        Vec::new()
    }

    /// Take channels back from the timeline, in `pose`'s order.
    fn set_pose(&mut self, _pose: &[f32]) {}

    /// Channel `i` changes at once rather than easing between keys (an expression, eyes shut).
    fn stepped(&self, _i: usize) -> bool {
        false
    }

    /// Petals this prop adds to its star menu, after the stage's own. Each leaf's command id comes back to
    /// `menu_pick`. Default: none.
    fn menu(&self) -> Vec<RadialNode> {
        Vec::new()
    }

    /// A petal of yours was picked. `true` if it changed something (the stage keys it at the bead).
    fn menu_pick(&mut self, _id: &str) -> bool {
        false
    }
}

impl<F: Fn(&mut dyn Canvas, &PropCtx<'_>)> Look for F {
    fn draw(&self, c: &mut dyn Canvas, g: &PropCtx<'_>) {
        self(c, g)
    }
}

/// One thing on the stage.
pub struct Prop {
    name: String,
    look: Box<dyn Look>,
    /// Across the stage: −1 is the left edge, 0 the middle, 1 the right edge (stage left / right as the audience sees).
    x: f32,
    /// 0 at the footlights to 1 at the backdrop.
    depth: f32,
    /// Size at the front, as fractions of the stage opening's height (so props keep their shape in any window).
    size: Vec2,
    /// Draws something that moves on its own (asks for frames while shown).
    live: bool,
    /// The bump: a turn about its upright axis (radians, drawn as a squash and skew) and a rock about its feet.
    twist: Spring,
    rock: Spring,
    /// Keys for each channel: 0 across, 1 depth, then the look's own (`Look::pose`).
    tracks: Vec<Track>,
}

impl Prop {
    fn new(name: String, look: Box<dyn Look>) -> Self {
        Prop {
            name,
            look,
            x: 0.0,
            depth: 0.5,
            size: Vec2::new(0.2, 0.3),
            live: false,
            twist: wobbly(),
            rock: wobbly(),
            tracks: Vec::new(),
        }
    }

    /// Its keys, channel by channel (0 across, 1 depth, then the look's own).
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn channels(&self) -> Vec<f32> {
        let mut v = vec![self.x, self.depth];
        v.extend(self.look.pose());
        v
    }

    fn set_channels(&mut self, v: &[f32]) {
        self.x = v[0].clamp(-1.0, 1.0);
        self.depth = v[1].clamp(0.0, 1.0);
        if v.len() > 2 {
            self.look.set_pose(&v[2..]);
        }
    }

    fn blend(&self, channel: usize) -> Blend {
        if channel >= 2 && self.look.stepped(channel - 2) {
            Blend::Hold
        } else {
            Blend::Smooth
        }
    }

    // roadmap: keying an edit. Compare the channels before and after; each that changed gets a key at `frame`. A
    // channel keyed for the first time somewhere after frame 0 also keeps its old value at frame 0, so the moments
    // before the new key look as they did (posing an arm at 5 s doesn't move it at 1 s).
    fn key_changes(&mut self, before: &[f32], frame: u32) -> bool {
        let after = self.channels();
        self.tracks.resize_with(after.len(), Track::default);
        let mut any = false;
        for (ch, (&a, &b)) in after.iter().zip(before).enumerate() {
            if (a - b).abs() > 1e-5 {
                if self.tracks[ch].is_empty() && frame > 0 {
                    self.tracks[ch].set(0, b);
                }
                self.tracks[ch].set(frame, a);
                any = true;
            }
        }
        any
    }

    /// Key every channel as it is now at `frame`: the whole pose holds there.
    fn key_all(&mut self, frame: u32) {
        let now = self.channels();
        self.tracks.resize_with(now.len(), Track::default);
        for (t, v) in self.tracks.iter_mut().zip(now) {
            t.set(frame, v);
        }
    }

    /// Every channel with keys, at time `t` (frames).
    fn show_time(&mut self, t: f32) {
        let mut v = self.channels();
        let mut any = false;
        for (ch, track) in self.tracks.iter().enumerate().take(v.len()) {
            if let Some(value) = track.value_at(t, self.blend(ch)) {
                v[ch] = value;
                any = true;
            }
        }
        if any {
            self.set_channels(&v);
        }
    }

    /// Where it stands: `across` from −1 (left) to 1 (right); `depth` from 0 (front) to 1 (back).
    pub fn at(&mut self, across: f32, depth: f32) -> &mut Self {
        self.x = across.clamp(-1.0, 1.0);
        self.depth = depth.clamp(0.0, 1.0);
        self
    }

    /// Its size at the front of the stage, as fractions of the opening's height.
    pub fn size(&mut self, w: f32, h: f32) -> &mut Self {
        self.size = Vec2::new(w.max(0.01), h.max(0.01));
        self
    }

    /// Its drawing moves on its own (uses `PropCtx::t`): the stage keeps drawing frames while it's shown.
    pub fn live(&mut self) -> &mut Self {
        self.live = true;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn across(&self) -> f32 {
        self.x
    }

    pub fn depth(&self) -> f32 {
        self.depth
    }

    fn settled(&self) -> bool {
        self.twist.is_settled() && self.rock.is_settled() && !self.look.moving()
    }

    fn kick(&mut self, dir: f32) {
        self.twist.vel += 7.0 * dir;
        self.rock.vel += 1.6 * dir;
    }
}

/// A loose spring for bumps: it overshoots and rings down, as knocked paper does.
fn wobbly() -> Spring {
    let stiffness = 140.0_f32;
    Spring { value: 0.0, target: 0.0, vel: 0.0, stiffness, damping: 0.35 * 2.0 * stiffness.sqrt() }
}

/// Where everything landed on the last frame, kept for clicks and drags (they arrive between frames).
#[derive(Default)]
struct Layout {
    /// The stage opening (inside the proscenium).
    opening: Rect,
    floor_front: f32,
    floor_back: f32,
    /// Each prop's recorded drawing (relative to its box's top-left), the pose it was shown in, and the screen box
    /// its drawing actually covered (a raised arm reaches above its nominal box).
    props: Vec<(Option<Snapshot>, Pose)>,
    drawn: Vec<Rect>,
    /// The timeline's line: its two ends' x and its y.
    line: (f32, f32, f32),
    /// The selected prop's star, if it shows.
    star: Option<Vec2>,
}

/// How a prop's box is placed on screen.
#[derive(Copy, Clone, Debug, Default)]
struct Pose {
    /// Box size at the front (before depth scaling).
    w: f32,
    h: f32,
    /// Where its feet are.
    feet: Vec2,
    scale: f32,
    twist: f32,
    rock: f32,
}

impl Pose {
    // roadmap: a point of the prop's drawing (box-relative, top-left origin) to the screen. Centre it on the feet
    // (bottom middle). The twist turns the paper about its upright axis: seen from the front that's a horizontal
    // squash by cos θ, plus a slight skew (the edge turning away leans) so it reads as a turn, not a shrink. The rock
    // turns it about its feet. Then depth's scale, then onto the feet's place on the floor.
    fn map(&self, p: Vec2) -> Vec2 {
        let (mut x, y) = (p.x - self.w * 0.5, p.y - self.h);
        x = x * self.twist.cos() + y * self.twist.sin() * 0.12;
        let (s, c) = self.rock.sin_cos();
        let (rx, ry) = (x * c - y * s, x * s + y * c);
        Vec2::new(self.feet.x + rx * self.scale, self.feet.y + ry * self.scale)
    }


    // roadmap: the inverse of `map`, for a pointer on screen to the box's own pixels: off the feet and out of the
    // depth scale, unrock (rotate back), then untwist (remove the skew, divide out the squash; a turn near 90°
    // leaves nothing to divide by, so the squash is floored).
    fn unmap(&self, s: Vec2) -> Vec2 {
        let (rx, ry) = ((s.x - self.feet.x) / self.scale, (s.y - self.feet.y) / self.scale);
        let (sn, cs) = self.rock.sin_cos();
        let (x, y) = (rx * cs + ry * sn, -rx * sn + ry * cs);
        let squash = self.twist.cos();
        let squash = if squash.abs() < 0.2 { 0.2_f32.copysign(squash) } else { squash };
        let x = (x - y * self.twist.sin() * 0.12) / squash;
        Vec2::new(x + self.w * 0.5, y + self.h)
    }

    /// The screen box it covers (ignoring twist and rock, which are small and brief).
    fn bounds(&self) -> Rect {
        let (w, h) = (self.w * self.scale, self.h * self.scale);
        Rect::new(self.feet.x - w * 0.5, self.feet.y - h, w, h)
    }
}

/// A drag in progress: which prop, and where in it the pointer caught it.
#[derive(Clone)]
struct Grip {
    prop: usize,
    /// Pointer minus feet, at the grab.
    offset: Vec2,
    /// Pointer at the grab (a press that never moves is a click, not a drag).
    from: Vec2,
    moved: bool,
    /// The prop's look took this drag (a puppet's hand), rather than the stage moving the whole prop.
    by_look: bool,
    /// Its channels when grabbed, to key what the drag changed.
    before: Vec<f32>,
}

/// A paper vaudeville stage. See the module notes.
pub struct Stage {
    title: String,
    props: Vec<Prop>,
    selected: Option<usize>,
    /// 1 = open, 0 = closed.
    curtain: Spring,
    engaged: bool,
    grip: Option<Grip>,
    clock: f32,
    /// Which pairs of props overlapped last step (a bump fires as they first meet, not every frame they touch).
    touching: Vec<bool>,
    layout: RefCell<Layout>,
    /// The bead: the frame shown and edited.
    frame: u32,
    /// Where on `STEP_LADDER` Z and X step by.
    step_at: usize,
    /// Playing: the time in frames (fractions between them).
    playing: Option<f32>,
    /// The bead is being dragged.
    scrubbing: bool,
    /// The star menu: picks come back here; the request waits for the desk; which prop it was opened for.
    menu: RadialVar,
    menu_request: Option<RadialRequest>,
    menu_prop: Option<usize>,
}

impl Stage {
    pub fn new(title: impl Into<String>) -> Self {
        Stage {
            title: title.into(),
            props: Vec::new(),
            selected: None,
            curtain: Spring::tactile(1.0),
            engaged: false,
            grip: None,
            clock: 0.0,
            touching: Vec::new(),
            layout: RefCell::new(Layout::default()),
            frame: 0,
            step_at: DEFAULT_STEP,
            playing: None,
            scrubbing: false,
            menu: RadialVar::new(),
            menu_request: None,
            menu_prop: None,
        }
    }

    /// The star menu for prop `i`: the stage's petals, then its look's own.
    fn menu_for(&self, i: usize) -> Vec<RadialNode> {
        use crate::glyph;
        let mut nodes = vec![
            RadialNode::leaf("Send back", CMD_BACK).with_glyph(glyph::zoom).with_glyph_state(1),
            RadialNode::leaf("Bring forward", CMD_FORWARD).with_glyph(glyph::zoom).with_glyph_state(0),
            RadialNode::leaf("Key the pose here", CMD_KEY_ALL).with_glyph(glyph::lock),
            RadialNode::branch(
                "Clear keys",
                vec![
                    RadialNode::leaf("Here", CMD_CLEAR_HERE).with_glyph(glyph::trash),
                    RadialNode::leaf("All", CMD_CLEAR_ALL).with_glyph(glyph::trash),
                ],
            )
            .with_glyph(glyph::trash),
        ];
        nodes.extend(self.props[i].look.menu().into_iter().map(prefix_ids));
        nodes
    }

    // roadmap: a picked petal. It acts on the prop the menu was opened for (selected again, in case the selection
    // moved), inside `edit`, so whatever it changes is keyed at the bead like any other edit. "Key the pose here"
    // and the clears work on the tracks directly, and then the bead's moment is shown again.
    fn menu_pick(&mut self, cmd: &str) {
        let Some(i) = self.menu_prop.filter(|&i| i < self.props.len()) else { return };
        self.selected = Some(i);
        let frame = self.frame;
        match cmd {
            CMD_BACK => self.edit(|s| s.step_depth(true)),
            CMD_FORWARD => self.edit(|s| s.step_depth(false)),
            CMD_KEY_ALL => self.props[i].key_all(frame),
            CMD_CLEAR_HERE => {
                self.delete_keys_here();
                self.set_frame(frame);
            }
            CMD_CLEAR_ALL => self.props[i].tracks.clear(),
            _ => {
                if let Some(id) = cmd.strip_prefix(LOOK) {
                    let id = id.to_string();
                    self.edit(|s| s.props[i].look.menu_pick(&id));
                }
            }
        }
    }

    /// The bead's frame.
    pub fn frame(&self) -> u32 {
        self.frame
    }

    /// Move the bead (and show every keyed channel as it is then).
    pub fn set_frame(&mut self, frame: u32) {
        self.frame = frame.min(SEQUENCE);
        let t = self.frame as f32;
        for p in &mut self.props {
            p.show_time(t);
        }
    }

    /// How far Z and X step, in frames.
    pub fn step_frames(&self) -> u32 {
        STEP_LADDER[self.step_at]
    }

    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }

    /// Play the sequence from the top at normal speed (what reopening the curtain does).
    pub fn play_from_top(&mut self) {
        self.set_frame(0);
        self.playing = Some(0.0);
    }

    pub fn stop(&mut self) {
        self.playing = None;
    }

    /// Run `edit` on the stage and key whatever it changed about the selected prop at the bead's frame.
    fn edit<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> T {
        let Some(i) = self.selected else { return edit(self) };
        let before = self.props[i].channels();
        let out = edit(self);
        let frame = self.frame;
        self.props[i].key_changes(&before, frame);
        out
    }

    /// Remove the selected prop's keys at the bead; `true` if there were any.
    fn delete_keys_here(&mut self) -> bool {
        let (Some(i), frame) = (self.selected, self.frame) else { return false };
        let mut any = false;
        for t in &mut self.props[i].tracks {
            any |= t.remove(frame);
        }
        any
    }

    fn on_line(&self, p: Vec2) -> bool {
        let (x0, x1, y) = self.layout.borrow().line;
        x1 > x0 && (p.y - y).abs() < 12.0 && p.x >= x0 - 10.0 && p.x <= x1 + 10.0
    }

    fn scrub_to(&mut self, x: f32) {
        let (x0, x1, _) = self.layout.borrow().line;
        let u = ((x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
        self.set_frame((u * SEQUENCE as f32).round() as u32);
    }

    /// Add a prop drawn by `draw` (which fills `PropCtx::rect`). Returns it to place and size:
    /// `.at(across, depth)`, `.size(w, h)`, `.live()`.
    pub fn prop(&mut self, name: impl Into<String>, look: impl Look + 'static) -> &mut Prop {
        self.props.push(Prop::new(name.into(), Box::new(look)));
        self.props.last_mut().expect("just pushed")
    }

    /// Start with the curtain closed.
    pub fn curtain_closed(mut self) -> Self {
        self.curtain.snap(0.0);
        self
    }

    pub fn props(&self) -> &[Prop] {
        &self.props
    }

    pub fn selected(&self) -> Option<&Prop> {
        self.selected.map(|i| &self.props[i])
    }

    pub fn curtain_open(&self) -> bool {
        self.curtain.target > 0.5
    }

    /// Open or close the curtain. Opening it after it was closed plays the sequence from the top.
    pub fn toggle_curtain(&mut self) {
        let opening = !self.curtain_open();
        self.curtain.set_target(if opening { 1.0 } else { 0.0 });
        if opening {
            self.play_from_top();
        } else {
            self.stop();
        }
    }

    /// Select the next prop (or the previous one, `back`), wrapping.
    pub fn select_next(&mut self, back: bool) {
        let n = self.props.len();
        if n == 0 {
            return;
        }
        self.selected = Some(match (self.selected, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        });
    }

    /// Move the selected prop to the next depth stop upstage (`back`) or downstage.
    pub fn step_depth(&mut self, back: bool) {
        let Some(i) = self.selected else { return };
        let d = self.props[i].depth;
        let next = if back {
            DEPTH_STOPS.iter().copied().find(|&s| s > d + 1e-3).unwrap_or(1.0)
        } else {
            DEPTH_STOPS.iter().rev().copied().find(|&s| s < d - 1e-3).unwrap_or(0.0)
        };
        self.props[i].depth = next;
    }

    fn nudge(&mut self, dx: f32, dd: f32) {
        if let Some(i) = self.selected {
            let p = &mut self.props[i];
            p.x = (p.x + dx).clamp(-1.0, 1.0);
            p.depth = (p.depth + dd).clamp(0.0, 1.0);
        }
    }

    /// Props in drawing order: back to front (a tie keeps the order they were added, later in front).
    fn back_to_front(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.props.len()).collect();
        order.sort_by(|&a, &b| self.props[b].depth.total_cmp(&self.props[a].depth).then(a.cmp(&b)));
        order
    }

    // roadmap: the stage's geometry. The proscenium frames an opening; the floor runs from near the opening's
    // bottom (the footlights) up to 62 % of its height (where it meets the backdrop). Depth d puts a prop's feet at
    // a straight blend between the two, and scales it from 1 at the front to FAR_SCALE at the back. Across the
    // stage, the prop's place is scaled by the same factor about the middle, so the sides converge as the floor
    // recedes, as a raked stage looks from the stalls. Sizes are fractions of the opening's height.
    fn geometry(rect: Rect) -> (Rect, f32, f32) {
        let frame = (rect.min_dim() * 0.06).clamp(6.0, 28.0);
        let opening = Rect::new(rect.x + frame, rect.y + frame * 1.4, rect.w - frame * 2.0, rect.h - frame * 1.9);
        let front = opening.bottom() - opening.h * 0.06;
        let back = opening.y + opening.h * 0.62;
        (opening, front, back)
    }

    fn pose_of(p: &Prop, opening: Rect, front: f32, back: f32) -> Pose {
        let scale = 1.0 + (FAR_SCALE - 1.0) * p.depth;
        let half = opening.w * 0.5 * 0.9;
        let feet = Vec2::new(opening.center().x + p.x * half * scale, front + (back - front) * p.depth);
        Pose {
            w: p.size.x * opening.h,
            h: p.size.y * opening.h,
            feet,
            scale,
            twist: p.twist.value,
            rock: p.rock.value * 0.12,
        }
    }

    /// The inverse of `pose_of`'s placement: a screen point on the floor to (across, depth).
    fn floor_at(&self, p: Vec2) -> (f32, f32) {
        let l = self.layout.borrow();
        let span = l.floor_front - l.floor_back;
        let depth = if span.abs() > 1e-3 { ((l.floor_front - p.y) / span).clamp(0.0, 1.0) } else { 0.0 };
        let scale = 1.0 + (FAR_SCALE - 1.0) * depth;
        let half = (l.opening.w * 0.5 * 0.9 * scale).max(1.0);
        (((p.x - l.opening.center().x) / half).clamp(-1.0, 1.0), depth)
    }

    /// The front-most prop whose drawn shape is under `p` (by its triangles from the last frame; by its box when
    /// the canvas couldn't record).
    fn prop_at(&self, p: Vec2) -> Option<usize> {
        let l = self.layout.borrow();
        self.back_to_front().into_iter().rev().find(|&i| {
            let Some((snap, pose)) = l.props.get(i) else { return false };
            let reach = l.drawn.get(i).copied().unwrap_or_else(|| pose.bounds());
            if !reach.inset(-6.0, -6.0).contains(p) {
                return false;
            }
            match snap {
                Some(s) => s.indices.chunks_exact(3).any(|t| {
                    let v = |k: u32| {
                        let q = s.vertices[k as usize].pos;
                        pose.map(Vec2::new(q[0], q[1]))
                    };
                    in_triangle(p, v(t[0]), v(t[1]), v(t[2]))
                }),
                None => pose.bounds().contains(p),
            }
        })
    }

    /// Where the curtain's cloth hangs at its present openness: the two drapes (and the whole opening once shut).
    fn drapes(opening: Rect, open: f32) -> (Rect, Rect) {
        let w = opening.w * (0.5 - 0.42 * open.clamp(0.0, 1.0));
        (Rect::new(opening.x, opening.y, w, opening.h), Rect::new(opening.right() - w, opening.y, w, opening.h))
    }

    fn where_words(p: &Prop) -> String {
        let across = if p.x < -0.33 {
            "left"
        } else if p.x > 0.33 {
            "right"
        } else {
            "centre"
        };
        let depth = if p.depth < 0.2 {
            "downstage"
        } else if p.depth > 0.8 {
            "upstage"
        } else {
            "midstage"
        };
        format!("{depth} {across}")
    }
}

/// A look's petals, their command ids prefixed so the stage knows whose they are.
fn prefix_ids(mut node: RadialNode) -> RadialNode {
    use crate::radial::RadialAction;
    node.action = match node.action {
        RadialAction::Command(id) => RadialAction::Command(format!("{LOOK}{id}")),
        RadialAction::Branch(children) => RadialAction::Branch(children.into_iter().map(prefix_ids).collect()),
    };
    node
}

fn in_triangle(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let side = |u: Vec2, v: Vec2| (v.x - u.x) * (p.y - u.y) - (v.y - u.y) * (p.x - u.x);
    let (d1, d2, d3) = (side(a, b), side(b, c), side(c, a));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

/// An ellipse's outline (shadows).
fn ellipse(c: Vec2, rx: f32, ry: f32) -> Vec<Vec2> {
    (0..24)
        .map(|i| {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            Vec2::new(c.x + a.cos() * rx, c.y + a.sin() * ry)
        })
        .collect()
}

impl Piece for Stage {
    fn title(&self) -> &str {
        &self.title
    }

    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(520.0, 360.0),
            Fold::Compact => Vec2::new(300.0, 210.0),
            Fold::Spine => Vec2::new(38.0, 38.0),
            Fold::Pip => Vec2::new(12.0, 12.0),
        }
    }

    fn wordiness(&self) -> f32 {
        0.1
    }

    fn wants_keyboard(&self) -> bool {
        self.engaged
    }

    fn take_radial_request(&mut self) -> Option<RadialRequest> {
        self.menu_request.take()
    }

    fn key(&mut self, key: Key, _rect: Rect, _fold: Fold) -> Touch {
        match key {
            Key::Enter | Key::Space => {
                self.engaged = true;
                if self.selected.is_none() {
                    self.select_next(false);
                }
                Touch::CHANGED
            }
            _ => Touch::NONE,
        }
    }

    fn input(&mut self, ev: &Event, rect: Rect, fold: Fold) -> Touch {
        if !matches!(fold, Fold::Open | Fold::Compact) {
            return match ev {
                Event::PointerDown(p) if rect.contains(*p) => Touch::UNFOLD,
                _ => Touch::NONE,
            };
        }
        // A show stops at the first touch, and that touch does nothing else.
        let touched = match *ev {
            Event::PointerDown(p) | Event::Scroll(p, _) => rect.contains(p),
            Event::Key(_) => self.engaged,
            _ => false,
        };
        if self.playing.is_some() && touched {
            self.stop();
            return Touch::CHANGED;
        }
        match *ev {
            Event::PointerDown(p) if rect.contains(p) => {
                self.engaged = true;
                let star = self.layout.borrow().star;
                if let (Some(at), Some(i)) = (star, self.selected) {
                    if at.dist(p) <= 13.0 {
                        let title = self.props[i].name.clone();
                        self.menu_request = Some(RadialRequest { anchor: p, title, nodes: self.menu_for(i), target: self.menu.clone() });
                        self.menu_prop = Some(i);
                        return Touch::CONSUMED;
                    }
                }
                if self.on_line(p) {
                    self.scrubbing = true;
                    self.scrub_to(p.x);
                    return Touch::CHANGED;
                }
                let (opening, open) = (self.layout.borrow().opening, self.curtain.value);
                let (l, r) = Self::drapes(opening, open);
                if l.contains(p) || r.contains(p) || (!self.curtain_open() && opening.contains(p)) {
                    self.toggle_curtain();
                    return Touch::CHANGED;
                }
                match self.prop_at(p) {
                    Some(i) => {
                        self.selected = Some(i);
                        let pose = self.layout.borrow().props[i].1;
                        let before = self.props[i].channels();
                        let by_look = self.props[i].look.press(pose.unmap(p), Vec2::new(pose.w, pose.h));
                        self.grip = Some(Grip { prop: i, offset: p.sub(pose.feet), from: p, moved: false, by_look, before });
                    }
                    None => self.selected = None,
                }
                Touch::CHANGED
            }
            Event::PointerMove(p) if self.scrubbing => {
                self.scrub_to(p.x);
                Touch::CHANGED
            }
            Event::PointerMove(p) => {
                let Some(g) = self.grip.as_mut() else { return Touch::NONE };
                if !g.moved && p.dist(g.from) < 3.0 {
                    return Touch::CONSUMED;
                }
                g.moved = true;
                let (i, by_look, offset) = (g.prop, g.by_look, g.offset);
                if by_look {
                    let pose = self.layout.borrow().props[i].1;
                    self.props[i].look.drag(pose.unmap(p), Vec2::new(pose.w, pose.h));
                    return Touch::CHANGED;
                }
                let (x, d) = self.floor_at(p.sub(offset));
                let prop = &mut self.props[i];
                prop.x = x;
                prop.depth = d;
                Touch::CHANGED
            }
            Event::PointerUp(_) if self.scrubbing => {
                self.scrubbing = false;
                Touch::CONSUMED
            }
            Event::PointerUp(_) if self.grip.is_some() => {
                if let Some(g) = self.grip.take() {
                    if g.by_look {
                        self.props[g.prop].look.release();
                    }
                    let frame = self.frame;
                    self.props[g.prop].key_changes(&g.before, frame);
                }
                Touch::CHANGED
            }
            Event::Scroll(p, dy) if rect.contains(p) && self.selected.is_some() => {
                // Wheel away from you: upstage. Smooth, not stopped at the five depths.
                self.edit(|s| s.nudge(0.0, dy.clamp(-3.0, 3.0) * 0.04));
                Touch::CHANGED
            }
            Event::Key(k) if self.engaged => match k {
                Key::Escape => {
                    self.engaged = false;
                    self.grip = None;
                    Touch::CHANGED
                }
                Key::Tab => {
                    self.select_next(false);
                    Touch::CHANGED
                }
                Key::BackTab => {
                    self.select_next(true);
                    Touch::CHANGED
                }
                Key::Left | Key::Right | Key::Up | Key::Down => {
                    let (dx, dd) = match k {
                        Key::Left => (-0.05, 0.0),
                        Key::Right => (0.05, 0.0),
                        Key::Up => (0.0, 0.05),
                        _ => (0.0, -0.05),
                    };
                    self.edit(|s| s.nudge(dx, dd));
                    Touch::CHANGED
                }
                Key::Delete | Key::Backspace => {
                    if self.delete_keys_here() {
                        let f = self.frame;
                        self.set_frame(f);
                    }
                    Touch::CHANGED
                }
                Key::Char(ch) => match ch.to_ascii_lowercase() {
                    'q' => {
                        self.edit(|s| s.step_depth(true));
                        Touch::CHANGED
                    }
                    'e' => {
                        self.edit(|s| s.step_depth(false));
                        Touch::CHANGED
                    }
                    'c' => {
                        self.toggle_curtain();
                        Touch::CHANGED
                    }
                    'z' => {
                        let f = self.frame.saturating_sub(self.step_frames());
                        self.set_frame(f);
                        Touch::CHANGED
                    }
                    'x' => {
                        let f = self.frame + self.step_frames();
                        self.set_frame(f);
                        Touch::CHANGED
                    }
                    'a' => {
                        self.step_at = self.step_at.saturating_sub(1);
                        Touch::CHANGED
                    }
                    's' => {
                        self.step_at = (self.step_at + 1).min(STEP_LADDER.len() - 1);
                        Touch::CHANGED
                    }
                    _ => match self.selected {
                        Some(i) => {
                            if self.edit(|s| s.props[i].look.key(ch)) {
                                Touch::CHANGED
                            } else {
                                Touch::CONSUMED
                            }
                        }
                        None => Touch::CONSUMED,
                    },
                },
                _ => Touch::NONE,
            },
            _ => Touch::NONE,
        }
    }

    // roadmap: bumps. Two props bump when they first come to overlap: their depths within BUMP_DEPTH and their
    // boxes (from the last frame) crossing. Only the moment of meeting fires (a pair remembered as touching doesn't
    // fire again until it parts), and each is kicked away from the other: the one on the left turns one way, the
    // one on the right the other. The loose springs do the rest.
    fn step(&mut self, dt: f32) {
        if !reduce_motion() {
            self.clock += dt;
        }
        while let Some(cmd) = self.menu.take() {
            self.menu_pick(&cmd);
        }
        if let Some(t) = self.playing {
            let t = t + dt * FPS as f32;
            if t >= SEQUENCE as f32 {
                self.set_frame(SEQUENCE);
                self.playing = None;
            } else {
                self.frame = t as u32;
                for p in &mut self.props {
                    p.show_time(t);
                }
                self.playing = Some(t);
            }
        }
        self.curtain.step(dt);
        for p in &mut self.props {
            p.twist.step(dt);
            p.rock.step(dt);
            p.look.step(dt);
        }
        let n = self.props.len();
        self.touching.resize(n * n, false);
        let boxes: Vec<Rect> = {
            let l = self.layout.borrow();
            (0..n).map(|i| l.props.get(i).map(|(_, pose)| pose.bounds()).unwrap_or_default()).collect()
        };
        for a in 0..n {
            for b in (a + 1)..n {
                let near = (self.props[a].depth - self.props[b].depth).abs() < BUMP_DEPTH;
                let meet = near && boxes[a].w > 0.0 && boxes[b].w > 0.0 && boxes[a].overlaps_strict(boxes[b], 1.0);
                if meet && !self.touching[a * n + b] {
                    let dir = if self.props[a].x <= self.props[b].x { -1.0 } else { 1.0 };
                    self.props[a].kick(dir);
                    self.props[b].kick(-dir);
                }
                self.touching[a * n + b] = meet;
            }
        }
    }

    fn next_frame_in(&self) -> f32 {
        let moving = self.playing.is_some() || !self.curtain.is_settled() || self.props.iter().any(|p| !p.settled());
        let live = !reduce_motion() && self.props.iter().any(|p| p.live) && self.curtain.value > 0.02;
        if moving || live {
            0.0
        } else {
            f32::INFINITY
        }
    }

    fn draw(&self, c: &mut dyn Canvas, rect: Rect, fold: Fold, theme: &Theme) {
        if !matches!(fold, Fold::Open | Fold::Compact) {
            c.fill_rounded_rect(rect, 4.0, CURTAIN_RED);
            if rect.w >= 20.0 {
                c.text(FontRole::Ui, &crate::piece::spine_letters("", &self.title), rect.center(), TEXT_NORMAL, CURTAIN_GOLD, Align::Center);
            }
            return;
        }
        let (opening, front, back) = Self::geometry(rect);

        // The proscenium and the house behind the opening.
        c.fill_rounded_rect(rect, 6.0, PROSCENIUM);
        c.fill_rect(opening, BACKDROP);
        let wall_h = back - opening.y;
        for (k, col) in [(0.0, BACKDROP_LOW), (0.5, BACKDROP)].into_iter() {
            c.fill_rect(Rect::new(opening.x, opening.y + wall_h * k, opening.w, wall_h * 0.5), col);
        }
        // The floor: a trapezoid from the footlights back, with boards converging.
        let half = opening.w * 0.5 * 0.9;
        let cx = opening.center().x;
        let far = half * FAR_SCALE / 0.9;
        let floor = [
            Vec2::new(opening.x, opening.bottom()),
            Vec2::new(opening.right(), opening.bottom()),
            Vec2::new(cx + far * 1.12, back),
            Vec2::new(cx - far * 1.12, back),
        ];
        c.fill_polygon(&floor, FLOOR);
        for k in -6..=6 {
            let t = k as f32 / 6.0;
            c.stroke_line(Vec2::new(cx + t * opening.w * 0.5, opening.bottom()), Vec2::new(cx + t * far * 1.12, back), 1.0, FLOOR_LINE);
        }

        // The props, back to front, each recorded then shown through its pose (depth, twist, rock).
        let mut layout = Layout { opening, floor_front: front, floor_back: back, props: Vec::new(), drawn: Vec::new(), line: (0.0, 0.0, 0.0), star: None };
        layout.props.resize_with(self.props.len(), || (None, Pose::default()));
        layout.drawn.resize(self.props.len(), Rect::default());
        let can_record = c.mark().is_some();
        for i in self.back_to_front() {
            let p = &self.props[i];
            let pose = Self::pose_of(p, opening, front, back);
            let selected = self.selected == Some(i);
            // Its shadow on the floor.
            let sw = pose.w * pose.scale * 0.45;
            c.fill_polygon(&ellipse(pose.feet, sw, sw * 0.18), SHADOW);
            if can_record {
                let ctx = PropCtx { rect: Rect::new(0.0, 0.0, pose.w, pose.h), t: self.clock, theme, selected };
                let snap = canvas::capture(c, Vec2::new(0.0, 0.0), |c| p.look.draw(c, &ctx));
                if let Some(s) = &snap {
                    if selected {
                        // roadmap: a halo of any shape. The silhouette (the drawing in one colour) is laid down eight
                        // times, nudged a few pixels toward each compass point, for an outer faint ring and an inner
                        // brighter one; the prop drawn over them leaves a glow its own shape all round. (Swelling
                        // the silhouette about its middle instead pushes the glow away from the far ends.)
                        for (grow, alpha) in [(6.0, 0.10), (3.0, 0.22)] {
                            let col = [theme.accent[0], theme.accent[1], theme.accent[2], alpha];
                            for k in 0..8 {
                                let (sy, sx) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                                let nudge = Vec2::new(sx * grow, sy * grow);
                                replay_as(c, s, |q| pose.map(q).add(nudge), col);
                            }
                        }
                    }
                    c.replay(s, &|q| pose.map(q));
                    let b = pose.bounds();
                    let (mut lo, mut hi) = (Vec2::new(b.x, b.y), Vec2::new(b.right(), b.bottom()));
                    for v in &s.vertices {
                        let q = pose.map(Vec2::new(v.pos[0], v.pos[1]));
                        lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
                        hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
                    }
                    layout.drawn[i] = Rect::new(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y);
                }
                layout.props[i] = (snap, pose);
            } else {
                let b = pose.bounds();
                if selected {
                    c.stroke_rounded_rect(b.inset(-3.0, -3.0), 4.0, 2.0, theme.accent);
                }
                p.look.draw(c, &PropCtx { rect: b, t: self.clock, theme, selected });
                layout.props[i] = (None, pose);
                layout.drawn[i] = b;
            }
        }
        *self.layout.borrow_mut() = layout;

        // The curtain, in front of everything: two drapes with folds, and a pelmet across the top.
        let open = self.curtain.value;
        let (l, r) = Self::drapes(opening, open);
        for (d, from_left) in [(l, true), (r, false)] {
            if d.w < 0.5 {
                continue;
            }
            c.fill_rect(d, CURTAIN_RED);
            let folds = ((d.w / 18.0).ceil() as usize).max(1);
            for k in 0..folds {
                let x = d.x + (k as f32 + 0.5) * d.w / folds as f32;
                c.stroke_line(Vec2::new(x, d.y), Vec2::new(x, d.bottom()), (d.w / folds as f32 * 0.35).max(1.0), CURTAIN_FOLD);
            }
            let edge = if from_left { d.right() } else { d.x };
            c.stroke_line(Vec2::new(edge, d.y), Vec2::new(edge, d.bottom()), 2.0, CURTAIN_GOLD);
        }
        let pelmet = Rect::new(rect.x, rect.y, rect.w, opening.y - rect.y + opening.h * 0.07);
        c.fill_rect(pelmet, CURTAIN_RED);
        let scallops = ((pelmet.w / 40.0).round() as usize).max(3);
        for k in 0..scallops {
            let w = pelmet.w / scallops as f32;
            c.fill_circle(Vec2::new(pelmet.x + (k as f32 + 0.5) * w, pelmet.bottom()), w * 0.5, CURTAIN_RED);
        }
        c.stroke_line(Vec2::new(pelmet.x, pelmet.bottom() - 3.0), Vec2::new(pelmet.right(), pelmet.bottom() - 3.0), 2.0, CURTAIN_GOLD);

        // roadmap: the timeline, in the pelmet under the title. A glowing gold line spans the opening (less room at
        // the right for the time and step): wide faint strokes under a bright core, so it reads at a glance as
        // something to take hold of. A tick stands at every frame the selected prop has a key (any prop's, fainter,
        // when none is selected); the bead sits at the bead's frame, haloed, and ringed while playing.
        let line_y = pelmet.y + pelmet.h * 0.66;
        let (x0, x1) = (opening.x + 16.0, opening.right() - 130.0);
        if x1 > x0 + 40.0 {
            let at = |f: u32| x0 + (x1 - x0) * f as f32 / SEQUENCE as f32;
            let (a, b) = (Vec2::new(x0, line_y), Vec2::new(x1, line_y));
            for (w, alpha) in [(11.0, 0.10), (6.0, 0.22)] {
                c.stroke_line(a, b, w, [GLOW[0], GLOW[1], GLOW[2], alpha]);
            }
            c.stroke_line(a, b, 2.5, GLOW);
            for k in 0..=20 {
                let x = at(k * FPS);
                let tall = if k % 5 == 0 { 4.0 } else { 2.0 };
                c.stroke_line(Vec2::new(x, line_y - tall), Vec2::new(x, line_y + tall), 1.0, GLOW);
            }
            let mut ticks: Vec<(u32, bool)> = Vec::new();
            for (i, p) in self.props.iter().enumerate() {
                let mine = self.selected.is_none_or(|s| s == i);
                for t in &p.tracks {
                    ticks.extend(t.keys().iter().map(|k| (k.0, mine)));
                }
            }
            for (f, mine) in ticks {
                let col = if mine { KEY_MARK } else { [KEY_MARK[0], KEY_MARK[1], KEY_MARK[2], 0.25] };
                c.stroke_line(Vec2::new(at(f), line_y - 7.0), Vec2::new(at(f), line_y - 2.0), 2.0, col);
            }
            let bead = Vec2::new(at(self.frame), line_y);
            for (r, alpha) in [(15.0, 0.12), (11.0, 0.25)] {
                c.fill_circle(bead, r, [GLOW[0], GLOW[1], GLOW[2], alpha]);
            }
            c.fill_circle(bead, 7.5, GLOW);
            c.fill_circle(bead, 3.0, CURTAIN_RED);
            if self.playing.is_some() {
                c.stroke_circle(bead, 11.0, 1.8, GLOW);
            }
            let words = format!("{}  ·  step {}", timeline::seconds(self.frame), timeline::step_words(self.step_frames()));
            c.text(FontRole::Ui, &words, Vec2::new(x1 + 12.0, line_y), TEXT_SMALL, CAPTION, Align::Left);
            self.layout.borrow_mut().line = (x0, x1, line_y);
        }

        // The title on the pelmet; the selected prop's name and place at the foot of the stage.
        c.text(FontRole::Ui, &self.title, Vec2::new(rect.center().x, pelmet.y + pelmet.h * 0.28), TEXT_NORMAL, CURTAIN_GOLD, Align::Center);
        if let Some(p) = self.selected() {
            if self.curtain_open() {
                let words = format!("{} · {}", p.name, Self::where_words(p));
                c.text(FontRole::Ui, &words, Vec2::new(opening.x + 8.0, opening.bottom() - 9.0), TEXT_SMALL, CAPTION, Align::Left);
            }
        }
        // The selected prop's star, at its shape's top corner (kept inside the opening), while the curtain is up.
        let star = match self.selected {
            Some(i) if self.curtain.value > 0.9 && self.curtain_open() => {
                let d = self.layout.borrow().drawn.get(i).copied().unwrap_or_default();
                let at = Vec2::new((d.right() + 4.0).min(opening.right() - 16.0), (d.y + 4.0).max(opening.y + 16.0));
                crate::pages::menu_star(c, at, theme.ink);
                Some(at)
            }
            _ => None,
        };
        self.layout.borrow_mut().star = star;
        if self.engaged {
            c.stroke_rounded_rect(rect.inset(1.0, 1.0), 6.0, 2.0, theme.accent);
        }
    }

    fn describe(&self) -> Description {
        let curtain = if self.curtain_open() { "curtain open" } else { "curtain closed" };
        let at = format!("{} of {}{}", timeline::seconds(self.frame), timeline::seconds(SEQUENCE), if self.playing() { ", playing" } else { "" });
        let state = format!("{curtain}, {at}");
        let mut d = Description::new(Role::Generic, self.title.clone()).value(match self.selected() {
            Some(p) => match p.look.words() {
                Some(w) => format!("{state}; {} selected, {}, {w}", p.name, Self::where_words(p)),
                None => format!("{state}; {} selected, {}", p.name, Self::where_words(p)),
            },
            None => format!("{state}; {} on stage", self.props.len()),
        });
        let list: Vec<String> = self.props.iter().map(|p| format!("{}, {}", p.name, Self::where_words(p))).collect();
        d = d.text(list.join(". "));
        d
    }
}

/// Replay a recorded drawing in one colour (a silhouette).
fn replay_as(c: &mut dyn Canvas, s: &Snapshot, map: impl Fn(Vec2) -> Vec2, color: [f32; 4]) {
    let verts: Vec<Vertex> = s
        .vertices
        .iter()
        .map(|v| {
            let p = map(Vec2::new(v.pos[0], v.pos[1]));
            Vertex { pos: [p.x, p.y], color }
        })
        .collect();
    c.push_raw_triangles(&verts, &s.indices);
}

const PROSCENIUM: [f32; 4] = [0.20, 0.07, 0.05, 1.0];
const BACKDROP: [f32; 4] = [0.36, 0.44, 0.58, 1.0];
const BACKDROP_LOW: [f32; 4] = [0.30, 0.37, 0.50, 1.0];
const FLOOR: [f32; 4] = [0.46, 0.31, 0.18, 1.0];
const FLOOR_LINE: [f32; 4] = [0.33, 0.21, 0.11, 0.8];
const SHADOW: [f32; 4] = [0.0, 0.0, 0.0, 0.28];
const CURTAIN_RED: [f32; 4] = [0.52, 0.06, 0.08, 1.0];
const CURTAIN_FOLD: [f32; 4] = [0.38, 0.03, 0.05, 0.9];
const CURTAIN_GOLD: [f32; 4] = [0.86, 0.68, 0.30, 1.0];
const CAPTION: [f32; 4] = [0.96, 0.92, 0.82, 0.92];
/// The timeline's glowing gold: brighter than the curtain's trim, so it reads as a control.
const GLOW: [f32; 4] = [1.0, 0.84, 0.36, 1.0];
const KEY_MARK: [f32; 4] = [0.98, 0.62, 0.18, 1.0];

#[cfg(test)]
mod tests {
    use super::*;

    fn block(c: &mut dyn Canvas, g: &PropCtx<'_>) {
        c.fill_rect(g.rect, [0.8, 0.7, 0.5, 1.0]);
    }

    fn stage() -> Stage {
        let mut s = Stage::new("Test");
        s.prop("Chair", block).at(-0.5, 0.5).size(0.2, 0.25);
        s.prop("Figure", block).at(0.5, 0.25).size(0.15, 0.5);
        s
    }

    /// Draw once into a real canvas so the stage has a layout (and recorded shapes) to click on.
    fn draw_once(s: &Stage, rect: Rect) {
        let mut text = crate::text::TextEngine::new();
        let mut c = crate::canvas::MeshCanvas::with_text_scale(Vec2::new(rect.right(), rect.bottom()), &mut text, 1.0);
        s.draw(&mut c, rect, Fold::Open, &Theme::default());
    }

    const AREA: Rect = Rect { x: 0.0, y: 0.0, w: 640.0, h: 420.0 };

    #[test]
    fn props_are_drawn_back_to_front_and_shrink_with_depth() {
        let mut s = stage();
        assert_eq!(s.back_to_front(), vec![0, 1], "the chair (further back) first");
        s.props[1].depth = 0.9;
        assert_eq!(s.back_to_front(), vec![1, 0]);
        let (o, f, b) = Stage::geometry(AREA);
        let near = Stage::pose_of(&s.props[0], o, f, b);
        let far = Stage::pose_of(&s.props[1], o, f, b);
        assert!(far.scale < near.scale && far.feet.y < near.feet.y, "further back: smaller, feet higher");
    }

    #[test]
    fn q_and_e_snap_between_the_five_depths() {
        let mut s = stage();
        s.selected = Some(0);
        s.props[0].depth = 0.3;
        s.step_depth(true);
        assert_eq!(s.props[0].depth, 0.5);
        s.step_depth(true);
        s.step_depth(true);
        s.step_depth(true);
        assert_eq!(s.props[0].depth, 1.0, "stops at the back");
        s.step_depth(false);
        assert_eq!(s.props[0].depth, 0.75);
    }

    #[test]
    fn a_click_picks_the_front_most_shape_and_misses_empty_floor() {
        let mut s = stage();
        draw_once(&s, AREA);
        let fig = s.layout.borrow().props[1].1.bounds();
        assert_eq!(s.prop_at(fig.center()), Some(1));
        let (o, _, _) = Stage::geometry(AREA);
        assert_eq!(s.prop_at(Vec2::new(o.center().x, o.bottom() - 4.0)), None, "bare floor");
        // Put the chair right in front of the figure: now the chair is what's under the pointer.
        s.props[0].x = s.props[1].x;
        s.props[0].depth = 0.0;
        draw_once(&s, AREA);
        let chair = s.layout.borrow().props[0].1.bounds();
        assert_eq!(s.prop_at(chair.center()), Some(0));
        s.input(&Event::PointerDown(chair.center()), AREA, Fold::Open);
        assert_eq!(s.selected().map(|p| p.name()), Some("Chair"));
        assert!(s.wants_keyboard(), "a click engages the stage");
    }

    #[test]
    fn dragging_moves_across_and_in_depth_and_the_wheel_moves_smoothly() {
        let mut s = stage();
        draw_once(&s, AREA);
        let grab = s.layout.borrow().props[1].1.bounds().center();
        s.input(&Event::PointerDown(grab), AREA, Fold::Open);
        let before = (s.props[1].x, s.props[1].depth);
        s.input(&Event::PointerMove(Vec2::new(grab.x - 120.0, grab.y - 40.0)), AREA, Fold::Open);
        s.input(&Event::PointerUp(Vec2::new(grab.x - 120.0, grab.y - 40.0)), AREA, Fold::Open);
        assert!(s.props[1].x < before.0 - 0.2, "dragged left");
        assert!(s.props[1].depth > before.1 + 0.05, "and upstage");
        let d = s.props[1].depth;
        s.input(&Event::Scroll(AREA.center(), 1.0), AREA, Fold::Open);
        assert!((s.props[1].depth - (d + 0.04)).abs() < 1e-4, "one notch: a little, not a whole stop");
        for _ in 0..100 {
            s.input(&Event::Scroll(AREA.center(), 3.0), AREA, Fold::Open);
        }
        assert_eq!(s.props[1].depth, 1.0, "never past the backdrop");
    }

    #[test]
    fn the_curtain_toggles_by_key_and_by_click_and_hides_the_props_from_clicks() {
        let mut s = stage();
        draw_once(&s, AREA);
        s.engaged = true;
        s.input(&Event::Key(Key::Char('c')), AREA, Fold::Open);
        assert!(!s.curtain_open());
        let fig = s.layout.borrow().props[1].1.bounds().center();
        s.selected = None;
        s.input(&Event::PointerDown(fig), AREA, Fold::Open);
        assert!(s.curtain_open() && s.selected.is_none(), "a click on the closed curtain opens it, selects nothing");
    }

    #[test]
    fn props_meeting_at_the_same_depth_bump_once() {
        let mut s = stage();
        s.props[1].depth = s.props[0].depth;
        s.props[1].x = s.props[0].x + 0.02;
        draw_once(&s, AREA);
        s.step(0.016);
        assert!(!s.props[0].settled() && !s.props[1].settled(), "both knocked");
        assert!(s.props[0].twist.vel * s.props[1].twist.vel < 0.0, "turned opposite ways");
        for _ in 0..400 {
            s.step(0.016);
        }
        assert!(s.props[0].settled(), "rings down, and staying together doesn't knock again");
        // Far apart in depth: no bump.
        let mut s = stage();
        s.props[1].x = s.props[0].x;
        draw_once(&s, AREA);
        s.step(0.016);
        assert!(s.props[0].settled());
    }

    #[test]
    fn it_says_what_is_where() {
        let mut s = stage();
        s.selected = Some(1);
        let d = s.describe();
        assert_eq!(d.value.as_deref(), Some("curtain open, 0.00 s of 20.00 s; Figure selected, midstage right"));
        assert!(d.text.unwrap().contains("Chair, midstage left"));
    }

    /// A look that keeps a handle, to see the stage hand it the pointer in its own box's pixels.
    struct Knob {
        at: std::rc::Rc<std::cell::Cell<Vec2>>,
        pressed: std::rc::Rc<std::cell::Cell<bool>>,
    }

    impl Look for Knob {
        fn draw(&self, c: &mut dyn Canvas, g: &PropCtx<'_>) {
            c.fill_rect(g.rect, [0.5, 0.5, 0.5, 1.0]);
        }
        fn press(&mut self, at: Vec2, size: Vec2) -> bool {
            self.at.set(at);
            self.pressed.set(true);
            at.y < size.y * 0.5 // the top half is a handle; the bottom moves the prop
        }
        fn drag(&mut self, at: Vec2, _size: Vec2) {
            self.at.set(at);
        }
        fn key(&mut self, ch: char) -> bool {
            ch == 'k'
        }
        fn words(&self) -> Option<String> {
            Some(if self.pressed.get() && self.at.get().x < -100.0 { "twiddled" } else { "knobbly" }.into())
        }
        fn menu(&self) -> Vec<RadialNode> {
            vec![RadialNode::leaf("Twiddle", "twiddle")]
        }
        fn menu_pick(&mut self, id: &str) -> bool {
            if id == "twiddle" {
                self.pressed.set(true);
                self.at.set(Vec2::new(-999.0, 0.0));
            }
            true
        }
    }

    #[test]
    fn unmap_undoes_map_through_depth_twist_and_rock() {
        let pose = Pose { w: 80.0, h: 200.0, feet: Vec2::new(300.0, 400.0), scale: 0.7, twist: 0.6, rock: -0.1 };
        for p in [Vec2::new(0.0, 0.0), Vec2::new(80.0, 200.0), Vec2::new(31.0, 77.0)] {
            let back = pose.unmap(pose.map(p));
            assert!(back.dist(p) < 1e-3, "{p:?} came back as {back:?}");
        }
    }

    #[test]
    fn a_look_gets_its_handles_its_keys_and_its_say() {
        let at = std::rc::Rc::new(std::cell::Cell::new(Vec2::new(-1.0, -1.0)));
        let pressed = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut s = Stage::new("Test");
        s.prop("Knob", Knob { at: at.clone(), pressed: pressed.clone() }).at(0.0, 0.0).size(0.2, 0.5);
        draw_once(&s, AREA);
        let b = s.layout.borrow().props[0].1.bounds();
        // The top half: the look takes the drag, and the prop stays put.
        let grab = Vec2::new(b.center().x, b.y + b.h * 0.25);
        s.input(&Event::PointerDown(grab), AREA, Fold::Open);
        assert!(pressed.get());
        let (w, h) = (s.layout.borrow().props[0].1.w, s.layout.borrow().props[0].1.h);
        assert!((at.get().x - w * 0.5).abs() < 1.0 && (at.get().y - h * 0.25).abs() < 1.0, "in its own pixels: {:?}", at.get());
        s.input(&Event::PointerMove(Vec2::new(grab.x + 30.0, grab.y)), AREA, Fold::Open);
        s.input(&Event::PointerUp(Vec2::new(grab.x + 30.0, grab.y)), AREA, Fold::Open);
        assert_eq!(s.props[0].x, 0.0, "the look had it, not the stage");
        assert!(at.get().x > w * 0.5 + 20.0);
        // The bottom half: the stage moves the prop.
        let low = Vec2::new(b.center().x, b.y + b.h * 0.8);
        s.input(&Event::PointerDown(low), AREA, Fold::Open);
        s.input(&Event::PointerMove(Vec2::new(low.x + 60.0, low.y)), AREA, Fold::Open);
        assert!(s.props[0].x > 0.05);
        assert_eq!(s.input(&Event::Key(Key::Char('k')), AREA, Fold::Open), Touch::CHANGED);
        assert!(s.describe().value.unwrap().ends_with("knobbly"));
    }


    #[test]
    fn an_edit_is_keyed_at_the_bead_and_earlier_moments_keep_their_old_value() {
        let mut s = stage();
        s.engaged = true;
        s.selected = Some(0);
        let start = s.props[0].x;
        s.set_frame(120);
        s.input(&Event::Key(Key::Right), AREA, Fold::Open);
        let moved = s.props[0].x;
        assert!(moved > start);
        let keys = s.props[0].tracks()[0].keys().to_vec();
        assert_eq!(keys, vec![(0, start), (120, moved)], "keyed at the bead, the old place kept at the top");
        assert!(s.props[0].tracks()[1].is_empty(), "depth wasn't touched, so it isn't keyed");
        s.set_frame(0);
        assert_eq!(s.props[0].x, start, "scrubbing back shows it where it was");
        s.set_frame(60);
        assert!(s.props[0].x > start && s.props[0].x < moved, "and on its way in between");
        // Delete takes the bead's keys away.
        s.set_frame(120);
        s.input(&Event::Key(Key::Delete), AREA, Fold::Open);
        assert_eq!(s.props[0].tracks()[0].keys(), &[(0, start)]);
    }

    #[test]
    fn z_x_step_the_bead_and_a_s_change_the_step() {
        let mut s = stage();
        s.engaged = true;
        let press = |s: &mut Stage, ch: char| {
            s.input(&Event::Key(Key::Char(ch)), AREA, Fold::Open);
        };
        press(&mut s, 'x');
        assert_eq!(s.frame(), 15, "a quarter second to start");
        press(&mut s, 's');
        assert_eq!(s.step_frames(), 20);
        press(&mut s, 'x');
        assert_eq!(s.frame(), 35);
        for _ in 0..30 {
            press(&mut s, 'a');
        }
        assert_eq!(s.step_frames(), 1, "the ladder's bottom");
        press(&mut s, 'z');
        assert_eq!(s.frame(), 34);
        for _ in 0..30 {
            press(&mut s, 's');
        }
        for _ in 0..10 {
            press(&mut s, 'x');
        }
        assert_eq!(s.frame(), SEQUENCE, "never past the end");
    }

    #[test]
    fn reopening_the_curtain_plays_from_the_top_until_anything_is_touched() {
        let mut s = stage();
        draw_once(&s, AREA);
        s.engaged = true;
        s.set_frame(300);
        s.input(&Event::Key(Key::Char('c')), AREA, Fold::Open);
        assert!(!s.playing(), "closing doesn't play");
        s.input(&Event::Key(Key::Char('c')), AREA, Fold::Open);
        assert!(s.playing() && s.frame() == 0, "opening plays from the top");
        for _ in 0..60 {
            s.step(1.0 / 60.0);
        }
        assert!((59..=61).contains(&s.frame()), "at normal speed: {}", s.frame());
        let before = s.props.iter().map(|p| p.x).collect::<Vec<_>>();
        s.input(&Event::PointerDown(AREA.center()), AREA, Fold::Open);
        assert!(!s.playing(), "a touch stops it");
        assert_eq!(s.props.iter().map(|p| p.x).collect::<Vec<_>>(), before, "and does nothing else");
        // Left alone it runs to the end and stops there.
        s.play_from_top();
        for _ in 0..(SEQUENCE + 10) {
            s.step(1.0 / 60.0);
        }
        assert!(!s.playing() && s.frame() == SEQUENCE);
    }

    #[test]
    fn dragging_the_bead_scrubs() {
        let mut s = stage();
        draw_once(&s, AREA);
        let (x0, x1, y) = s.layout.borrow().line;
        s.input(&Event::PointerDown(Vec2::new(x0, y)), AREA, Fold::Open);
        assert_eq!(s.frame(), 0);
        s.input(&Event::PointerMove(Vec2::new((x0 + x1) * 0.5, y + 30.0)), AREA, Fold::Open);
        assert_eq!(s.frame(), SEQUENCE / 2, "follows the pointer across, wherever it wanders up and down");
        s.input(&Event::PointerUp(Vec2::new((x0 + x1) * 0.5, y)), AREA, Fold::Open);
        assert!(s.selected.is_none(), "grabbing the bead selects nothing");
    }


    #[test]
    fn a_selected_prop_wears_a_star_whose_menu_acts_and_keys() {
        let mut s = Stage::new("Test");
        s.prop("Knob", Knob { at: Default::default(), pressed: Default::default() }).at(0.0, 0.25).size(0.2, 0.5);
        s.selected = Some(0);
        draw_once(&s, AREA);
        let star = s.layout.borrow().star.expect("a star on the selected prop");
        assert_eq!(s.input(&Event::PointerDown(star), AREA, Fold::Open), Touch::CONSUMED);
        let req = s.take_radial_request().expect("the menu opens");
        assert_eq!(req.title, "Knob");
        let labels: Vec<&str> = req.nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(labels, ["Send back", "Bring forward", "Key the pose here", "Clear keys", "Twiddle"]);
        // Its look's petal comes back to the look, prefixed and unprefixed again.
        req.target.send("look.twiddle");
        s.step(0.016);
        assert_eq!(s.props[0].look.words().as_deref(), Some("twiddled"));
        // Send back moves it a depth, keyed at the bead.
        s.set_frame(30);
        req.target.send(CMD_BACK);
        s.step(0.016);
        assert_eq!(s.props[0].depth, 0.5);
        assert_eq!(s.props[0].tracks()[1].keys(), &[(0, 0.25), (30, 0.5)]);
        // Key the pose here, then clear all.
        s.set_frame(60);
        req.target.send(CMD_KEY_ALL);
        s.step(0.016);
        assert!(s.props[0].tracks()[0].keys().iter().any(|k| k.0 == 60), "across keyed too");
        req.target.send(CMD_CLEAR_ALL);
        s.step(0.016);
        assert!(s.props[0].tracks().is_empty());
        // No star with nothing selected, or with the curtain shut.
        s.selected = None;
        draw_once(&s, AREA);
        assert!(s.layout.borrow().star.is_none());
    }

}
