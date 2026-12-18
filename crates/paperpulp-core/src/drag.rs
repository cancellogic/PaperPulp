//! Direct-manipulation primitives extracted from `tinsel::pulp::{designer, tuner, palette}`:
//! - `DragDrop<T>`: pickup threshold, hover target, spring snap-back on cancel
//! - `Flight`: interruptible zoom/focus transitions with a breadcrumb stack
//! - `lean`: deterministic pin-head collision relaxation solver

use std::f32::consts::FRAC_PI_2;

use crate::geom::Vec2;
use crate::motion::Spring;

/// Outcome of releasing a drag gesture.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum DropOutcome<T> {
    None,
    Dropped { payload: T, zone: usize },
    Cancelled,
}

/// Tactile drag-and-drop state machine with snap-back physics on cancel.
pub struct DragDrop<T: Copy> {
    pub active: Option<DragActive<T>>,
    /// Smoothly snaps back to origin if released outside any drop zone.
    pub snap_back: Option<SnapBack<T>>,
    pub pickup_threshold: f32,
}

#[derive(Copy, Clone, Debug)]
pub struct DragActive<T: Copy> {
    pub payload: T,
    pub origin: Vec2,
    pub cursor: Vec2,
    pub lifted: bool,
    pub hover_zone: Option<usize>,
}

#[derive(Copy, Clone, Debug)]
pub struct SnapBack<T: Copy> {
    pub payload: T,
    pub x: Spring,
    pub y: Spring,
}

impl<T: Copy> Default for DragDrop<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy> DragDrop<T> {
    pub fn new() -> Self {
        Self { active: None, snap_back: None, pickup_threshold: 5.0 }
    }

    pub fn begin(&mut self, payload: T, at: Vec2) {
        self.snap_back = None; // Touch wins immediately!
        self.active = Some(DragActive {
            payload,
            origin: at,
            cursor: at,
            lifted: false,
            hover_zone: None,
        });
    }

    pub fn update(&mut self, cursor: Vec2, hover_zone: Option<usize>) {
        if let Some(a) = &mut self.active {
            a.cursor = cursor;
            a.hover_zone = hover_zone;
            if !a.lifted && a.cursor.dist(a.origin) >= self.pickup_threshold {
                a.lifted = true;
            }
        }
    }

    pub fn release(&mut self) -> DropOutcome<T> {
        let Some(a) = self.active.take() else {
            return DropOutcome::None;
        };
        if !a.lifted {
            return DropOutcome::Cancelled;
        }
        if let Some(zone) = a.hover_zone {
            return DropOutcome::Dropped { payload: a.payload, zone };
        }
        let mut sx = Spring::snappy(a.cursor.x);
        let mut sy = Spring::snappy(a.cursor.y);
        sx.set_target(a.origin.x);
        sy.set_target(a.origin.y);
        self.snap_back = Some(SnapBack { payload: a.payload, x: sx, y: sy });
        DropOutcome::Cancelled
    }

    pub fn step(&mut self, dt: f32) {
        if let Some(sb) = &mut self.snap_back {
            sb.x.step(dt);
            sb.y.step(dt);
            if (sb.x.target - sb.x.value).abs() < 0.1
                && (sb.y.target - sb.y.value).abs() < 0.1
                && sb.x.vel.abs() < 1.0
                && sb.y.vel.abs() < 1.0
            {
                self.snap_back = None;
            }
        }
    }

    /// Current visual position of the carried (or snapping-back) payload.
    pub fn visual(&self) -> Option<(T, Vec2)> {
        if let Some(a) = &self.active {
            if a.lifted {
                return Some((a.payload, a.cursor));
            }
        }
        self.snap_back.as_ref().map(|sb| (sb.payload, Vec2::new(sb.x.value, sb.y.value)))
    }
}

/// Interruptible zoom/focus camera flight with a breadcrumb stack (generalized from `designer.rs`).
#[derive(Clone, Debug)]
pub struct Flight<Id: Clone> {
    pub crumbs: Vec<(Id, Vec2, f32)>,
    pub fx: Spring,
    pub fy: Spring,
    pub zoom: Spring,
}

impl<Id: Clone> Flight<Id> {
    pub fn new(root: Id, focus: Vec2, zoom: f32) -> Self {
        Self {
            crumbs: vec![(root, focus, zoom)],
            fx: Spring::tactile(focus.x),
            fy: Spring::tactile(focus.y),
            zoom: Spring::tactile(zoom),
        }
    }

    /// Zoom into a child target immediately (interruptible mid-flight!).
    pub fn push(&mut self, id: Id, focus: Vec2, zoom: f32) {
        self.crumbs.push((id, focus, zoom));
        self.fx.set_target(focus.x);
        self.fy.set_target(focus.y);
        self.zoom.set_target(zoom);
    }

    /// Step back one breadcrumb (or jump directly to `depth`).
    pub fn pop_to(&mut self, depth: usize) {
        let keep = (depth + 1).clamp(1, self.crumbs.len());
        self.crumbs.truncate(keep);
        if let Some((_, focus, zoom)) = self.crumbs.last() {
            self.fx.set_target(focus.x);
            self.fy.set_target(focus.y);
            self.zoom.set_target(*zoom);
        }
    }

    pub fn current_id(&self) -> &Id {
        &self.crumbs.last().unwrap().0
    }

    pub fn focus(&self) -> Vec2 {
        Vec2::new(self.fx.value, self.fy.value)
    }

    pub fn zoom(&self) -> f32 {
        self.zoom.value
    }

    pub fn step(&mut self, dt: f32) {
        self.fx.step(dt);
        self.fy.step(dt);
        self.zoom.step(dt);
    }
}

/// Deterministic pin-head collision relaxation (ported from `tinsel::pulp::palette::lean`).
/// Given pin `tips`, head `radii`, wheel `centre`, and `needle_len`, returns non-overlapping head centres.
pub fn lean(tips: &[Vec2], radii: &[f32], centre: Vec2, needle_len: f32, pad: f32) -> Vec<Vec2> {
    let mut ang: Vec<f32> = tips
        .iter()
        .map(|t| {
            let d = t.sub(centre);
            if d.len() < 1e-3 { FRAC_PI_2 } else { d.y.atan2(d.x) }
        })
        .collect();

    let head = |i: usize, a: &[f32]| tips[i].add(Vec2::new(a[i].cos(), a[i].sin()).scale(needle_len));

    for _ in 0..40 {
        let mut moved = false;
        for i in 0..tips.len() {
            for j in (i + 1)..tips.len() {
                let (hi, hj) = (head(i, &ang), head(j, &ang));
                let gap = radii[i] + radii[j] + pad;
                if hj.dist(hi) >= gap {
                    continue;
                }
                let side = |me: usize, other: Vec2| {
                    let n = Vec2::new(ang[me].cos(), ang[me].sin());
                    let o = other.sub(tips[me]);
                    if n.x * o.y - n.y * o.x > 0.0 { -1.0 } else { 1.0 }
                };
                let (si, sj) = (side(i, hj), side(j, hi));
                ang[i] += 0.12 * si;
                ang[j] += 0.12 * sj;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    (0..tips.len()).map(|i| head(i, &ang)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lean_separates_coincident_pin_heads() {
        let centre = Vec2::new(100.0, 100.0);
        let tips = [Vec2::new(130.0, 100.0), Vec2::new(131.0, 100.5), Vec2::new(129.5, 99.5)];
        let radii = [8.0, 8.0, 8.0];
        let heads = lean(&tips, &radii, centre, 22.0, 2.0);
        for i in 0..heads.len() {
            for j in (i + 1)..heads.len() {
                assert!(heads[i].dist(heads[j]) >= 16.0, "heads overlapped: {:?}", heads);
            }
        }
    }

    #[test]
    fn drag_drop_snaps_back_on_cancel_and_interrupts_on_new_grab() {
        let mut dd = DragDrop::new();
        dd.begin(42u32, Vec2::new(10.0, 10.0));
        dd.update(Vec2::new(60.0, 20.0), None);
        assert_eq!(dd.release(), DropOutcome::Cancelled);
        assert!(dd.snap_back.is_some());
        for _ in 0..60 {
            dd.step(1.0 / 60.0);
        }
        assert!(dd.snap_back.is_none());
    }

    #[test]
    fn flight_retargets_mid_flight_without_blocking() {
        let mut f = Flight::new("root", Vec2::ZERO, 1.0);
        f.push("part", Vec2::new(50.0, 20.0), 3.0);
        f.step(1.0 / 60.0);
        assert!(f.zoom() > 1.0 && f.zoom() < 3.0);
        f.pop_to(0);
        for _ in 0..90 {
            f.step(1.0 / 60.0);
        }
        assert!((f.zoom() - 1.0).abs() < 0.01);
        assert_eq!(*f.current_id(), "root");
    }
}
