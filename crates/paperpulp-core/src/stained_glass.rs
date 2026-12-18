//! Colour glyphs, drawn as plain coloured triangles (no textures, same pipeline as everything else).
//!
//! Two kinds of colour font are understood:
//!
//! * **COLR** (v0 layers and v1 paint graphs, e.g. Twemoji-COLR, Noto Color Emoji's COLRv1 build): each layer is a
//!   glyph outline filled with a colour, so it tessellates like ordinary text, one pane of stained glass at a time.
//!   Solid fills are exact. Gradients are evaluated at the tessellation's vertices and blended across each triangle,
//!   so a gradient over a big flat pane is coarse; composite modes are drawn as plain "over"; nested clips use the
//!   innermost clip only.
//! * **Bitmap emoji** (CBDT / sbix PNG strikes, e.g. the usual Noto Color Emoji): the PNG is decoded once, shrunk to
//!   a mosaic of at most `MOSAIC_CELLS` squares a side, and drawn as coloured quads, after `tinsel::pulp::plaque`.
//!   Crisp at text sizes, visibly tiled when drawn large. The PNG is untrusted input: byte and size caps apply
//!   before and during decoding, and any failure just means "no colour glyph".

use lyon::path::Path;
use lyon::tessellation::{BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers};
use ttf_parser::colr::{ClipBox, CompositeMode, GradientExtend, Paint, Painter};
use ttf_parser::{Face, GlyphId, RgbaColor, Transform};

/// The most squares a side for a bitmap emoji's mosaic.
pub const MOSAIC_CELLS: usize = 32;
/// Refuse PNG strikes bigger than this (bytes of compressed data, and pixels a side).
#[cfg(feature = "bitmap-emoji")]
const PNG_BYTE_CAP: usize = 2 * 1024 * 1024;
#[cfg(feature = "bitmap-emoji")]
const PNG_SIDE_CAP: u32 = 1024;

/// Marks "the text's own colour" (COLR palette index 0xFFFF): any vertex with red below zero takes the ink colour,
/// keeping its alpha.
pub const INK: [f32; 4] = [-1.0, 0.0, 0.0, 1.0];
/// The foreground we hand ttf-parser, recognised on the way back out. Odd enough never to be a real palette entry
/// we'd care about mistaking.
const FOREGROUND_SENTINEL: RgbaColor = RgbaColor { red: 1, green: 2, blue: 3, alpha: 255 };

/// A tessellated colour glyph: positions in em (y down, origin on the baseline) with a colour per vertex.
pub struct Painted {
    pub positions: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

#[inline]
fn to_linear(c: u8) -> f32 {
    (c as f32 / 255.0).powf(2.2)
}

fn rgba_linear(c: RgbaColor) -> [f32; 4] {
    if (c.red, c.green, c.blue) == (FOREGROUND_SENTINEL.red, FOREGROUND_SENTINEL.green, FOREGROUND_SENTINEL.blue) {
        return [INK[0], INK[1], INK[2], c.alpha as f32 / 255.0];
    }
    [to_linear(c.red), to_linear(c.green), to_linear(c.blue), c.alpha as f32 / 255.0]
}

// ---------------------------------------------------------------------------------------------------------------
// Outlines with a transform
// ---------------------------------------------------------------------------------------------------------------

/// Font units -> em, y flipped down, after an affine `Transform` in font units (COLRv1 PaintTransform & friends).
pub(crate) struct ShapedOutline {
    builder: lyon::path::path::Builder,
    in_contour: bool,
    inv_upm: f32,
    t: Transform,
}

impl ShapedOutline {
    pub(crate) fn new(units_per_em: f32, t: Transform) -> Self {
        Self { builder: Path::builder(), in_contour: false, inv_upm: 1.0 / units_per_em.max(1.0), t }
    }

    #[inline]
    fn pt(&self, x: f32, y: f32) -> lyon::math::Point {
        let t = &self.t;
        let (fx, fy) = (t.a * x + t.c * y + t.e, t.b * x + t.d * y + t.f);
        lyon::math::point(fx * self.inv_upm, -fy * self.inv_upm)
    }

    pub(crate) fn build(mut self) -> Path {
        if self.in_contour {
            self.builder.end(true);
        }
        self.builder.build()
    }
}

impl ttf_parser::OutlineBuilder for ShapedOutline {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.in_contour {
            self.builder.end(true);
        }
        self.builder.begin(self.pt(x, y));
        self.in_contour = true;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        if self.in_contour {
            self.builder.line_to(self.pt(x, y));
        }
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        if self.in_contour {
            self.builder.quadratic_bezier_to(self.pt(x1, y1), self.pt(x, y));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        if self.in_contour {
            self.builder.cubic_bezier_to(self.pt(x1, y1), self.pt(x2, y2), self.pt(x, y));
        }
    }
    fn close(&mut self) {
        if self.in_contour {
            self.builder.end(true);
            self.in_contour = false;
        }
    }
}

// roadmap: a·b as affine maps, "apply `inner` first, then `outer`" (x' = a x + c y + e, y' = b x + d y + f).
fn compose(outer: &Transform, inner: &Transform) -> Transform {
    Transform {
        a: outer.a * inner.a + outer.c * inner.b,
        b: outer.b * inner.a + outer.d * inner.b,
        c: outer.a * inner.c + outer.c * inner.d,
        d: outer.b * inner.c + outer.d * inner.d,
        e: outer.a * inner.e + outer.c * inner.f + outer.e,
        f: outer.b * inner.e + outer.d * inner.f + outer.f,
    }
}

fn apply(t: &Transform, x: f32, y: f32) -> (f32, f32) {
    (t.a * x + t.c * y + t.e, t.b * x + t.d * y + t.f)
}

// ---------------------------------------------------------------------------------------------------------------
// Gradients
// ---------------------------------------------------------------------------------------------------------------

/// A paint reduced to "colour at a point in font units".
enum Fill {
    Solid([f32; 4]),
    /// Stops sorted by offset; `t` from the geometry below, then `extend`.
    Ramp { stops: Vec<(f32, [f32; 4])>, extend: GradientExtend, shape: Shape },
}

enum Shape {
    // roadmap: the gradient's isolines run parallel to p0->p2 and t is 0 through p0, 1 through p1. Writing
    // v - p0 = s (p2 - p0) + t (p1 - p0) and solving with 2-D cross products gives t = (d x w) / (d x u), with
    // d = p2 - p0, u = p1 - p0, w = v - p0. An affine map keeps that structure, so the points are mapped into font
    // space once and t is exact there. Degenerate (d parallel to u): plain projection onto u.
    Linear { p0: (f32, f32), u: (f32, f32), d: (f32, f32) },
    // roadmap: two circles, centre c(t) = c0 + t (c1 - c0), radius r(t) = r0 + t (r1 - r0). A point v sits on circle t
    // when |v - c(t)| = r(t): a quadratic a t^2 - 2 b t + c = 0 with a = |cd|^2 - dr^2, b = pd·cd + r0 dr,
    // c = |pd|^2 - r0^2 (cd = c1 - c0, pd = v - c0, dr = r1 - r0). The larger root with r(t) >= 0 wins, as the spec
    // paints later circles over earlier ones. Under a transform, centres are mapped and radii scaled by sqrt|det|
    // (exact for rotations and uniform scales, approximate for skews).
    Radial { c0: (f32, f32), r0: f32, c1: (f32, f32), r1: f32 },
    // roadmap: t = (angle of v about the centre, counter-clockwise in degrees, 0..360) mapped from start..end.
    // The transform's rotation is not applied to the angles (rare in practice).
    Sweep { c: (f32, f32), start: f32, end: f32 },
}

impl Fill {
    fn color_at(&self, x: f32, y: f32) -> [f32; 4] {
        match self {
            Fill::Solid(c) => *c,
            Fill::Ramp { stops, extend, shape } => {
                let t = shape.t_at(x, y);
                let t = match extend {
                    GradientExtend::Pad => t.clamp(0.0, 1.0),
                    GradientExtend::Repeat => t.rem_euclid(1.0),
                    GradientExtend::Reflect => {
                        let m = t.rem_euclid(2.0);
                        if m > 1.0 { 2.0 - m } else { m }
                    }
                };
                ramp(stops, t)
            }
        }
    }
}

impl Shape {
    fn t_at(&self, x: f32, y: f32) -> f32 {
        let cross = |a: (f32, f32), b: (f32, f32)| a.0 * b.1 - a.1 * b.0;
        match *self {
            Shape::Linear { p0, u, d } => {
                let w = (x - p0.0, y - p0.1);
                let den = cross(d, u);
                if den.abs() > 1e-6 {
                    cross(d, w) / den
                } else {
                    let uu = u.0 * u.0 + u.1 * u.1;
                    if uu > 1e-9 { (w.0 * u.0 + w.1 * u.1) / uu } else { 0.0 }
                }
            }
            Shape::Radial { c0, r0, c1, r1 } => {
                let cd = (c1.0 - c0.0, c1.1 - c0.1);
                let pd = (x - c0.0, y - c0.1);
                let dr = r1 - r0;
                let a = cd.0 * cd.0 + cd.1 * cd.1 - dr * dr;
                let b = pd.0 * cd.0 + pd.1 * cd.1 + r0 * dr;
                let c = pd.0 * pd.0 + pd.1 * pd.1 - r0 * r0;
                if a.abs() < 1e-6 {
                    return if b.abs() > 1e-9 { c / (2.0 * b) } else { 0.0 };
                }
                let disc = b * b - a * c;
                if disc < 0.0 {
                    return 0.0;
                }
                let root = disc.sqrt();
                let (hi, lo) = ((b + root) / a, (b - root) / a);
                let (hi, lo) = if hi >= lo { (hi, lo) } else { (lo, hi) };
                if r0 + hi * dr >= 0.0 { hi } else { lo }
            }
            Shape::Sweep { c, start, end } => {
                let ang = (y - c.1).atan2(x - c.0).to_degrees().rem_euclid(360.0);
                let span = end - start;
                if span.abs() < 1e-6 { 0.0 } else { (ang - start) / span }
            }
        }
    }
}

// roadmap: piecewise-linear blend between the two stops either side of t, in linear light (stops sorted).
fn ramp(stops: &[(f32, [f32; 4])], t: f32) -> [f32; 4] {
    let Some(first) = stops.first() else { return [0.0, 0.0, 0.0, 0.0] };
    if t <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let ((ta, ca), (tb, cb)) = (w[0], w[1]);
        if t <= tb {
            let k = if tb - ta > 1e-6 { (t - ta) / (tb - ta) } else { 1.0 };
            return std::array::from_fn(|i| ca[i] + (cb[i] - ca[i]) * k);
        }
    }
    stops.last().map(|s| s.1).unwrap_or(first.1)
}

// ---------------------------------------------------------------------------------------------------------------
// The COLR painter
// ---------------------------------------------------------------------------------------------------------------

struct Glazier<'f, 'a> {
    face: &'f Face<'a>,
    upm: f32,
    tess: &'f mut FillTessellator,
    /// The last outline asked for (v0 layers paint it directly; v1 clips to it first).
    outline: Option<Path>,
    /// Clip stack: `Some(path)` for a glyph clip, `None` for a clip box (boxes are ignored).
    clips: Vec<Option<Path>>,
    xforms: Vec<Transform>,
    out: Painted,
}

impl Glazier<'_, '_> {
    fn current(&self) -> Transform {
        self.xforms.last().copied().unwrap_or_default()
    }

    fn fill_for(&self, paint: Paint<'_>) -> Fill {
        let t = self.current();
        let coords = self.face.variation_coordinates();
        let sorted = |mut v: Vec<(f32, [f32; 4])>| {
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v
        };
        match paint {
            Paint::Solid(c) => Fill::Solid(rgba_linear(c)),
            Paint::LinearGradient(g) => {
                let stops = sorted(g.stops(0, coords).map(|s| (s.stop_offset, rgba_linear(s.color))).collect());
                let p0 = apply(&t, g.x0, g.y0);
                let p1 = apply(&t, g.x1, g.y1);
                let p2 = apply(&t, g.x2, g.y2);
                let shape = Shape::Linear { p0, u: (p1.0 - p0.0, p1.1 - p0.1), d: (p2.0 - p0.0, p2.1 - p0.1) };
                Fill::Ramp { stops, extend: g.extend, shape }
            }
            Paint::RadialGradient(g) => {
                let stops = sorted(g.stops(0, coords).map(|s| (s.stop_offset, rgba_linear(s.color))).collect());
                let k = (t.a * t.d - t.b * t.c).abs().sqrt();
                let shape = Shape::Radial { c0: apply(&t, g.x0, g.y0), r0: g.r0 * k, c1: apply(&t, g.x1, g.y1), r1: g.r1 * k };
                Fill::Ramp { stops, extend: g.extend, shape }
            }
            Paint::SweepGradient(g) => {
                let stops = sorted(g.stops(0, coords).map(|s| (s.stop_offset, rgba_linear(s.color))).collect());
                // F2DOT14 angles: 1.0 is 180 degrees.
                let shape = Shape::Sweep { c: apply(&t, g.center_x, g.center_y), start: g.start_angle * 180.0, end: g.end_angle * 180.0 };
                Fill::Ramp { stops, extend: g.extend, shape }
            }
        }
    }
}

impl<'a> Painter<'a> for Glazier<'_, 'a> {
    fn outline_glyph(&mut self, glyph_id: GlyphId) {
        let mut b = ShapedOutline::new(self.upm, self.current());
        self.outline = self.face.outline_glyph(glyph_id, &mut b).map(|_| b.build());
    }

    fn paint(&mut self, paint: Paint<'a>) {
        let region = self.clips.iter().rev().find_map(|c| c.clone()).or_else(|| self.outline.clone());
        let Some(region) = region else { return };
        let fill = self.fill_for(paint);
        let mut geo: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
        let opts = FillOptions::tolerance(0.008).with_fill_rule(FillRule::NonZero);
        if self
            .tess
            .tessellate_path(&region, &opts, &mut BuffersBuilder::new(&mut geo, |v: FillVertex| v.position().to_array()))
            .is_err()
        {
            return;
        }
        let base = self.out.positions.len() as u32;
        for &[x, y] in &geo.vertices {
            // Back from em, y down, to font units, y up, where the paint is defined.
            self.out.colors.push(fill.color_at(x * self.upm, -y * self.upm));
            self.out.positions.push([x, y]);
        }
        self.out.indices.extend(geo.indices.iter().map(|i| base + i));
    }

    fn push_clip(&mut self) {
        self.clips.push(self.outline.clone());
    }

    fn push_clip_box(&mut self, _clipbox: ClipBox) {
        self.clips.push(None);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn push_layer(&mut self, _mode: CompositeMode) {}

    fn pop_layer(&mut self) {}

    fn push_transform(&mut self, transform: Transform) {
        let next = compose(&self.current(), &transform);
        self.xforms.push(next);
    }

    fn pop_transform(&mut self) {
        self.xforms.pop();
    }
}

/// Paint a COLR glyph (palette 0) into coloured triangles, or `None` if it has no colour definition or paints
/// nothing.
pub fn paint_colr(face: &Face<'_>, gid: GlyphId, upm: f32, tess: &mut FillTessellator) -> Option<Painted> {
    if !face.is_color_glyph(gid) {
        return None;
    }
    let mut glazier = Glazier {
        face,
        upm,
        tess,
        outline: None,
        clips: Vec::new(),
        xforms: Vec::new(),
        out: Painted { positions: Vec::new(), colors: Vec::new(), indices: Vec::new() },
    };
    face.paint_color_glyph(gid, 0, FOREGROUND_SENTINEL, &mut glazier)?;
    (!glazier.out.indices.is_empty()).then_some(glazier.out)
}

// ---------------------------------------------------------------------------------------------------------------
// Bitmap emoji -> mosaic
// ---------------------------------------------------------------------------------------------------------------

#[cfg(feature = "bitmap-emoji")]
/// Turn a PNG colour strike (CBDT / sbix) into a mosaic of coloured quads, or `None` if there isn't one or it
/// won't decode within the caps.
pub fn paint_bitmap(face: &Face<'_>, gid: GlyphId) -> Option<Painted> {
    let img = face.glyph_raster_image(gid, 128)?;
    if img.format != ttf_parser::RasterImageFormat::PNG || img.data.len() > PNG_BYTE_CAP || img.pixels_per_em == 0 {
        return None;
    }
    let (w, h, rgba) = decode_png(img.data)?;
    let ppem = img.pixels_per_em as f32;
    // Metrics in pixels of the strike: x from the pen, y from the baseline up to the image's bottom edge.
    let (mw, mh) = if img.width > 0 && img.height > 0 { (img.width as f32, img.height as f32) } else { (w as f32, h as f32) };
    let left = img.x as f32 / ppem;
    let top = -(img.y as f32 + mh) / ppem;
    Some(mosaic(w, h, &rgba, left, top, mw / ppem, mh / ppem))
}

#[cfg(feature = "bitmap-emoji")]
// roadmap: read the header first and refuse sides over PNG_SIDE_CAP before decoding a pixel; let the decoder expand
// palettes and strip 16-bit to 8; convert whatever arrives to RGBA8. Any error is just "no picture".
fn decode_png(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut dec = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: 16 * 1024 * 1024 });
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > PNG_SIDE_CAP || h > PNG_SIDE_CAP {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (frame.width as usize, frame.height as usize);
    let px = &buf[..frame.buffer_size()];
    let rgba: Vec<u8> = match frame.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => px.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None, // EXPAND should have removed this
    };
    (rgba.len() == w * h * 4).then_some((w, h, rgba))
}

// roadmap: pick a cell grid of at most MOSAIC_CELLS a side keeping the picture's aspect (never more cells than
// pixels); box-average each cell in linear light, weighting colour by alpha so see-through pixels don't darken an
// edge; then walk each row merging neighbouring cells whose colours agree within a hair into one quad (most emoji
// have big flat areas, so this cuts the triangle count several-fold). Cells nearly transparent are skipped.
#[cfg_attr(not(feature = "bitmap-emoji"), allow(dead_code))]
fn mosaic(w: usize, h: usize, rgba: &[u8], left: f32, top: f32, em_w: f32, em_h: f32) -> Painted {
    let scale = (MOSAIC_CELLS as f32 / w.max(h) as f32).min(1.0);
    let cols = ((w as f32 * scale).round() as usize).max(1);
    let rows = ((h as f32 * scale).round() as usize).max(1);
    let mut cells = vec![[0.0f32; 4]; cols * rows];
    for (r, row) in cells.chunks_mut(cols).enumerate() {
        let (y0, y1) = (r * h / rows, ((r + 1) * h / rows).max(r * h / rows + 1));
        for (c, cell) in row.iter_mut().enumerate() {
            let (x0, x1) = (c * w / cols, ((c + 1) * w / cols).max(c * w / cols + 1));
            let (mut acc, mut alpha, mut n) = ([0.0f32; 3], 0.0f32, 0.0f32);
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let p = &rgba[(y * w + x) * 4..][..4];
                    let a = p[3] as f32 / 255.0;
                    for i in 0..3 {
                        acc[i] += to_linear(p[i]) * a;
                    }
                    alpha += a;
                    n += 1.0;
                }
            }
            *cell = if alpha > 1e-6 { [acc[0] / alpha, acc[1] / alpha, acc[2] / alpha, alpha / n.max(1.0)] } else { [0.0; 4] };
        }
    }
    let (cw, ch) = (em_w / cols as f32, em_h / rows as f32);
    let close = |a: &[f32; 4], b: &[f32; 4]| (0..4).all(|i| (a[i] - b[i]).abs() < 0.012);
    let mut out = Painted { positions: Vec::new(), colors: Vec::new(), indices: Vec::new() };
    for r in 0..rows {
        let mut c = 0;
        while c < cols {
            let color = cells[r * cols + c];
            let mut end = c + 1;
            while end < cols && close(&cells[r * cols + end], &color) {
                end += 1;
            }
            if color[3] > 0.04 {
                let (x0, x1) = (left + c as f32 * cw, left + end as f32 * cw);
                let (y0, y1) = (top + r as f32 * ch, top + (r + 1) as f32 * ch);
                let base = out.positions.len() as u32;
                out.positions.extend_from_slice(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
                out.colors.extend_from_slice(&[color; 4]);
                out.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
            c = end;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linear_ramp_is_exact_along_its_axis_and_pads() {
        let stops = vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 1.0])];
        // p0 = (0,0), p1 = (100,0), p2 = (0,100): isolines vertical.
        let f = Fill::Ramp { stops, extend: GradientExtend::Pad, shape: Shape::Linear { p0: (0.0, 0.0), u: (100.0, 0.0), d: (0.0, 100.0) } };
        assert!((f.color_at(25.0, 77.0)[0] - 0.25).abs() < 1e-5);
        assert_eq!(f.color_at(-50.0, 0.0)[0], 0.0);
        assert_eq!(f.color_at(500.0, 0.0)[0], 1.0);
    }

    #[test]
    fn a_concentric_radial_ramp_goes_by_distance() {
        let s = Shape::Radial { c0: (0.0, 0.0), r0: 0.0, c1: (0.0, 0.0), r1: 100.0 };
        assert!((s.t_at(30.0, 40.0) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_flat_bitmap_merges_into_few_quads() {
        let (w, h) = (64, 64);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| if i % w < 32 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
        let m = mosaic(w, h, &rgba, 0.0, -1.0, 1.0, 1.0);
        // 32 rows, each a red run and a blue run.
        assert_eq!(m.indices.len(), 32 * 2 * 6);
        assert!(m.colors.iter().all(|c| c[3] > 0.99));
    }
}
