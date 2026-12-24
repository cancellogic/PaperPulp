//! Renderer-agnostic 2D vector canvas backed by `lyon` with scissor clip batching.

use bytemuck::{Pod, Zeroable};
use lyon::algorithms::hit_test;
use lyon::geom::euclid::Box2D;
use lyon::math::point;
use lyon::path::builder::BorderRadii;
use lyon::path::{Path, Winding};
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin,
    StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
};

use crate::geom::{Rect, Vec2};
use crate::text::{Align, FontRole, TextEngine};

/// Plain 24-byte GPU/CPU vertex: logical dp `(x, y)` + linear RGBA color.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Copy, Clone, Debug)]
pub struct DrawBatch {
    pub clip: Option<Rect>,
    pub index_start: u32,
    pub index_count: u32,
}

/// Complete frame output emitted by `MeshCanvas`, ready for GPU or CPU rasterization.
#[derive(Clone, Debug, Default)]
pub struct DrawList {
    pub size: Vec2,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub batches: Vec<DrawBatch>,
}

impl DrawList {
    pub fn clear(&mut self, size: Vec2) {
        self.size = size;
        self.vertices.clear();
        self.indices.clear();
        self.batches.clear();
    }
}

/// Triangles recorded from a canvas, relative to an origin, for replaying cheaply on later frames (page snapshots).
/// A snapshot carries no clipping: record only what draws without `push_clip`.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

/// A position in a canvas's output, from `Canvas::mark`.
#[derive(Copy, Clone, Debug)]
pub struct Mark {
    vertices: usize,
    indices: usize,
    batches: usize,
}

/// Draw something once and keep its triangles instead of showing them. On canvases that can't record, it is drawn
/// normally and `None` comes back. `draw` should draw with its top-left at `origin`.
pub fn capture(c: &mut dyn Canvas, origin: Vec2, draw: impl FnOnce(&mut dyn Canvas)) -> Option<Snapshot> {
    let Some(m) = c.mark() else {
        draw(c);
        return None;
    };
    draw(c);
    let snap = c.capture_since(m, origin);
    c.rollback(m);
    snap
}

/// Vector drawing interface used by all PaperPulp pieces.
pub trait Canvas {
    fn fill_rect(&mut self, rect: Rect, color: [f32; 4]);
    fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: [f32; 4]);
    fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, color: [f32; 4]);
    fn fill_circle(&mut self, center: Vec2, radius: f32, color: [f32; 4]);
    fn stroke_circle(&mut self, center: Vec2, radius: f32, width: f32, color: [f32; 4]);
    fn stroke_line(&mut self, a: Vec2, b: Vec2, width: f32, color: [f32; 4]);
    fn stroke_polyline(&mut self, pts: &[Vec2], width: f32, color: [f32; 4]) {
        if pts.len() < 2 || !width.is_finite() || width <= 0.0 {
            return;
        }
        let mut prev = pts[0];
        if !prev.x.is_finite() || !prev.y.is_finite() {
            return;
        }
        for &cur in &pts[1..] {
            if !cur.x.is_finite() || !cur.y.is_finite() {
                continue;
            }
            if (cur.x - prev.x).hypot(cur.y - prev.y) >= 0.4 {
                self.stroke_line(prev, cur, width, color);
                prev = cur;
            }
        }
    }
    fn fill_path(&mut self, path: &Path, rule: FillRule, color: [f32; 4]);

    /// Fill the polygon through `pts` (closed for you; any winding). The short way to draw a paper shape.
    fn fill_polygon(&mut self, pts: &[Vec2], color: [f32; 4]) {
        if pts.len() >= 3 {
            self.fill_path(&crate::glyph::poly_path(pts, true), FillRule::NonZero, color);
        }
    }
    fn stroke_path(&mut self, path: &Path, width: f32, color: [f32; 4]);
    fn push_raw_triangles(&mut self, verts: &[Vertex], indices: &[u32]);
    fn push_clip(&mut self, rect: Rect);
    fn pop_clip(&mut self);
    fn text(&mut self, role: FontRole, text: &str, pos: Vec2, size: f32, color: [f32; 4], align: Align);
    fn measure_text(&mut self, role: FontRole, text: &str, size: f32) -> Vec2;

    /// The reader's text multiplier this canvas applies to every `text` size (1 where there is none). Instrument
    /// faces divide by it so their digits stay sized to the dial (`text_size::instrument`).
    fn text_scale(&self) -> f32 {
        1.0
    }

    /// Where the output is now, for `capture_since` / `rollback`. `None`: this canvas can't record.
    fn mark(&self) -> Option<Mark> {
        None
    }

    /// Everything drawn since `mark`, moved so `origin` becomes (0, 0).
    fn capture_since(&self, _mark: Mark, _origin: Vec2) -> Option<Snapshot> {
        None
    }

    /// Forget everything drawn since `mark` (which must not have changed the clip).
    fn rollback(&mut self, _mark: Mark) {}

    /// Draw a snapshot again, every point sent through `map` (move, squash, rotate). Costs one copy: no layout,
    /// no tessellation.
    fn replay(&mut self, snap: &Snapshot, map: &dyn Fn(Vec2) -> Vec2) {
        let verts: Vec<Vertex> = snap
            .vertices
            .iter()
            .map(|v| {
                let p = map(Vec2::new(v.pos[0], v.pos[1]));
                Vertex { pos: [p.x, p.y], color: v.color }
            })
            .collect();
        self.push_raw_triangles(&verts, &snap.indices);
    }
}

/// Reusable `lyon`-backed canvas that emits indexed triangles + scissor batches.
pub struct MeshCanvas<'a> {
    geo: VertexBuffers<Vertex, u32>,
    batches: Vec<DrawBatch>,
    clip_stack: Vec<Rect>,
    fill: FillTessellator,
    stroke: StrokeTessellator,
    text: &'a mut TextEngine,
    viewport: Vec2,
    text_scale: f32,
}

impl<'a> MeshCanvas<'a> {
    pub fn new(viewport: Vec2, text: &'a mut TextEngine) -> Self {
        Self::with_text_scale(viewport, text, 1.0)
    }

    /// Vertices emitted so far this frame (used to measure how visually busy each area is).
    pub fn vertices(&self) -> &[Vertex] {
        &self.geo.vertices
    }

    /// Triangle indices emitted so far this frame (three per triangle, into `vertices`).
    pub fn indices(&self) -> &[u32] {
        &self.geo.indices
    }

    pub fn with_text_scale(viewport: Vec2, text: &'a mut TextEngine, text_scale: f32) -> Self {
        Self {
            geo: VertexBuffers::new(),
            batches: Vec::new(),
            clip_stack: Vec::new(),
            fill: FillTessellator::new(),
            stroke: StrokeTessellator::new(),
            text,
            viewport,
            text_scale: crate::text_size::clamp_scale(text_scale),
        }
    }

    pub fn finish(mut self) -> DrawList {
        self.flush_batch();
        DrawList {
            size: self.viewport,
            vertices: self.geo.vertices,
            indices: self.geo.indices,
            batches: self.batches,
        }
    }

    fn current_clip(&self) -> Option<Rect> {
        self.clip_stack.last().copied()
    }

    fn ensure_batch(&mut self) {
        let clip = self.current_clip();
        let idx_len = self.geo.indices.len() as u32;
        if let Some(last) = self.batches.last_mut() {
            if last.clip == clip {
                return;
            }
            last.index_count = idx_len.saturating_sub(last.index_start);
            if last.index_count == 0 {
                last.clip = clip;
                last.index_start = idx_len;
                return;
            }
        }
        self.batches.push(DrawBatch { clip, index_start: idx_len, index_count: 0 });
    }

    fn flush_batch(&mut self) {
        let idx_len = self.geo.indices.len() as u32;
        if let Some(last) = self.batches.last_mut() {
            last.index_count = idx_len.saturating_sub(last.index_start);
            if last.index_count == 0 {
                self.batches.pop();
            }
        }
    }

    fn rounded_rect_path(rect: Rect, radius: f32) -> Path {
        let mut b = Path::builder();
        let r = radius.clamp(0.0, rect.min_dim() * 0.5);
        let bx = Box2D::new(point(rect.x, rect.y), point(rect.right(), rect.bottom()));
        b.add_rounded_rectangle(&bx, &BorderRadii::new(r), Winding::Positive);
        b.build()
    }
}

impl<'a> Canvas for MeshCanvas<'a> {
    fn text_scale(&self) -> f32 {
        self.text_scale
    }

    fn fill_rect(&mut self, rect: Rect, color: [f32; 4]) {
        if rect.w <= 0.0 || rect.h <= 0.0 || color[3] <= 0.0 {
            return;
        }
        self.ensure_batch();
        let base = self.geo.vertices.len() as u32;
        self.geo.vertices.extend_from_slice(&[
            Vertex { pos: [rect.x, rect.y], color },
            Vertex { pos: [rect.right(), rect.y], color },
            Vertex { pos: [rect.right(), rect.bottom()], color },
            Vertex { pos: [rect.x, rect.bottom()], color },
        ]);
        self.geo.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: [f32; 4]) {
        if rect.w <= 0.0 || rect.h <= 0.0 || color[3] <= 0.0 {
            return;
        }
        if radius <= 0.5 {
            self.fill_rect(rect, color);
            return;
        }
        let path = Self::rounded_rect_path(rect, radius);
        self.fill_path(&path, FillRule::NonZero, color);
    }

    fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, color: [f32; 4]) {
        if rect.w <= 0.0 || rect.h <= 0.0 || width <= 0.0 || color[3] <= 0.0 {
            return;
        }
        let path = Self::rounded_rect_path(rect, radius);
        self.stroke_path(&path, width, color);
    }

    fn fill_circle(&mut self, center: Vec2, radius: f32, color: [f32; 4]) {
        if radius <= 0.0 || color[3] <= 0.0 || !center.is_finite() {
            return;
        }
        let mut b = Path::builder();
        b.add_circle(point(center.x, center.y), radius, Winding::Positive);
        self.fill_path(&b.build(), FillRule::NonZero, color);
    }

    fn stroke_circle(&mut self, center: Vec2, radius: f32, width: f32, color: [f32; 4]) {
        if radius <= 0.0 || width <= 0.0 || color[3] <= 0.0 || !center.is_finite() {
            return;
        }
        let mut b = Path::builder();
        b.add_circle(point(center.x, center.y), radius, Winding::Positive);
        self.stroke_path(&b.build(), width, color);
    }

    fn stroke_line(&mut self, a: Vec2, b: Vec2, width: f32, color: [f32; 4]) {
        if width <= 0.0 || color[3] <= 0.0 || !a.is_finite() || !b.is_finite() {
            return;
        }
        if a.dist(b) < 1e-4 {
            return;
        }
        let mut pb = Path::builder();
        pb.begin(point(a.x, a.y));
        pb.line_to(point(b.x, b.y));
        pb.end(false);
        self.stroke_path(&pb.build(), width, color);
    }

    fn fill_path(&mut self, path: &Path, rule: FillRule, color: [f32; 4]) {
        if color[3] <= 0.0 {
            return;
        }
        self.ensure_batch();
        let opts = FillOptions::tolerance(0.25).with_fill_rule(rule);
        let _ = self.fill.tessellate_path(
            path,
            &opts,
            &mut BuffersBuilder::new(&mut self.geo, |v: FillVertex| Vertex {
                pos: v.position().to_array(),
                color,
            }),
        );
    }

    fn stroke_path(&mut self, path: &Path, width: f32, color: [f32; 4]) {
        if width <= 0.0 || color[3] <= 0.0 {
            return;
        }
        self.ensure_batch();
        let opts = StrokeOptions::tolerance(0.25)
            .with_line_width(width)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        let _ = self.stroke.tessellate_path(
            path,
            &opts,
            &mut BuffersBuilder::new(&mut self.geo, |v: StrokeVertex| Vertex {
                pos: v.position().to_array(),
                color,
            }),
        );
    }

    fn push_raw_triangles(&mut self, verts: &[Vertex], indices: &[u32]) {
        if verts.is_empty() || indices.is_empty() {
            return;
        }
        self.ensure_batch();
        let base = self.geo.vertices.len() as u32;
        self.geo.vertices.extend_from_slice(verts);
        self.geo.indices.extend(indices.iter().map(|&i| base + i));
    }

    fn push_clip(&mut self, rect: Rect) {
        let next = match self.current_clip() {
            Some(prev) => prev.intersect(rect),
            None => rect,
        };
        self.clip_stack.push(next);
    }

    fn pop_clip(&mut self) {
        self.clip_stack.pop();
    }

    fn text(
        &mut self,
        role: FontRole,
        text: &str,
        pos: Vec2,
        size: f32,
        color: [f32; 4],
        align: Align,
    ) {
        if text.is_empty() || size <= 0.0 || color[3] <= 0.0 {
            return;
        }
        let runs = self.text.layout_run(role, text, size * self.text_scale, pos, align);
        self.ensure_batch();
        for g in runs {
            let base = self.geo.vertices.len() as u32;
            self.geo.vertices.reserve(g.positions.len());
            for (k, &[gx, gy]) in g.positions.iter().enumerate() {
                // A colour glyph keeps its own colours (fading with the text's alpha); `INK` entries take the text's.
                let color = match g.colors.as_ref().and_then(|c| c.get(k)) {
                    Some(&[r, _, _, a]) if r < 0.0 => [color[0], color[1], color[2], color[3] * a],
                    Some(&[r, gg, b, a]) => [r, gg, b, a * color[3]],
                    None => color,
                };
                self.geo.vertices.push(Vertex { pos: [g.origin.x + gx * g.scale, g.origin.y + gy * g.scale], color });
            }
            self.geo.indices.extend(g.indices.iter().map(|&i| base + i));
        }
    }

    fn measure_text(&mut self, role: FontRole, text: &str, size: f32) -> Vec2 {
        self.text.measure(role, text, size * self.text_scale)
    }

    fn mark(&self) -> Option<Mark> {
        Some(Mark { vertices: self.geo.vertices.len(), indices: self.geo.indices.len(), batches: self.batches.len() })
    }

    fn capture_since(&self, mark: Mark, origin: Vec2) -> Option<Snapshot> {
        let vertices = self.geo.vertices.get(mark.vertices..)?;
        let indices = self.geo.indices.get(mark.indices..)?;
        let base = mark.vertices as u32;
        Some(Snapshot {
            vertices: vertices
                .iter()
                .map(|v| Vertex { pos: [v.pos[0] - origin.x, v.pos[1] - origin.y], color: v.color })
                .collect(),
            indices: indices.iter().map(|&i| i.saturating_sub(base)).collect(),
        })
    }

    fn rollback(&mut self, mark: Mark) {
        self.geo.vertices.truncate(mark.vertices);
        self.geo.indices.truncate(mark.indices);
        // Batches opened since the mark go; the one open at the mark is trimmed back (and re-counted at its flush).
        self.batches.truncate(mark.batches);
        if let Some(last) = self.batches.last_mut() {
            let end = last.index_start as usize + last.index_count as usize;
            if end > mark.indices {
                last.index_count = (mark.indices as u32).saturating_sub(last.index_start);
            }
        }
    }
}

/// Exact point-in-path hit test for irregular / curved widgets via `lyon::algorithms::hit_test`.
pub fn point_in_path(p: Vec2, path: &Path, rule: FillRule) -> bool {
    hit_test::hit_test_path(&point(p.x, p.y), path.iter(), rule, 0.25)
}
