//! Headless CPU triangle rasterizer (inspired by `tinsel::mirror`) and scrunch verification tools.

use crate::canvas::DrawList;
use crate::desk::Desk;
use crate::geom::{Rect, Vec2};
use crate::piece::Event;

/// Software RGBA8 framebuffer for headless visual inspection and CI tests.
pub struct Framebuffer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Framebuffer {
    pub fn rasterize(list: &DrawList, width: u32, height: u32) -> Self {
        let mut fb = Self {
            width,
            height,
            pixels: vec![0u8; (width * height * 4) as usize],
        };
        if width == 0 || height == 0 || list.size.x <= 0.0 || list.size.y <= 0.0 {
            return fb;
        }
        let sx = width as f32 / list.size.x;
        let sy = height as f32 / list.size.y;

        for batch in &list.batches {
            let clip = batch.clip.map(|r| {
                Rect::new(r.x * sx, r.y * sy, r.w * sx, r.h * sy)
            });
            let start = batch.index_start as usize;
            let end = (start + batch.index_count as usize).min(list.indices.len());
            for tri in list.indices[start..end].chunks_exact(3) {
                let (v0, v1, v2) = (
                    list.vertices[tri[0] as usize],
                    list.vertices[tri[1] as usize],
                    list.vertices[tri[2] as usize],
                );
                fb.draw_tri(
                    [v0.pos[0] * sx, v0.pos[1] * sy],
                    v0.color,
                    [v1.pos[0] * sx, v1.pos[1] * sy],
                    v1.color,
                    [v2.pos[0] * sx, v2.pos[1] * sy],
                    v2.color,
                    clip,
                );
            }
        }
        fb
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_tri(
        &mut self,
        p0: [f32; 2],
        c0: [f32; 4],
        p1: [f32; 2],
        c1: [f32; 4],
        p2: [f32; 2],
        c2: [f32; 4],
        clip: Option<Rect>,
    ) {
        let area = edge(p0, p1, p2);
        if area.abs() < 1e-5 {
            return;
        }
        let inv_area = 1.0 / area;

        let mut min_x = p0[0].min(p1[0]).min(p2[0]).floor().max(0.0);
        let mut min_y = p0[1].min(p1[1]).min(p2[1]).floor().max(0.0);
        let mut max_x = p0[0].max(p1[0]).max(p2[0]).ceil().min(self.width as f32);
        let mut max_y = p0[1].max(p1[1]).max(p2[1]).ceil().min(self.height as f32);

        if let Some(cl) = clip {
            min_x = min_x.max(cl.x.floor());
            min_y = min_y.max(cl.y.floor());
            max_x = max_x.min(cl.right().ceil());
            max_y = max_y.min(cl.bottom().ceil());
        }
        if min_x >= max_x || min_y >= max_y {
            return;
        }

        for py in (min_y as u32)..(max_y as u32) {
            for px in (min_x as u32)..(max_x as u32) {
                let p = [px as f32 + 0.5, py as f32 + 0.5];
                let w0 = edge(p1, p2, p) * inv_area;
                let w1 = edge(p2, p0, p) * inv_area;
                let w2 = edge(p0, p1, p) * inv_area;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let r = c0[0] * w0 + c1[0] * w1 + c2[0] * w2;
                    let g = c0[1] * w0 + c1[1] * w1 + c2[1] * w2;
                    let b = c0[2] * w0 + c1[2] * w1 + c2[2] * w2;
                    let a = (c0[3] * w0 + c1[3] * w1 + c2[3] * w2).clamp(0.0, 1.0);
                    let idx = ((py * self.width + px) * 4) as usize;
                    let dst = [
                        self.pixels[idx] as f32 / 255.0,
                        self.pixels[idx + 1] as f32 / 255.0,
                        self.pixels[idx + 2] as f32 / 255.0,
                    ];
                    let out_r = to_srgb(r) * a + dst[0] * (1.0 - a);
                    let out_g = to_srgb(g) * a + dst[1] * (1.0 - a);
                    let out_b = to_srgb(b) * a + dst[2] * (1.0 - a);
                    self.pixels[idx] = (out_r.clamp(0.0, 1.0) * 255.0) as u8;
                    self.pixels[idx + 1] = (out_g.clamp(0.0, 1.0) * 255.0) as u8;
                    self.pixels[idx + 2] = (out_b.clamp(0.0, 1.0) * 255.0) as u8;
                    self.pixels[idx + 3] = 255;
                }
            }
        }
    }

    #[cfg(any(test, feature = "testkit-png", feature = "save-png", feature = "bitmap-emoji"))]
    pub fn save_png(&self, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        Ok(())
    }
}

#[inline]
fn edge(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (c[0] - a[0]) * (b[1] - a[1]) - (c[1] - a[1]) * (b[0] - a[0])
}

#[inline]
fn to_srgb(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// Asserts that every vertex is finite and no two active paper regions overlap across
/// extreme window shapes (desktop, ultrawide, skinny vertical, tiny `/p` box, 12px ribbon).
pub fn assert_scrunch_safe(desk: &mut Desk) {
    let shapes = [
        Vec2::new(1280.0, 800.0),
        Vec2::new(2560.0, 300.0),
        Vec2::new(220.0, 960.0),
        Vec2::new(160.0, 120.0),
        Vec2::new(1200.0, 12.0),
        Vec2::new(12.0, 1200.0),
        Vec2::new(48.0, 48.0),
    ];

    for vp in shapes {
        // Step a few frames so springs move through intermediate states too.
        for step in 0..8 {
            let evs = if step == 2 {
                vec![Event::PointerDown(Vec2::new(vp.x * 0.25, vp.y * 0.5))]
            } else if step == 4 {
                vec![Event::PointerUp(Vec2::new(vp.x * 0.25, vp.y * 0.5))]
            } else {
                Vec::new()
            };
            let list = desk.frame(vp, 1.0 / 60.0, &evs);
            for v in &list.vertices {
                assert!(
                    v.pos[0].is_finite() && v.pos[1].is_finite(),
                    "non-finite vertex at viewport {vp:?}: {v:?}"
                );
            }
            let rects = desk.active_rects();
            for i in 0..rects.len() {
                for j in (i + 1)..rects.len() {
                    assert!(
                        !rects[i].overlaps_strict(rects[j], 0.5),
                        "overlap at viewport {vp:?}: {:?} vs {:?}",
                        rects[i],
                        rects[j]
                    );
                }
            }
        }
    }
}
