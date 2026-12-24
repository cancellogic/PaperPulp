//! Keyframes in whole frames: the stage's timeline.
//!
//! Time is counted in frames at 60 per second, never in seconds held as floats, so a step lands exactly, two keys
//! "at the same time" really are, and playback, scrubbing and stepping all agree. A `Track` holds one channel's
//! keys (one joint's angle, one prop's depth); between keys a channel either eases (`Blend::Smooth`) or holds until
//! the next key (`Blend::Hold`, for things that change at once: an expression, eyes shut).

/// Frames per second.
pub const FPS: u32 = 60;
/// A sequence's length in frames: 20 seconds.
pub const SEQUENCE: u32 = 20 * FPS;
/// The steps z and x move by, in frames: every divisor of 60 up to 30, then whole seconds to 5.
pub const STEP_LADDER: [u32; 16] = [1, 2, 3, 4, 5, 6, 10, 12, 15, 20, 30, 60, 120, 180, 240, 300];
/// Where the step starts: 15 frames, a quarter second.
pub const DEFAULT_STEP: usize = 8;

/// How a channel goes from one key to the next.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Blend {
    Smooth,
    Hold,
}

/// One channel's keys, sorted by frame, one per frame at most.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    keys: Vec<(u32, f32)>,
}

impl Track {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn keys(&self) -> &[(u32, f32)] {
        &self.keys
    }

    /// Key `value` at `frame`, replacing any key already there.
    pub fn set(&mut self, frame: u32, value: f32) {
        match self.keys.binary_search_by_key(&frame, |k| k.0) {
            Ok(i) => self.keys[i].1 = value,
            Err(i) => self.keys.insert(i, (frame, value)),
        }
    }

    /// Remove the key at `frame`; `true` if there was one.
    pub fn remove(&mut self, frame: u32) -> bool {
        match self.keys.binary_search_by_key(&frame, |k| k.0) {
            Ok(i) => {
                self.keys.remove(i);
                true
            }
            Err(_) => false,
        }
    }

    // roadmap: a channel's value at time `t` (in frames, fractions allowed during playback). Before the first key
    // and after the last, the nearest key holds. Between two keys, `Hold` keeps the earlier one; `Smooth` eases from
    // one to the other along smoothstep, 3u² − 2u³ of the way at fraction u, which leaves and arrives at rest (a
    // puppet settles into each pose). None for a track with no keys: the channel is free.
    pub fn value_at(&self, t: f32, blend: Blend) -> Option<f32> {
        let first = *self.keys.first()?;
        let last = *self.keys.last()?;
        if t <= first.0 as f32 {
            return Some(first.1);
        }
        if t >= last.0 as f32 {
            return Some(last.1);
        }
        let after = self.keys.partition_point(|k| (k.0 as f32) <= t);
        let (a, b) = (self.keys[after - 1], self.keys[after]);
        if blend == Blend::Hold {
            return Some(a.1);
        }
        let u = (t - a.0 as f32) / (b.0 - a.0) as f32;
        let eased = u * u * (3.0 - 2.0 * u);
        Some(a.1 + (b.1 - a.1) * eased)
    }
}

/// A frame as a person reads it: seconds to two places.
pub fn seconds(frame: u32) -> String {
    format!("{:.2} s", frame as f32 / FPS as f32)
}

/// A step as a person reads it: "15 f · 0.25 s".
pub fn step_words(frames: u32) -> String {
    format!("{frames} f · {}", seconds(frames))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_stay_sorted_and_one_per_frame() {
        let mut t = Track::default();
        t.set(30, 1.0);
        t.set(0, 0.0);
        t.set(15, 0.5);
        t.set(15, 0.7);
        assert_eq!(t.keys(), &[(0, 0.0), (15, 0.7), (30, 1.0)]);
        assert!(t.remove(15) && !t.remove(15));
    }

    #[test]
    fn smooth_eases_hold_holds_and_the_ends_hold() {
        let mut t = Track::default();
        assert_eq!(t.value_at(5.0, Blend::Smooth), None, "no keys: free");
        t.set(10, 0.0);
        t.set(20, 1.0);
        assert_eq!(t.value_at(0.0, Blend::Smooth), Some(0.0));
        assert_eq!(t.value_at(99.0, Blend::Smooth), Some(1.0));
        assert_eq!(t.value_at(15.0, Blend::Smooth), Some(0.5), "halfway is halfway");
        let early = t.value_at(12.0, Blend::Smooth).unwrap();
        assert!(early < 0.2 * 1.0 && early > 0.0, "leaves slowly: {early}");
        assert_eq!(t.value_at(19.5, Blend::Hold), Some(0.0), "holds until the next key");
        assert_eq!(t.value_at(20.0, Blend::Hold), Some(1.0));
    }

    #[test]
    fn the_ladder_lands_on_whole_frames_and_starts_at_a_quarter_second() {
        assert_eq!(STEP_LADDER[DEFAULT_STEP], 15);
        assert_eq!(step_words(15), "15 f · 0.25 s");
        assert!(STEP_LADDER.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(SEQUENCE, 1200);
    }
}
