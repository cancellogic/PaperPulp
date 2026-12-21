//! 2D geometry, DPI-independent logical rectangles, and tactile hit-testing helpers.

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }

    #[inline]
    pub fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self { x: self.x + (other.x - self.x) * t, y: self.y + (other.y - self.y) * t }
    }

    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s)
    }

    #[inline]
    pub fn len_sq(self) -> f32 {
        self.x * self.x + self.y * self.y
    }

    #[inline]
    pub fn len(self) -> f32 {
        self.len_sq().sqrt()
    }

    #[inline]
    pub fn dist(self, o: Self) -> f32 {
        self.sub(o).len()
    }

    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// Logical-unit (dp) axis-aligned rectangle with origin at top-left, y-down.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    /// The smallest rect holding both (an empty one doesn't count).
    pub fn union(self, other: Rect) -> Rect {
        if self.w <= 0.0 || self.h <= 0.0 {
            return other;
        }
        if other.w <= 0.0 || other.h <= 0.0 {
            return self;
        }
        let (x0, y0) = (self.x.min(other.x), self.y.min(other.y));
        let (x1, y1) = ((self.x + self.w).max(other.x + other.w), (self.y + self.h).max(other.y + other.h));
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub const ZERO: Self = Self { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };

    #[inline]
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w: w.max(0.0), h: h.max(0.0) }
    }

    #[inline]
    pub fn from_size(w: f32, h: f32) -> Self {
        Self::new(0.0, 0.0, w, h)
    }

    #[inline]
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    #[inline]
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    #[inline]
    pub fn center(self) -> Vec2 {
        Vec2::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    #[inline]
    pub fn min_dim(self) -> f32 {
        self.w.min(self.h)
    }

    #[inline]
    pub fn contains(self, p: Vec2) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    #[inline]
    pub fn inset(self, dx: f32, dy: f32) -> Self {
        let w = (self.w - 2.0 * dx).max(0.0);
        let h = (self.h - 2.0 * dy).max(0.0);
        Self {
            x: self.x + dx.min(self.w * 0.5),
            y: self.y + dy.min(self.h * 0.5),
            w,
            h,
        }
    }

    #[inline]
    pub fn split_left(self, width: f32, gap: f32) -> (Self, Self) {
        let w = width.clamp(0.0, self.w);
        let left = Self::new(self.x, self.y, w, self.h);
        let rem_x = (self.x + w + gap).min(self.right());
        let right = Self::new(rem_x, self.y, (self.right() - rem_x).max(0.0), self.h);
        (left, right)
    }

    #[inline]
    pub fn split_right(self, width: f32, gap: f32) -> (Self, Self) {
        let w = width.clamp(0.0, self.w);
        let right = Self::new(self.right() - w, self.y, w, self.h);
        let left_w = (self.w - w - gap).max(0.0);
        let left = Self::new(self.x, self.y, left_w, self.h);
        (left, right)
    }

    #[inline]
    pub fn split_top(self, height: f32, gap: f32) -> (Self, Self) {
        let h = height.clamp(0.0, self.h);
        let top = Self::new(self.x, self.y, self.w, h);
        let rem_y = (self.y + h + gap).min(self.bottom());
        let bot = Self::new(self.x, rem_y, self.w, (self.bottom() - rem_y).max(0.0));
        (top, bot)
    }

    #[inline]
    pub fn split_bottom(self, height: f32, gap: f32) -> (Self, Self) {
        let h = height.clamp(0.0, self.h);
        let bot = Self::new(self.x, self.bottom() - h, self.w, h);
        let top_h = (self.h - h - gap).max(0.0);
        let top = Self::new(self.x, self.y, self.w, top_h);
        (top, bot)
    }

    #[inline]
    pub fn intersect(self, o: Self) -> Self {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        Self::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    #[inline]
    pub fn overlaps_strict(self, o: Self, eps: f32) -> bool {
        let i = self.intersect(o);
        i.w > eps && i.h > eps
    }
}

/// Sticky-favourite nearest hit-test (ported from `tinsel::pulp::palette::nearest`).
/// Picks the closest tip within `reach`, giving `favourite` a slight hysteresis bonus
/// (`favour` in 0..1) so closely packed pins don't jitter under a hand.
pub fn nearest(
    p: Vec2,
    tips: &[Vec2],
    favourite: Option<usize>,
    reach: f32,
    favour: f32,
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, &t) in tips.iter().enumerate() {
        let d = p.dist(t);
        if d > reach {
            continue;
        }
        let score = if favourite == Some(i) { d * (1.0 - favour.clamp(0.0, 0.5)) } else { d };
        if best.map_or(true, |(_, bd)| score < bd) {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}
