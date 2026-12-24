// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! A paper vaudeville stage (`cargo run --example vaudeville`).
//!
//! Two paper puppets, a dancer and a pinker, plaid-er princess, and a chair, on a stage with a curtain.
//!
//! - Click a prop to select it (it glows); Tab steps through them; Escape lets the stage go.
//! - Drag a puppet's body (or the chair) to move it: sideways across the stage, up and down for depth. Arrow keys
//!   nudge it; Q sends it upstage, E brings it downstage (five depths); the scroll wheel moves it smoothly.
//! - Drag a puppet's hand or foot: the elbow or knee bends to follow (one way only, as a person's do). Drag its
//!   head to tilt it. A selected puppet shows its gaze point (a small ring): drag that to say where it looks.
//! - Click a puppet's head and a row of numbers appears above it: 1–6 are its expressions (normal, happy, surprised,
//!   scared, mad, suave), 7 closes or opens its eyes. Click one, or press the key (B works for the eyes too).
//! - A picked-up prop wears a small star at its top corner: its menu sends it back or forward, keys its whole pose,
//!   clears keys, and for a puppet changes its face, sets it looking out, or stands it up straight.
//! - C, or a click on the curtain, opens and closes the curtain.
//! - Knock two props together at the same depth: both wobble and half-turn, like paper.
//!
//! - The glowing bead on the gold line in the curtain, under the title, is the time. Pose at one moment, step on (X, or drag the bead), pose
//!   again: each change is keyed where the bead is. Z steps back; A and S change the step (15 frames to start).
//!   Delete removes the selected prop's keys at the bead.
//! - Close the curtain and open it again: the dance plays from the top, until you touch anything.
//! - The Stagehand's Book, standing closed at the right, says all this a page at a time.
//!
//! Between keys the puppets ease from pose to pose; physics (swing, momentum, rubber bands) comes next.

use std::f32::consts::{FRAC_PI_2, PI};

use paperpulp_core::motion::reduce_motion;
use paperpulp_core::{Align, Book, Canvas, Desk, FontRole, Look, Plaid, PropCtx, RadialNode, Rect, Sett, Shelf, Stage, Vec2};
use paperpulp_desktop::DesktopApp;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stage = Stage::new("The Paper Palace");
    stage.prop("Chair", chair).at(0.62, 0.7).size(0.2, 0.31);
    stage.prop("Dancer", Puppet::new(Costume::Dancer)).at(-0.3, 0.2).size(0.16, 0.6);
    stage.prop("Princess", Puppet::new(Costume::Princess)).at(0.15, 0.25).size(0.15, 0.56);

    let mut desk = Desk::new();
    desk.add(stage);
    // The stagehand's book stands closed at the right: how everything works, a page at a time.
    let shelf = Shelf::new();
    desk.add(Book::new("The Stagehand's Book", help_text()).with_cover([0.30, 0.05, 0.06]).on_shelf(&shelf));
    DesktopApp::new("Vaudeville", desk).with_size(900.0, 580.0).run()?;
    Ok(())
}

/// The stagehand's book: vaudeville_help.txt beside this file (edit it freely), its `---` lines page breaks.
fn help_text() -> String {
    // By line, not by "\n---\n": a Windows checkout may hand us \r\n endings.
    include_str!("vaudeville_help.txt").lines().map(|l| if l.trim() == "---" { "\x0C" } else { l }).collect::<Vec<_>>().join("\n")
}

// ---------------------------------------------------------------------------------------------------------------
// The rig.
//
// roadmap: rig space. A puppet is drawn in units of its own height, origin at its feet's middle, y down (as on
// screen), so a standing puppet spans y from about −1 to 0. Angles say which way a part points: 0 is straight down,
// a quarter turn positive points right as the audience sees it, so a direction is (sin a, cos a). Each joint keeps
// its angle relative to its parent (an arm hangs from the torso, a forearm from the upper arm); forward kinematics
// adds them up from the hips. "Side 0" is the one on the audience's left, side 1 their right.
// ---------------------------------------------------------------------------------------------------------------

const HIPS_Y: f32 = -0.47;
const TORSO: f32 = 0.27;
const NECK: f32 = 0.035;
/// Big heads and bigger eyes: appealing, and a gaze still reads at the back of the stage.
const HEAD_R: f32 = 0.105;
const SHOULDER_W: f32 = 0.085;
const UPPER_ARM: f32 = 0.15;
const FOREARM: f32 = 0.14;
const HIP_W: f32 = 0.045;
const THIGH: f32 = 0.235;
const SHIN: f32 = 0.215;
const FOOT: f32 = 0.055;
/// Elbows and knees bend one way only: their angle (signed toward the body's middle) stays in this range.
const ELBOW_BEND: (f32, f32) = (-0.05, 2.6);
const KNEE_BEND: (f32, f32) = (-0.05, 2.2);
/// How far the head tilts either way.
const HEAD_TILT: f32 = 0.6;

fn dir(a: f32) -> Vec2 {
    Vec2::new(a.sin(), a.cos())
}

/// The angle of the direction from `a` to `b` (the inverse of `dir`).
fn angle_to(a: Vec2, b: Vec2) -> f32 {
    (b.x - a.x).atan2(b.y - a.y)
}

fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(2.0 * PI) - PI
}

/// "Toward the middle" for each side: side 0's limbs bend toward +x, side 1's toward −x.
const INWARD: [f32; 2] = [1.0, -1.0];

/// Joint angles, each relative to its parent part.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Joints {
    /// The torso's lean from upright.
    lean: f32,
    head: f32,
    shoulder: [f32; 2],
    elbow: [f32; 2],
    hip: [f32; 2],
    knee: [f32; 2],
}

impl Joints {
    fn standing() -> Self {
        Joints {
            lean: 0.0,
            head: 0.0,
            shoulder: [-0.16, 0.16],
            elbow: [0.18, -0.18],
            hip: [-0.05, 0.05],
            knee: [0.0, 0.0],
        }
    }
}

/// Where every joint is, worked out from the angles.
#[derive(Copy, Clone, Debug)]
struct Skeleton {
    hips: Vec2,
    neck: Vec2,
    head: Vec2,
    /// The head's turn from upright (the face's features turn with it).
    head_turn: f32,
    /// The torso's "down": arms and legs hang from it.
    hang: f32,
    /// Sideways across the body, toward side 0.
    across: Vec2,
    shoulder: [Vec2; 2],
    elbow: [Vec2; 2],
    hand: [Vec2; 2],
    hip: [Vec2; 2],
    knee: [Vec2; 2],
    ankle: [Vec2; 2],
    toe: [Vec2; 2],
    upper_arm: [f32; 2],
    thigh: [f32; 2],
}

impl Skeleton {
    fn of(j: &Joints) -> Self {
        let hips = Vec2::new(0.0, HIPS_Y);
        let up = PI + j.lean;
        let hang = up - PI;
        let neck = hips.add(dir(up).scale(TORSO));
        let across = dir(up + FRAC_PI_2);
        let head_dir = up + j.head;
        let head = neck.add(dir(head_dir).scale(NECK + HEAD_R));
        let mut s = Skeleton {
            hips,
            neck,
            head,
            head_turn: j.lean + j.head,
            hang,
            across,
            shoulder: [Vec2::default(); 2],
            elbow: [Vec2::default(); 2],
            hand: [Vec2::default(); 2],
            hip: [Vec2::default(); 2],
            knee: [Vec2::default(); 2],
            ankle: [Vec2::default(); 2],
            toe: [Vec2::default(); 2],
            upper_arm: [0.0; 2],
            thigh: [0.0; 2],
        };
        #[allow(clippy::needless_range_loop)] // `side` picks the same limb from a dozen arrays
        for side in 0..2 {
            let out = if side == 0 { 1.0 } else { -1.0 };
            s.shoulder[side] = neck.add(dir(up).scale(-0.03)).add(across.scale(out * SHOULDER_W));
            s.upper_arm[side] = hang + j.shoulder[side];
            s.elbow[side] = s.shoulder[side].add(dir(s.upper_arm[side]).scale(UPPER_ARM));
            s.hand[side] = s.elbow[side].add(dir(s.upper_arm[side] + j.elbow[side]).scale(FOREARM));
            s.hip[side] = hips.add(across.scale(out * HIP_W));
            s.thigh[side] = hang + j.hip[side];
            s.knee[side] = s.hip[side].add(dir(s.thigh[side]).scale(THIGH));
            let shin = s.thigh[side] + j.knee[side];
            s.ankle[side] = s.knee[side].add(dir(shin).scale(SHIN));
            // Feet point outward, at right angles to the shin.
            s.toe[side] = s.ankle[side].add(dir(shin - INWARD[side] * FRAC_PI_2).scale(FOOT));
        }
        s
    }

    /// A point given in the head's own frame (origin its middle, unturned) to rig space.
    fn on_head(&self, p: Vec2) -> Vec2 {
        let (sn, cs) = self.head_turn.sin_cos();
        // Turn by the head's angle; with y down, dir(π + t) is the head's "up".
        Vec2::new(self.head.x + p.x * cs - p.y * sn, self.head.y + p.x * sn + p.y * cs)
    }

    /// The inverse of `on_head`: rig space to the head's own frame.
    fn head_local(&self, p: Vec2) -> Vec2 {
        let (sn, cs) = self.head_turn.sin_cos();
        let (x, y) = (p.x - self.head.x, p.y - self.head.y);
        Vec2::new(x * cs + y * sn, -x * sn + y * cs)
    }
}

// roadmap: two-bone reach (the elbow or knee works itself out). From the root joint R to the target T at distance d
// (held just inside what the two bones can span), the triangle of the two bones and RT fixes the angle at R by the
// law of cosines: cos α = (a² + d² − b²) / 2ad. The upper bone points along RT turned by +α or −α; of the two, keep
// the one whose middle joint then bends the allowed way (toward the body's middle, within its range). If neither
// does, point the limb straight at the target. A target out of reach is first pulled in along RT to that distance,
// so the limb straightens toward it rather than kinking. Returns the parent-relative angles (upper, middle).
#[allow(clippy::too_many_arguments)] // two bones, their joint's range and which way is in: all of them matter
fn reach(root: Vec2, target: Vec2, a: f32, b: f32, parent: f32, inward: f32, range: (f32, f32)) -> (f32, f32) {
    let d = root.dist(target).clamp((a - b).abs() + 1e-3, a + b - 1e-3);
    let base = angle_to(root, target);
    // Out of reach, aim at the nearest point the limb can touch, on the way to the target.
    let target = root.add(dir(base).scale(d));
    let alpha = ((a * a + d * d - b * b) / (2.0 * a * d)).clamp(-1.0, 1.0).acos();
    for sign in [1.0, -1.0] {
        let upper = base + sign * alpha;
        let mid = root.add(dir(upper).scale(a));
        let bend = wrap(angle_to(mid, target) - upper);
        let signed = bend * inward;
        if signed >= range.0 - 1e-4 && signed <= range.1 + 1e-4 {
            return (wrap(upper - parent), bend);
        }
    }
    (wrap(base - parent), 0.0)
}

// ---------------------------------------------------------------------------------------------------------------
// The face.
// ---------------------------------------------------------------------------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Expression {
    Normal,
    Happy,
    Surprised,
    Scared,
    Mad,
    Suave,
}

impl Expression {
    const ALL: [Expression; 6] =
        [Expression::Normal, Expression::Happy, Expression::Surprised, Expression::Scared, Expression::Mad, Expression::Suave];

    fn word(self) -> &'static str {
        match self {
            Expression::Normal => "normal",
            Expression::Happy => "happy",
            Expression::Surprised => "surprised",
            Expression::Scared => "scared",
            Expression::Mad => "mad",
            Expression::Suave => "suave",
        }
    }

    /// roadmap: an expression is a handful of numbers, and the brows do most of the telling: mad is brows down and
    /// in, scared up and pinched, surprised high and round, suave one cocked over half-lidded eyes and a smirk. The
    /// face blends between them, number by number, so changing expression never snaps.
    fn shape(self) -> Face {
        let f = Face::default();
        match self {
            Expression::Normal => Face { smile: 0.25, ..f },
            Expression::Happy => Face { brow_raise: 0.25, eye_open: 0.9, smile: 1.0, mouth_open: 0.3, mouth_width: 1.2, ..f },
            Expression::Surprised => Face { brow_raise: 1.0, eye_open: 1.25, mouth_open: 0.8, mouth_width: 0.8, ..f },
            Expression::Scared => {
                Face { brow_raise: 0.6, brow_tilt: 1.0, eye_open: 1.15, smile: -0.5, mouth_open: 0.45, mouth_width: 1.05, ..f }
            }
            Expression::Mad => Face { brow_raise: -0.35, brow_tilt: -1.0, eye_open: 0.85, smile: -0.7, mouth_open: 0.1, ..f },
            Expression::Suave => Face { brow_cock: 1.0, eye_open: 0.72, smile: 0.35, smirk: 1.0, mouth_width: 0.95, ..f },
        }
    }
}

/// A face's shape, as numbers that blend.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Face {
    brow_raise: f32,
    /// +1: inner ends up (worry); −1: inner ends down (anger).
    brow_tilt: f32,
    /// One brow (the audience's left) raised on its own.
    brow_cock: f32,
    eye_open: f32,
    smile: f32,
    mouth_open: f32,
    mouth_width: f32,
    /// One corner of the mouth (the audience's right) up.
    smirk: f32,
}

impl Default for Face {
    fn default() -> Self {
        Face { brow_raise: 0.0, brow_tilt: 0.0, brow_cock: 0.0, eye_open: 1.0, smile: 0.0, mouth_open: 0.0, mouth_width: 1.0, smirk: 0.0 }
    }
}

impl Face {
    fn toward(&mut self, to: &Face, k: f32) {
        let mix = |a: &mut f32, b: f32| *a += (b - *a) * k;
        mix(&mut self.brow_raise, to.brow_raise);
        mix(&mut self.brow_tilt, to.brow_tilt);
        mix(&mut self.brow_cock, to.brow_cock);
        mix(&mut self.eye_open, to.eye_open);
        mix(&mut self.smile, to.smile);
        mix(&mut self.mouth_open, to.mouth_open);
        mix(&mut self.mouth_width, to.mouth_width);
        mix(&mut self.smirk, to.smirk);
    }

    fn far_from(&self, o: &Face) -> f32 {
        [
            self.brow_raise - o.brow_raise,
            self.brow_tilt - o.brow_tilt,
            self.brow_cock - o.brow_cock,
            self.eye_open - o.eye_open,
            self.smile - o.smile,
            self.mouth_open - o.mouth_open,
            self.mouth_width - o.mouth_width,
            self.smirk - o.smirk,
        ]
        .iter()
        .fold(0.0_f32, |m, d| m.max(d.abs()))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The puppet: a rig, a face, and a costume to draw it in.
// ---------------------------------------------------------------------------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Costume {
    Dancer,
    Princess,
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum Handle {
    Hand(usize),
    Foot(usize),
    Head,
    Gaze,
}

struct Puppet {
    costume: Costume,
    joints: Joints,
    /// Where it looks, in rig space (near its face: at the audience).
    gaze: Vec2,
    expression: Expression,
    face: Face,
    eyes_closed: bool,
    /// 0 open .. 1 shut, blending.
    lids: f32,
    held: Option<Handle>,
    /// The head was the last thing picked: the number row shows above it.
    head_picked: bool,
}

/// The number row's chips: seven, the last for the eyes.
const CHIPS: usize = 7;
const CHIP: f32 = 0.05;
const CHIP_GAP: f32 = 0.01;

impl Puppet {
    fn new(costume: Costume) -> Self {
        let joints = Joints::standing();
        let gaze = Skeleton::of(&joints).head.add(Vec2::new(0.0, 0.01));
        Puppet {
            costume,
            joints,
            gaze,
            expression: Expression::Normal,
            face: Expression::Normal.shape(),
            eyes_closed: false,
            lids: 0.0,
            held: None,
            head_picked: false,
        }
    }

    /// The number row's chips (rig space), left to right, upright above the head, clear of a crown.
    fn chips(&self) -> [Rect; CHIPS] {
        let s = Skeleton::of(&self.joints);
        let lift = if self.costume == Costume::Princess { 2.35 } else { 1.9 };
        let y = s.head.y - HEAD_R * lift - CHIP;
        let width = CHIPS as f32 * CHIP + (CHIPS - 1) as f32 * CHIP_GAP;
        std::array::from_fn(|k| Rect::new(s.head.x - width * 0.5 + k as f32 * (CHIP + CHIP_GAP), y, CHIP, CHIP))
    }

    /// Chip `k` pressed (0-based): an expression, or the eyes.
    fn pick_chip(&mut self, k: usize) {
        if k < Expression::ALL.len() {
            self.expression = Expression::ALL[k];
        } else {
            self.eyes_closed = !self.eyes_closed;
        }
    }

    /// A point in the box's pixels to rig space, and back.
    fn to_rig(at: Vec2, size: Vec2) -> Vec2 {
        let h = size.y.max(1.0);
        Vec2::new((at.x - size.x * 0.5) / h, (at.y - size.y) / h)
    }

    fn handle_at(&self, p: Vec2) -> Option<Handle> {
        let s = Skeleton::of(&self.joints);
        let near = |q: Vec2, r: f32| q.dist(p) < r;
        if near(self.gaze, 0.045) {
            return Some(Handle::Gaze);
        }
        for side in 0..2 {
            if near(s.hand[side], 0.06) {
                return Some(Handle::Hand(side));
            }
            if near(s.ankle[side].lerp(s.toe[side], 0.5), 0.06) {
                return Some(Handle::Foot(side));
            }
        }
        near(s.head, HEAD_R * 1.1).then_some(Handle::Head)
    }

    fn pull(&mut self, handle: Handle, p: Vec2) {
        let s = Skeleton::of(&self.joints);
        match handle {
            Handle::Hand(side) => {
                let (upper, bend) = reach(s.shoulder[side], p, UPPER_ARM, FOREARM, s.hang, INWARD[side], ELBOW_BEND);
                self.joints.shoulder[side] = upper;
                self.joints.elbow[side] = bend;
            }
            Handle::Foot(side) => {
                let (upper, bend) = reach(s.hip[side], p, THIGH, SHIN, s.hang, INWARD[side], KNEE_BEND);
                self.joints.hip[side] = upper.clamp(-1.7, 1.7);
                self.joints.knee[side] = bend;
            }
            Handle::Head => {
                let tilt = wrap(angle_to(s.neck, p) - (PI + self.joints.lean));
                self.joints.head = tilt.clamp(-HEAD_TILT, HEAD_TILT);
            }
            Handle::Gaze => self.gaze = Vec2::new(p.x.clamp(-0.8, 0.8), p.y.clamp(-1.4, 0.0)),
        }
    }
}

impl Look for Puppet {
    fn draw(&self, c: &mut dyn Canvas, g: &PropCtx<'_>) {
        draw_puppet(self, c, g);
    }

    fn press(&mut self, at: Vec2, size: Vec2) -> bool {
        let p = Self::to_rig(at, size);
        if self.head_picked {
            if let Some(k) = self.chips().iter().position(|r| r.inset(-0.004, -0.004).contains(p)) {
                self.pick_chip(k);
                return true; // a chip is a button: nothing to drag
            }
        }
        self.held = self.handle_at(p);
        // Anywhere on the head shows the row, the gaze ring (which sits on the face when it looks out) included.
        let on_head = Skeleton::of(&self.joints).head.dist(p) < HEAD_R * 1.1;
        self.head_picked = on_head || self.held == Some(Handle::Head);
        self.held.is_some()
    }

    fn drag(&mut self, at: Vec2, size: Vec2) {
        if let Some(h) = self.held {
            self.pull(h, Self::to_rig(at, size));
        }
    }

    fn release(&mut self) {
        self.held = None;
    }

    fn key(&mut self, ch: char) -> bool {
        match ch {
            '1'..='7' => {
                self.pick_chip((ch as u8 - b'1') as usize);
                true
            }
            'b' => {
                self.eyes_closed = !self.eyes_closed;
                true
            }
            _ => false,
        }
    }

    fn step(&mut self, dt: f32) {
        let target = self.expression.shape();
        let lids = if self.eyes_closed { 1.0 } else { 0.0 };
        if reduce_motion() {
            self.face = target;
            self.lids = lids;
            return;
        }
        // About a fifth of a second to change face; blinks are quicker.
        let k = 1.0 - (-dt * 14.0).exp();
        self.face.toward(&target, k);
        self.lids += (lids - self.lids) * (1.0 - (-dt * 24.0).exp());
        if self.face.far_from(&target) < 1e-3 {
            self.face = target;
        }
        if (self.lids - lids).abs() < 1e-3 {
            self.lids = lids;
        }
    }

    fn moving(&self) -> bool {
        self.face != self.expression.shape() || self.lids != if self.eyes_closed { 1.0 } else { 0.0 }
    }

    fn words(&self) -> Option<String> {
        let eyes = if self.eyes_closed { ", eyes closed" } else { "" };
        Some(format!("{}{eyes}", self.expression.word()))
    }

    // roadmap: the puppet's channels for the timeline, in a fixed order: the ten joint angles, the gaze point's
    // two coordinates, then the expression (its place in `Expression::ALL`) and the eyes (0 open, 1 shut). The last
    // two change at once between keys; everything else eases.
    fn pose(&self) -> Vec<f32> {
        let j = &self.joints;
        let expression = Expression::ALL.iter().position(|&e| e == self.expression).unwrap_or(0) as f32;
        vec![
            j.lean,
            j.head,
            j.shoulder[0],
            j.shoulder[1],
            j.elbow[0],
            j.elbow[1],
            j.hip[0],
            j.hip[1],
            j.knee[0],
            j.knee[1],
            self.gaze.x,
            self.gaze.y,
            expression,
            if self.eyes_closed { 1.0 } else { 0.0 },
        ]
    }

    fn set_pose(&mut self, v: &[f32]) {
        if v.len() < 14 {
            return;
        }
        let j = &mut self.joints;
        j.lean = v[0];
        j.head = v[1];
        j.shoulder = [v[2], v[3]];
        j.elbow = [v[4], v[5]];
        j.hip = [v[6], v[7]];
        j.knee = [v[8], v[9]];
        self.gaze = Vec2::new(v[10], v[11]);
        self.expression = Expression::ALL[(v[12].round().max(0.0) as usize).min(Expression::ALL.len() - 1)];
        self.eyes_closed = v[13] > 0.5;
    }

    fn stepped(&self, i: usize) -> bool {
        i >= 12
    }

    /// Its star menu's own petals: faces, looking out, standing up straight.
    fn menu(&self) -> Vec<RadialNode> {
        let mut faces: Vec<RadialNode> =
            Expression::ALL.iter().enumerate().map(|(k, e)| RadialNode::leaf(e.word(), format!("face{k}"))).collect();
        faces.push(RadialNode::leaf(if self.eyes_closed { "Open eyes" } else { "Close eyes" }, "eyes"));
        vec![
            RadialNode::branch("Face", faces),
            RadialNode::leaf("Look at audience", "look out"),
            RadialNode::leaf("Stand up straight", "stand"),
        ]
    }

    fn menu_pick(&mut self, id: &str) -> bool {
        match id {
            "eyes" => self.eyes_closed = !self.eyes_closed,
            "look out" => self.gaze = Skeleton::of(&self.joints).head.add(Vec2::new(0.0, 0.01)),
            "stand" => self.joints = Joints::standing(),
            _ => match id.strip_prefix("face").and_then(|k| k.parse::<usize>().ok()) {
                Some(k) if k < Expression::ALL.len() => self.expression = Expression::ALL[k],
                _ => return false,
            },
        }
        true
    }
}

// Paper colours, linear light.
const SKIN: [f32; 4] = [0.86, 0.62, 0.44, 1.0];
const SKIN_SHADE: [f32; 4] = [0.72, 0.46, 0.30, 1.0];
const INK: [f32; 4] = [0.07, 0.05, 0.04, 1.0];
const EYE_WHITE: [f32; 4] = [0.97, 0.96, 0.93, 1.0];
const PIN: [f32; 4] = [0.80, 0.64, 0.28, 1.0];
const TROUSERS: [f32; 4] = [0.05, 0.06, 0.13, 1.0];
const SHOES: [f32; 4] = [0.10, 0.05, 0.03, 1.0];
const SHIRT: [f32; 3] = [0.62, 0.08, 0.06];
const PINK: [f32; 3] = [0.92, 0.34, 0.52];
const PINK_DEEP: [f32; 4] = [0.70, 0.12, 0.30, 1.0];
const GOLD: [f32; 4] = [0.95, 0.74, 0.18, 1.0];
const HAIR_DARK: [f32; 4] = [0.08, 0.05, 0.04, 1.0];
const HAIR_GOLD: [f32; 4] = [0.82, 0.56, 0.16, 1.0];
const LIPS: [f32; 4] = [0.62, 0.16, 0.18, 1.0];

/// A paper strip from `a` to `b`, `w` wide, as a quad.
fn strip(a: Vec2, b: Vec2, w: f32) -> [Vec2; 4] {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
    let n = Vec2::new(-dy / len * w * 0.5, dx / len * w * 0.5);
    [a.add(n), b.add(n), b.sub(n), a.sub(n)]
}

// roadmap: drawing a puppet. Everything is worked out in rig space, then sent to the box's pixels (feet at the
// bottom middle, one unit = the box's height). Parts are laid down back to front like the paper they are: long hair,
// legs and shoes, a skirt, the torso, the arms, the head and face, a crown; then a brass pin at every joint, which
// is what makes it read as a puppet rather than a drawing of a person.
fn draw_puppet(p: &Puppet, c: &mut dyn Canvas, g: &PropCtx<'_>) {
    let r = g.rect;
    let unit = r.h;
    let px = |q: Vec2| Vec2::new(r.center().x + q.x * unit, r.bottom() + q.y * unit);
    let s = Skeleton::of(&p.joints);
    let quad = |c: &mut dyn Canvas, q: [Vec2; 4], col: [f32; 4]| {
        let pts: Vec<Vec2> = q.iter().map(|&v| px(v)).collect();
        c.fill_polygon(&pts, col);
    };
    let disc = |c: &mut dyn Canvas, q: Vec2, rad: f32, col: [f32; 4]| c.fill_circle(px(q), rad * unit, col);
    let plaid = |c: &mut dyn Canvas, parts: &[[Vec2; 4]], base: [f32; 3], a: [f32; 3], b: [f32; 3], sett: Sett| {
        let polys: Vec<Vec<Vec2>> = parts.iter().map(|q| q.iter().map(|&v| px(v)).collect()).collect();
        for poly in &polys {
            c.fill_polygon(poly, [base[0], base[1], base[2], 1.0]);
        }
        let refs: Vec<&[Vec2]> = polys.iter().map(|v| v.as_slice()).collect();
        Plaid::from_palette(sett, base, a, b).with_period(unit * 0.11).draw_in_convex_polygons(c, &refs, px(s.hips));
    };
    let princess = p.costume == Costume::Princess;

    // Long hair hangs behind everything.
    if princess {
        let hair: Vec<Vec2> = [(-1.15, -0.55), (1.15, -0.55), (1.3, 2.2), (-1.3, 2.2)]
            .iter()
            .map(|&(x, y)| px(s.on_head(Vec2::new(x * HEAD_R, y * HEAD_R))))
            .collect();
        c.fill_polygon(&hair, HAIR_GOLD);
    }
    // Legs and shoes.
    for side in 0..2 {
        let leg = if princess { SKIN } else { TROUSERS };
        quad(c, strip(s.hip[side], s.knee[side], 0.058), leg);
        quad(c, strip(s.knee[side], s.ankle[side], 0.05), leg);
        disc(c, s.knee[side], 0.027, leg);
        let shoe = if princess { PINK_DEEP } else { SHOES };
        quad(c, strip(s.ankle[side], s.toe[side], 0.04), shoe);
        disc(c, s.toe[side], 0.02, shoe);
        disc(c, s.ankle[side], 0.024, shoe);
    }
    // The princess's skirt: one stiff paper part pinned at the hips, flaring to the knees.
    if princess {
        let down = dir(s.hang);
        let waist = s.hips.add(down.scale(-0.03));
        let hem = s.hips.add(down.scale(0.25));
        let skirt = [waist.add(s.across.scale(0.07)), hem.add(s.across.scale(0.17)), hem.add(s.across.scale(-0.17)), waist.add(s.across.scale(-0.07))];
        plaid(c, &[skirt], PINK, [0.98, 0.86, 0.92], [0.55, 0.10, 0.35], Sett::Candy);
    }
    // The neck, under the collar.
    quad(c, strip(s.neck.add(dir(s.hang).scale(0.02)), s.neck.add(dir(s.hang).scale(-0.05)), 0.045), SKIN_SHADE);
    // The torso, and the upper arms in the same cloth.
    let chest = [
        s.shoulder[0].add(s.across.scale(0.012)),
        s.shoulder[1].add(s.across.scale(-0.012)),
        s.hips.add(s.across.scale(-0.065)),
        s.hips.add(s.across.scale(0.065)),
    ];
    for side in 0..2 {
        quad(c, strip(s.elbow[side], s.hand[side], 0.038), SKIN);
        disc(c, s.hand[side], 0.03, SKIN);
    }
    if princess {
        plaid(c, &[chest], PINK, [0.98, 0.86, 0.92], [0.55, 0.10, 0.35], Sett::Candy);
        for side in 0..2 {
            quad(c, strip(s.shoulder[side], s.elbow[side], 0.04), SKIN);
            disc(c, s.shoulder[side], 0.035, [PINK[0], PINK[1], PINK[2], 1.0]); // a puffed sleeve
        }
    } else {
        let sleeves = [strip(s.shoulder[0], s.elbow[0], 0.055), strip(s.shoulder[1], s.elbow[1], 0.055)];
        plaid(c, &[chest, sleeves[0], sleeves[1]], SHIRT, [0.95, 0.80, 0.20], [0.05, 0.12, 0.30], Sett::Royal);
    }

    // The head: hair behind the face, then the face.
    let on = |q: (f32, f32)| s.on_head(Vec2::new(q.0 * HEAD_R, q.1 * HEAD_R));
    if !princess {
        disc(c, on((0.0, -0.1)), HEAD_R * 1.04, HAIR_DARK);
    }
    disc(c, s.head, HEAD_R, SKIN);
    if princess {
        // A fringe across the top.
        let fringe: Vec<Vec2> = [(-1.0, -0.35), (-0.7, -0.85), (0.0, -1.05), (0.7, -0.85), (1.0, -0.35), (0.3, -0.6), (-0.4, -0.55)]
            .iter()
            .map(|&q| px(on(q)))
            .collect();
        c.fill_polygon(&fringe, HAIR_GOLD);
        for x in [-0.62, 0.62] {
            disc(c, on((x, 0.42)), HEAD_R * 0.16, [0.95, 0.45, 0.50, 0.55]); // rosy cheeks
        }
    }
    draw_face(p, &s, c, &px, unit);
    if princess {
        let crown: Vec<Vec2> = [(-0.55, -0.9), (-0.6, -1.45), (-0.3, -1.12), (0.0, -1.55), (0.3, -1.12), (0.6, -1.45), (0.55, -0.9)]
            .iter()
            .map(|&q| px(on(q)))
            .collect();
        c.fill_polygon(&crown, GOLD);
        disc(c, on((0.0, -1.2)), HEAD_R * 0.1, PINK_DEEP);
    }

    // The pins.
    let mut pins = vec![s.neck, s.hips];
    for side in 0..2 {
        pins.extend([s.shoulder[side], s.elbow[side], s.hip[side], s.knee[side]]);
    }
    for q in pins {
        disc(c, q, 0.008, PIN);
    }
    // Its head picked: the number row, the present expression (and shut eyes) lit.
    if g.selected && p.head_picked {
        for (k, chip) in p.chips().into_iter().enumerate() {
            let lit = if k < Expression::ALL.len() { Expression::ALL[k] == p.expression } else { p.eyes_closed };
            let (a, b) = (px(Vec2::new(chip.x, chip.y)), px(Vec2::new(chip.right(), chip.bottom())));
            let r = Rect::new(a.x, a.y, b.x - a.x, b.y - a.y);
            let accent = g.theme.accent;
            c.fill_rounded_rect(r, r.h * 0.25, if lit { accent } else { [0.97, 0.94, 0.86, 0.95] });
            c.stroke_rounded_rect(r, r.h * 0.25, (r.h * 0.06).max(1.0), [0.25, 0.18, 0.10, 0.9]);
            let digit = char::from(b'1' + k as u8).to_string();
            c.text(FontRole::Ui, &digit, r.center(), r.h * 0.72, INK, Align::Center);
        }
    }
    // A selected puppet shows where it's looking: a small ring to drag.
    if g.selected {
        c.stroke_circle(px(p.gaze), 0.03 * unit, (0.006 * unit).max(1.0), [g.theme.accent[0], g.theme.accent[1], g.theme.accent[2], 0.9]);
        c.fill_circle(px(p.gaze), 0.008 * unit, g.theme.accent);
    }
}

// roadmap: the face, drawn in the head's frame and turned with it. Eyes sit a little below the middle (big and
// low reads young and kind). Each pupil slides toward the gaze point, by how far away it is, up to its edge: a gaze
// point at the face itself means looking straight out at the audience. Lids close by squashing the eye's height;
// once shut, a lash line. Brows rise, tilt and cock; the lips are two curves whose corners rise with a smile (one
// more with a smirk), parting with the mouth open, dark between.
fn draw_face(p: &Puppet, s: &Skeleton, c: &mut dyn Canvas, px: &dyn Fn(Vec2) -> Vec2, unit: f32) {
    let f = &p.face;
    let on = |x: f32, y: f32| px(s.on_head(Vec2::new(x * HEAD_R, y * HEAD_R)));
    let gaze = s.head_local(p.gaze).scale(1.0 / HEAD_R);
    let line = |c: &mut dyn Canvas, pts: &[Vec2], w: f32, col: [f32; 4]| c.stroke_polyline(pts, (w * HEAD_R * unit).max(1.0), col);
    for side in 0..2 {
        let x = if side == 0 { -0.38 } else { 0.38 };
        let eye = (x, 0.05);
        let open = (f.eye_open * (1.0 - p.lids)).max(0.0);
        if open > 0.12 {
            let (rx, ry) = (0.28, 0.34 * open);
            let outline: Vec<Vec2> = (0..20)
                .map(|k| {
                    let a = k as f32 / 20.0 * std::f32::consts::TAU;
                    on(eye.0 + a.cos() * rx, eye.1 + a.sin() * ry)
                })
                .collect();
            c.fill_polygon(&outline, EYE_WHITE);
            let (dx, dy) = (gaze.x - eye.0, gaze.y - eye.1);
            let far = (dx * dx + dy * dy).sqrt();
            let k = (far / 1.2).min(1.0) / far.max(1e-6);
            let (ox, oy) = (dx * k * 0.11, (dy * k * 0.11).clamp(-ry * 0.5, ry * 0.5));
            let pupil = on(eye.0 + ox, eye.1 + oy);
            c.fill_circle(pupil, (0.16 * HEAD_R * unit).min(ry * HEAD_R * unit), INK);
            c.fill_circle(on(eye.0 + ox - 0.06, eye.1 + oy - 0.07), 0.05 * HEAD_R * unit, EYE_WHITE);
            // A heavy lid (suave, mad, sleepy): its line across the top of the eye, so it reads as lidded, not small.
            if f.eye_open < 0.9 {
                let top = eye.1 - ry * 0.75;
                line(c, &[on(eye.0 - rx * 1.05, top + 0.03), on(eye.0, top - 0.02), on(eye.0 + rx * 1.05, top + 0.03)], 0.08, INK);
            }
        } else {
            line(c, &[on(eye.0 - 0.27, eye.1), on(eye.0, eye.1 + 0.08), on(eye.0 + 0.27, eye.1)], 0.07, INK);
        }
        // The brow.
        let inner = if side == 0 { -0.16 } else { 0.16 };
        let outer = if side == 0 { -0.6 } else { 0.6 };
        let cock = if side == 0 { f.brow_cock * 0.2 } else { 0.0 };
        let y = -0.42 - f.brow_raise * 0.14 - cock;
        line(c, &[on(inner, y - f.brow_tilt * 0.12), on(outer, y + f.brow_tilt * 0.03)], 0.1, INK);
    }
    // The mouth.
    let half = 0.28 * f.mouth_width;
    let y = 0.55;
    let corner = |side: f32| {
        // An open mouth's corners sink toward the middle of the opening, so a wide-open one is an O, not a D.
        let up = f.smile * 0.11 + if side > 0.0 { f.smirk * 0.12 } else { 0.0 } - f.mouth_open * 0.13;
        (side * half, y - up)
    };
    let (l, r) = (corner(-1.0), corner(1.0));
    let top = (0.0, y - f.mouth_open * 0.05 + f.smile * 0.02);
    let bottom = (0.0, y + f.mouth_open * 0.32 + f.smile * 0.06);
    let curve = |mid: (f32, f32)| -> Vec<Vec2> {
        (0..=8)
            .map(|k| {
                let t = k as f32 / 8.0;
                let u = 1.0 - t;
                let x = u * u * l.0 + 2.0 * u * t * mid.0 + t * t * r.0;
                let yy = u * u * l.1 + 2.0 * u * t * (mid.1 * 2.0 - (l.1 + r.1) * 0.5) + t * t * r.1;
                on(x, yy)
            })
            .collect()
    };
    let (upper, lower) = (curve(top), curve(bottom));
    if f.mouth_open > 0.06 {
        let mut hole = upper.clone();
        hole.extend(lower.iter().rev());
        c.fill_polygon(&hole, [0.25, 0.04, 0.06, 1.0]);
    }
    let lip = if p.costume == Costume::Princess { LIPS } else { INK };
    line(c, &upper, 0.07, lip);
    line(c, &lower, 0.07, lip);
}

// ---------------------------------------------------------------------------------------------------------------
// The chair.
// ---------------------------------------------------------------------------------------------------------------

const WOOD: [f32; 4] = [0.36, 0.17, 0.06, 1.0];
const WOOD_DARK: [f32; 4] = [0.22, 0.09, 0.03, 1.0];
const CUSHION: [f32; 4] = [0.10, 0.22, 0.12, 1.0];

/// A paper side chair: back with slats, a cushioned seat, four legs (two seen, two behind).
fn chair(c: &mut dyn Canvas, g: &PropCtx<'_>) {
    let r = g.rect;
    let (w, h) = (r.w, r.h);
    let at = |fx: f32, fy: f32| Vec2::new(r.x + fx * w, r.y + fy * h);
    let rect = |fx: f32, fy: f32, fw: f32, fh: f32| Rect::new(r.x + fx * w, r.y + fy * h, fw * w, fh * h);
    c.fill_rect(rect(0.22, 0.58, 0.07, 0.42), WOOD_DARK);
    c.fill_rect(rect(0.71, 0.58, 0.07, 0.42), WOOD_DARK);
    c.fill_rect(rect(0.08, 0.0, 0.09, 0.62), WOOD);
    c.fill_rect(rect(0.83, 0.0, 0.09, 0.62), WOOD);
    for k in 0..3 {
        c.fill_rect(rect(0.12, 0.08 + k as f32 * 0.14, 0.76, 0.05), WOOD);
    }
    c.fill_rect(rect(0.02, 0.56, 0.96, 0.08), WOOD);
    c.fill_rounded_rect(rect(0.06, 0.50, 0.88, 0.08), 0.03 * w, CUSHION);
    c.fill_rect(rect(0.06, 0.62, 0.09, 0.38), WOOD);
    c.fill_rect(rect(0.85, 0.62, 0.09, 0.38), WOOD);
    c.stroke_line(at(0.15, 0.80), at(0.85, 0.80), 0.03 * w, WOOD_DARK);
}

#[cfg(test)]
mod tests {
    use super::*;
    use paperpulp_core::{Desk, Event};

    #[test]
    fn a_hand_reaches_its_target_and_the_elbow_bends_the_human_way() {
        for side in 0..2 {
            let mut p = Puppet::new(Costume::Dancer);
            let s = Skeleton::of(&p.joints);
            // Somewhere reachable: out to the side and up a little.
            let out = if side == 0 { -1.0 } else { 1.0 };
            let target = s.shoulder[side].add(Vec2::new(out * 0.12, -0.15));
            p.pull(Handle::Hand(side), target);
            let s = Skeleton::of(&p.joints);
            assert!(s.hand[side].dist(target) < 1e-3, "side {side}: hand at {:?}, wanted {target:?}", s.hand[side]);
            let bend = p.joints.elbow[side] * INWARD[side];
            assert!((ELBOW_BEND.0 - 1e-4..=ELBOW_BEND.1 + 1e-4).contains(&bend), "side {side}: elbow bent {bend}");
        }
    }

    #[test]
    fn out_of_reach_the_limb_points_at_the_target() {
        let mut p = Puppet::new(Costume::Dancer);
        let s = Skeleton::of(&p.joints);
        let far = s.shoulder[0].add(Vec2::new(-2.0, 0.0));
        p.pull(Handle::Hand(0), far);
        let s = Skeleton::of(&p.joints);
        let along = angle_to(s.shoulder[0], s.hand[0]);
        assert!((wrap(along - angle_to(s.shoulder[0], far))).abs() < 0.02, "straight at it: {along} vs {} (joints {:?})", angle_to(s.shoulder[0], far), p.joints);
        assert!((s.shoulder[0].dist(s.hand[0]) - (UPPER_ARM + FOREARM)).abs() < 0.01, "at full stretch");
    }

    #[test]
    fn a_foot_lifts_into_a_knee_bend_and_the_head_tilts_within_limits() {
        let mut p = Puppet::new(Costume::Princess);
        let s = Skeleton::of(&p.joints);
        let lifted = s.ankle[1].add(Vec2::new(-0.05, -0.15));
        p.pull(Handle::Foot(1), lifted);
        assert!(Skeleton::of(&p.joints).ankle[1].dist(lifted) < 1e-3);
        assert!(p.joints.knee[1] * INWARD[1] > 0.1, "the knee bends to lift it");
        p.pull(Handle::Head, s.neck.add(Vec2::new(-1.0, 0.0)));
        assert!((p.joints.head.abs() - HEAD_TILT).abs() < 1e-4, "tilts only so far");
    }

    #[test]
    fn faces_blend_to_a_new_expression_and_eyes_close() {
        let mut p = Puppet::new(Costume::Dancer);
        assert!(p.key('5'));
        assert_eq!(p.expression, Expression::Mad);
        assert!(p.moving());
        for _ in 0..60 {
            p.step(1.0 / 60.0);
        }
        assert_eq!(p.face, Expression::Mad.shape(), "settled within a second");
        assert!(!p.moving());
        assert!(p.key('b'));
        for _ in 0..30 {
            p.step(1.0 / 60.0);
        }
        assert_eq!(p.lids, 1.0);
        assert_eq!(p.words().as_deref(), Some("mad, eyes closed"));
        assert!(!p.key('x'), "other keys are left alone");
        assert!(p.key('7') && !p.eyes_closed, "7 is the eyes too");
    }

    #[test]
    fn handles_are_found_where_they_are_drawn() {
        let p = Puppet::new(Costume::Dancer);
        let s = Skeleton::of(&p.joints);
        assert_eq!(p.handle_at(s.hand[0]), Some(Handle::Hand(0)));
        assert_eq!(p.handle_at(s.toe[1].lerp(s.ankle[1], 0.5)), Some(Handle::Foot(1)));
        assert_eq!(p.handle_at(s.head.add(Vec2::new(0.05, -0.06))), Some(Handle::Head));
        assert_eq!(p.handle_at(s.hips.add(Vec2::new(0.0, -0.1))), None, "the body moves the whole puppet");
    }

    /// The stage builds, draws and takes a click without a window.
    #[test]
    fn the_stage_draws_and_answers_a_click() {
        let mut stage = Stage::new("Test");
        stage.prop("Chair", chair).at(0.62, 0.7).size(0.2, 0.31);
        stage.prop("Dancer", Puppet::new(Costume::Dancer)).at(-0.3, 0.2).size(0.16, 0.6);
        stage.prop("Princess", Puppet::new(Costume::Princess)).at(0.15, 0.25).size(0.15, 0.56);
        let mut desk = Desk::new();
        desk.add(stage);
        let size = Vec2::new(860.0, 580.0);
        let list = desk.frame(size, 1.0 / 60.0, &[]);
        assert!(!list.indices.is_empty());
        desk.frame(size, 1.0 / 60.0, &[Event::PointerDown(Vec2::new(430.0, 300.0)), Event::PointerUp(Vec2::new(430.0, 300.0))]);
    }

    #[test]
    fn picking_the_head_shows_the_number_row_and_a_chip_sets_the_face() {
        let mut p = Puppet::new(Costume::Princess);
        let size = Vec2::new(100.0, 400.0);
        let px = |q: Vec2| Vec2::new(size.x * 0.5 + q.x * size.y, size.y + q.y * size.y);
        let s = Skeleton::of(&p.joints);
        assert!(p.press(px(s.head), size) && p.head_picked, "the head: the row shows");
        p.release();
        let chips = p.chips();
        assert!(chips[0].bottom() < s.head.y - HEAD_R * 1.5, "above the head, clear of the crown");
        assert!(p.press(px(chips[4].center()), size), "a chip is pressed");
        assert_eq!(p.expression, Expression::Mad);
        assert!(p.press(px(chips[6].center()), size) && p.eyes_closed, "the seventh: eyes");
        p.press(px(s.hand[0]), size);
        assert!(!p.head_picked, "picking something else hides the row");
        assert!(!p.press(px(chips[1].center()), size) || p.expression == Expression::Mad, "and the chips with it");
    }

    #[test]
    fn a_pose_goes_through_the_timeline_and_back() {
        let mut p = Puppet::new(Costume::Dancer);
        p.pull(Handle::Hand(0), Skeleton::of(&p.joints).shoulder[0].add(Vec2::new(-0.1, -0.2)));
        p.key('3');
        p.key('7');
        let saved = p.pose();
        let mut q = Puppet::new(Costume::Dancer);
        q.set_pose(&saved);
        assert_eq!(q.pose(), saved);
        assert_eq!(q.expression, Expression::Surprised);
        assert!(q.eyes_closed && q.stepped(12) && q.stepped(13) && !q.stepped(2));
    }

    #[test]
    fn a_keyed_dance_plays_back_on_the_stage() {
        let mut stage = Stage::new("Test");
        stage.prop("Dancer", Puppet::new(Costume::Dancer)).at(-0.3, 0.2).size(0.16, 0.6);
        let mut desk = Desk::new();
        let id = desk.add(stage);
        let size = Vec2::new(860.0, 580.0);
        desk.frame(size, 1.0 / 60.0, &[]);
        // Select the dancer with Tab from the keyboard's focus, then key an expression a second in.
        let keys = |desk: &mut Desk, ks: &[paperpulp_core::Key]| {
            for k in ks {
                desk.frame(size, 1.0 / 60.0, &[Event::Key(*k)]);
            }
        };
        use paperpulp_core::Key;
        let _ = id;
        keys(&mut desk, &[Key::Tab, Key::Enter]);
        keys(&mut desk, &[Key::Char('s'), Key::Char('s'), Key::Char('s'), Key::Char('x'), Key::Char('2')]);
        let read = |desk: &Desk| desk.describe_focus().map(|d| d.value.unwrap_or_default()).unwrap_or_default();
        assert!(read(&desk).contains("1.00 s") && read(&desk).contains("happy"), "{}", read(&desk));
        // Close and open the curtain: from the top, it's normal again, and a second in it's happy.
        keys(&mut desk, &[Key::Char('c'), Key::Char('c')]);
        assert!(read(&desk).contains("normal") && read(&desk).contains("playing"), "{}", read(&desk));
        for _ in 0..65 {
            desk.frame(size, 1.0 / 60.0, &[]);
        }
        assert!(read(&desk).contains("happy"), "{}", read(&desk));
    }

    #[test]
    fn the_stagehands_book_has_its_pages() {
        let text = super::help_text();
        assert_eq!(text.matches('\x0C').count(), 10, "eleven pages, ten breaks");
        for topic in ["Picking things up", "Faces", "The gold line", "Curtain up", "Made of triangles", "Controls where the action is"] {
            assert!(text.contains(topic), "a page on {topic}");
        }
    }

    #[test]
    fn a_puppets_menu_changes_its_face_and_stands_it_up() {
        let mut p = Puppet::new(Costume::Dancer);
        let labels: Vec<String> = p.menu().iter().map(|n| n.label.clone()).collect();
        assert_eq!(labels, ["Face", "Look at audience", "Stand up straight"]);
        assert!(p.menu_pick("face5") && p.expression == Expression::Suave);
        assert!(p.menu_pick("eyes") && p.eyes_closed);
        p.pull(Handle::Hand(0), Vec2::new(-0.3, -0.9));
        assert!(p.menu_pick("stand") && p.joints == Joints::standing());
        assert!(!p.menu_pick("dance a jig"));
    }
}
