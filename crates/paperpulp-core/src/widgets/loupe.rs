//! Circular vector magnifying glass (`Loupe`) with Sutherland-Hodgman polygon clipping
//! and tether hairlines (ported from `tinsel::pulp::palette::Loupe`).

use std::f32::consts::TAU;

use crate::canvas::{Canvas, DrawList, Vertex};
use crate::geom::Vec2;
use crate::piece::Theme;

const LOUPE_SIDES: usize = 36;

/// Magnifies the region of a `DrawList` around `focus` by `zoom` into a circle at `at`.
#[derive(Copy, Clone, Debug)]
pub struct Loupe {
    pub focus: Vec2,
    pub at: Vec2,
    pub zoom: f32,
    pub radius: f32,
}

impl Loupe {
    pub const fn new(focus: Vec2, at: Vec2, zoom: f32, radius: f32) -> Self {
        Self { focus, at, zoom, radius }
    }

    #[inline]
    pub fn contains(&self, p: Vec2) -> bool {
        p.dist(self.at) <= self.radius
    }

    #[inline]
    fn map_point(&self, p: Vec2) -> Vec2 {
        self.at.add(p.sub(self.focus).scale(self.zoom))
    }

    /// Clips and magnifies triangles from `source` into `dst` inside the circular lens,
    /// then draws the brass/ink rim and an optional tether hairline back to `focus`.
    pub fn draw(&self, dst: &mut dyn Canvas, source: &DrawList, theme: &Theme, lit: bool, show_tether: bool) {
        if self.radius <= 2.0 || self.zoom <= 0.0 {
            return;
        }
        if show_tether {
            tether(dst, self.focus, self.at, self.radius, theme.brass);
        }

        // Clean background well under the lens.
        dst.fill_circle(self.at, self.radius, theme.desk);

        // Regular CCW polygon approximating the lens circle (y-down screen space: CW in math = inside).
        let poly: Vec<Vec2> = (0..LOUPE_SIDES)
            .map(|k| {
                let a = TAU * k as f32 / LOUPE_SIDES as f32;
                self.at.add(Vec2::new(a.cos(), a.sin()).scale(self.radius))
            })
            .collect();

        let lo = Vec2::new(self.at.x - self.radius, self.at.y - self.radius);
        let hi = Vec2::new(self.at.x + self.radius, self.at.y + self.radius);

        let mut out_verts = Vec::new();
        let mut out_indices = Vec::new();

        for tri in source.indices.chunks_exact(3) {
            let v0 = source.vertices[tri[0] as usize];
            let v1 = source.vertices[tri[1] as usize];
            let v2 = source.vertices[tri[2] as usize];

            let c = [
                (self.map_point(Vec2::new(v0.pos[0], v0.pos[1])), v0.color),
                (self.map_point(Vec2::new(v1.pos[0], v1.pos[1])), v1.color),
                (self.map_point(Vec2::new(v2.pos[0], v2.pos[1])), v2.color),
            ];

            let min_x = c[0].0.x.min(c[1].0.x).min(c[2].0.x);
            let min_y = c[0].0.y.min(c[1].0.y).min(c[2].0.y);
            let max_x = c[0].0.x.max(c[1].0.x).max(c[2].0.x);
            let max_y = c[0].0.y.max(c[1].0.y).max(c[2].0.y);
            if max_x < lo.x || min_x > hi.x || max_y < lo.y || min_y > hi.y {
                continue;
            }

            let mut ring: Vec<(Vec2, [f32; 4])> = c.to_vec();
            for k in 0..LOUPE_SIDES {
                if ring.len() < 3 {
                    break;
                }
                let e0 = poly[k];
                let e1 = poly[(k + 1) % LOUPE_SIDES];
                let d = e1.sub(e0);
                // Positive cross product = inside for increasing-angle polygon in y-down coords.
                let side = |p: Vec2| d.x * (p.y - e0.y) - d.y * (p.x - e0.x);

                let mut next = Vec::with_capacity(ring.len() + 1);
                for j in 0..ring.len() {
                    let a = ring[j];
                    let b = ring[(j + 1) % ring.len()];
                    let sa = side(a.0);
                    let sb = side(b.0);
                    if sa >= 0.0 {
                        next.push(a);
                    }
                    if (sa >= 0.0) != (sb >= 0.0) {
                        let t = sa / (sa - sb);
                        let p = a.0.add(b.0.sub(a.0).scale(t));
                        let col = [
                            a.1[0] + (b.1[0] - a.1[0]) * t,
                            a.1[1] + (b.1[1] - a.1[1]) * t,
                            a.1[2] + (b.1[2] - a.1[2]) * t,
                            a.1[3] + (b.1[3] - a.1[3]) * t,
                        ];
                        next.push((p, col));
                    }
                }
                ring = next;
            }

            if ring.len() < 3 {
                continue;
            }
            let base = out_verts.len() as u32;
            for (p, col) in &ring {
                out_verts.push(Vertex { pos: [p.x, p.y], color: *col });
            }
            for j in 1..(ring.len() as u32 - 1) {
                out_indices.extend_from_slice(&[base, base + j, base + j + 1]);
            }
        }

        dst.push_raw_triangles(&out_verts, &out_indices);

        // Crisp double rim (dark ink backing + brass/accent bezel).
        dst.stroke_circle(self.at, self.radius + 1.0, 3.5, theme.desk);
        dst.stroke_circle(
            self.at,
            self.radius + 1.0,
            if lit { 2.6 } else { 1.8 },
            if lit { theme.accent } else { theme.brass },
        );
    }
}

/// Hairline tether connecting a focal point to the outer rim of a loupe or pin.
pub fn tether(c: &mut dyn Canvas, focus: Vec2, to: Vec2, target_radius: f32, color: [f32; 4]) {
    let d = to.sub(focus);
    let len = d.len();
    if len <= target_radius + 4.0 {
        return;
    }
    let rim = to.sub(d.scale(target_radius / len));
    c.stroke_line(focus, rim, 1.4, color);
    c.fill_circle(focus, 3.0, color);
}
