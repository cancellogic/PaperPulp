//! Vector text via `ttf-parser` -> `lyon::tessellation::FillTessellator` with per-glyph caching.
//!
//! Ships unmodified SIL OFL 1.1 Atkinson Hyperlegible Next (`FontRole::Ui`) and
//! Atkinson Hyperlegible Mono (`FontRole::Mono`) by default, and accepts any `.ttf`/`.otf`
//! (e.g. Fira Code) at runtime via `TextEngine::set_font_bytes`.
//!
//! **Fallbacks.** A character the role's font doesn't have is looked up in the fallback fonts, in the order they
//! were added (`add_fallback_bytes` / `add_fallback_file`): a CJK font, a symbols font, an emoji font. Each face is
//! scaled by its own units-per-em; line metrics stay the primary font's.
//!
//! **Colour.** COLR fonts (layers and v1 gradients) and PNG bitmap emoji (CBDT / sbix) draw in their own colours;
//! see `stained_glass` for what's exact and what's approximated.

use std::collections::HashMap;
use std::sync::Arc;

use lyon::math::point;
use lyon::path::Path;
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};
use ttf_parser::{Face, OutlineBuilder, Tag};

use crate::geom::Vec2;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum FontRole {
    Ui,
    Mono,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
struct GlyphMesh {
    positions: Arc<[[f32; 2]]>,
    indices: Arc<[u32]>,
    /// A colour glyph's own colours, one per position (`stained_glass::INK` entries take the text colour).
    colors: Option<Arc<[[f32; 4]]>>,
    advance_em: f32,
}

/// One positioned glyph from `layout_run`: origin on the baseline, em scale, mesh, and its colours if it has any.
pub(crate) struct PlacedGlyph {
    pub origin: Vec2,
    pub scale: f32,
    pub positions: Arc<[[f32; 2]]>,
    pub indices: Arc<[u32]>,
    pub colors: Option<Arc<[[f32; 4]]>>,
}

struct FontSlot {
    bytes: Arc<[u8]>,
    units_per_em: f32,
    ascender_em: f32,
    descender_em: f32,
    weight: f32,
    version: u32,
}

impl FontSlot {
    fn from_bytes(bytes: Arc<[u8]>, weight: f32, version: u32) -> Result<Self, String> {
        let (upm, ascender_em, descender_em) = {
            let mut face = Face::parse(&bytes, 0).map_err(|e| format!("invalid font: {e:?}"))?;
            let _ = face.set_variation(Tag::from_bytes(b"wght"), weight);
            let upm = face.units_per_em().max(1) as f32;
            (upm, face.ascender() as f32 / upm, face.descender() as f32 / upm)
        };
        Ok(Self { bytes, units_per_em: upm, ascender_em, descender_em, weight, version })
    }
}

struct LyonOutline {
    builder: lyon::path::path::Builder,
    in_contour: bool,
    inv_upm: f32,
}

impl LyonOutline {
    fn new(units_per_em: f32) -> Self {
        Self {
            builder: Path::builder(),
            in_contour: false,
            inv_upm: 1.0 / units_per_em.max(1.0),
        }
    }

    #[inline]
    fn pt(&self, x: f32, y: f32) -> lyon::math::Point {
        // Flip font y-up into PaperPulp logical y-down (origin on baseline).
        point(x * self.inv_upm, -y * self.inv_upm)
    }

    fn build(mut self) -> Path {
        if self.in_contour {
            self.builder.end(true);
        }
        self.builder.build()
    }
}

impl OutlineBuilder for LyonOutline {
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

/// Manages loaded fonts and a per-glyph `lyon` triangle cache.
pub struct TextEngine {
    ui: Option<FontSlot>,
    mono: Option<FontSlot>,
    /// Faces tried, in order, for characters the role's font lacks.
    fallbacks: Vec<FontSlot>,
    next_version: u32,
    cache: HashMap<(FontRole, u32, char), GlyphMesh>,
    tess: FillTessellator,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    /// Creates a `TextEngine` preloaded with the enabled default embedded fonts
    /// (Atkinson Hyperlegible Next + Atkinson Hyperlegible Mono).
    pub fn new() -> Self {
        let mut eng = Self {
            ui: None,
            mono: None,
            fallbacks: Vec::new(),
            next_version: 1,
            cache: HashMap::new(),
            tess: FillTessellator::new(),
        };
        #[cfg(feature = "font-ui")]
        {
            static UI_TTF: &[u8] = include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext.ttf");
            let _ = eng.set_font_bytes(FontRole::Ui, UI_TTF.to_vec());
        }
        #[cfg(feature = "font-mono")]
        {
            static MONO_TTF: &[u8] = include_bytes!("../assets/fonts/AtkinsonHyperlegibleMono.ttf");
            let _ = eng.set_font_bytes(FontRole::Mono, MONO_TTF.to_vec());
        }
        eng
    }

    /// Replace `FontRole::Ui` or `FontRole::Mono` with any `.ttf`/`.otf` bytes (e.g. Fira Code).
    pub fn set_font_bytes(&mut self, role: FontRole, bytes: Vec<u8>) -> Result<(), String> {
        let ver = self.next_version;
        self.next_version = self.next_version.wrapping_add(1);
        let default_w = 560.0;
        let slot = FontSlot::from_bytes(Arc::from(bytes), default_w, ver)?;
        match role {
            FontRole::Ui => self.ui = Some(slot),
            FontRole::Mono => self.mono = Some(slot),
        }
        self.cache.retain(|&(r, _, _), _| r != role);
        Ok(())
    }

    /// Adjust variable font weight (`200.0..=800.0`, default `560.0` Medium-SemiBold) for crisp legibility.
    pub fn set_weight(&mut self, role: FontRole, weight: f32) {
        let w = weight.clamp(200.0, 800.0);
        let ver = self.next_version;
        self.next_version = self.next_version.wrapping_add(1);
        let slot = match role {
            FontRole::Ui => self.ui.as_mut(),
            FontRole::Mono => self.mono.as_mut(),
        };
        if let Some(s) = slot {
            s.weight = w;
            s.version = ver;
            self.cache.retain(|&(r, _, _), _| r != role);
        }
    }

    /// Convenience loader from a file path on disk (e.g. FiraCode-Regular.ttf).
    pub fn set_font_file(
        &mut self,
        role: FontRole,
        path: impl AsRef<std::path::Path>,
    ) -> Result<(), String> {
        let bytes = read_bounded_font(path.as_ref())?;
        self.set_font_bytes(role, bytes)
    }

    /// Add a fallback font (any `.ttf` / `.otf` / `.ttc` first face): tried, after the role's own font and any
    /// fallbacks added before it, for characters those don't have. Shared by both roles.
    pub fn add_fallback_bytes(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        let ver = self.next_version;
        self.next_version = self.next_version.wrapping_add(1);
        self.fallbacks.push(FontSlot::from_bytes(Arc::from(bytes), 400.0, ver)?);
        // Characters that fell through to '?' before may have a home now.
        self.cache.clear();
        Ok(())
    }

    /// `add_fallback_bytes` from a file on disk (e.g. `/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf`).
    pub fn add_fallback_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<(), String> {
        let bytes = read_bounded_font(path.as_ref())?;
        self.add_fallback_bytes(bytes)
    }

    /// Forget every fallback font.
    pub fn clear_fallbacks(&mut self) {
        self.fallbacks.clear();
        self.cache.clear();
    }

    fn slot(&self, role: FontRole) -> Option<&FontSlot> {
        match role {
            FontRole::Ui => self.ui.as_ref().or(self.mono.as_ref()),
            FontRole::Mono => self.mono.as_ref().or(self.ui.as_ref()),
        }
    }

    // roadmap: the role's own face first, then each fallback in order; the first face with a real glyph for `ch`
    // (not .notdef) draws it. Nobody has it: the primary face's '?'. Within the chosen face: a COLR definition
    // first, then a PNG bitmap strike, then the plain outline. The result is cached per (role, version, char); adding
    // a fallback clears the cache.
    fn glyph(&mut self, role: FontRole, ch: char) -> Option<GlyphMesh> {
        let version = self.slot(role)?.version;
        let key = (role, version, ch);
        if let Some(hit) = self.cache.get(&key) {
            return Some(hit.clone());
        }
        let faces: Vec<(Arc<[u8]>, f32, f32)> = self
            .slot(role)
            .into_iter()
            .chain(self.fallbacks.iter())
            .map(|s| (Arc::clone(&s.bytes), s.units_per_em, s.weight))
            .collect();
        let found = faces.iter().find_map(|(bytes, upm, weight)| {
            let mut face = Face::parse(bytes, 0).ok()?;
            let _ = face.set_variation(Tag::from_bytes(b"wght"), *weight);
            let gid = face.glyph_index(ch).filter(|g| g.0 != 0)?;
            Some((bytes, *upm, *weight, gid))
        });
        let (bytes, upm, weight, gid) = match found {
            Some((b, u, w, g)) => (Arc::clone(b), u, w, g),
            None => {
                let (b, u, w) = faces.first()?;
                let face = Face::parse(b, 0).ok()?;
                (Arc::clone(b), *u, *w, face.glyph_index('?')?)
            }
        };
        let mut face = Face::parse(&bytes, 0).ok()?;
        let _ = face.set_variation(Tag::from_bytes(b"wght"), weight);
        let advance_em = face.glyph_hor_advance(gid).unwrap_or(0) as f32 / upm;

        let painted = crate::stained_glass::paint_colr(&face, gid, upm, &mut self.tess);
        #[cfg(feature = "bitmap-emoji")]
        let painted = painted.or_else(|| crate::stained_glass::paint_bitmap(&face, gid));
        let mesh = if let Some(p) = painted {
            GlyphMesh {
                positions: Arc::from(p.positions),
                indices: Arc::from(p.indices),
                colors: Some(Arc::from(p.colors)),
                advance_em,
            }
        } else {
            let mut outline = LyonOutline::new(upm);
            let mut geo: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
            if face.outline_glyph(gid, &mut outline).is_some() {
                let path = outline.build();
                let opts = FillOptions::tolerance(0.012).with_fill_rule(FillRule::NonZero);
                let _ = self.tess.tessellate_path(
                    &path,
                    &opts,
                    &mut BuffersBuilder::new(&mut geo, |v: FillVertex| v.position().to_array()),
                );
            }
            GlyphMesh { positions: Arc::from(geo.vertices), indices: Arc::from(geo.indices), colors: None, advance_em }
        };

        self.cache.insert(key, mesh.clone());
        Some(mesh)
    }

    /// Measure single-line `(width, line_height)` in logical dp.
    pub fn measure(&mut self, role: FontRole, text: &str, size: f32) -> Vec2 {
        let line_h = self
            .slot(role)
            .map(|s| (s.ascender_em - s.descender_em) * size)
            .unwrap_or(size);
        let mut w = 0.0_f32;
        for ch in text.chars() {
            if let Some(g) = self.glyph(role, ch) {
                w += g.advance_em * size;
            }
        }
        Vec2::new(w, line_h)
    }

    /// Lay out a single line positioned by its vertical center `pos.y` and horizontal `align`.
    pub(crate) fn layout_run(
        &mut self,
        role: FontRole,
        text: &str,
        size: f32,
        pos: Vec2,
        align: Align,
    ) -> Vec<PlacedGlyph> {
        let Some(slot) = self.slot(role) else {
            return Vec::new();
        };
        let baseline_y = pos.y + (slot.ascender_em + slot.descender_em) * 0.5 * size;
        let total_w = self.measure(role, text, size).x;
        let mut x = match align {
            Align::Left => pos.x,
            Align::Center => pos.x - total_w * 0.5,
            Align::Right => pos.x - total_w,
        };
        let mut out = Vec::with_capacity(text.len());
        for ch in text.chars() {
            if let Some(g) = self.glyph(role, ch) {
                if !g.indices.is_empty() {
                    out.push(PlacedGlyph {
                        origin: Vec2::new(x, baseline_y),
                        scale: size,
                        positions: g.positions,
                        indices: g.indices,
                        colors: g.colors,
                    });
                }
                x += g.advance_em * size;
            }
        }
        out
    }

    pub fn cached_glyph_count(&self) -> usize {
        self.cache.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Canvas, MeshCanvas};
    use crate::testkit::Framebuffer;

    const COLR_TEST: &[u8] = include_bytes!("../tests/fixtures/colr_test.ttf");
    const NOTO_EMOJI: &str = "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf";

    /// The test font as the primary face, Atkinson as its fallback.
    fn painted_engine() -> TextEngine {
        let mut t = TextEngine::new();
        let atkinson = t.ui.as_ref().map(|s| s.bytes.to_vec()).expect("default ui font");
        t.set_font_bytes(FontRole::Ui, COLR_TEST.to_vec()).unwrap();
        t.add_fallback_bytes(atkinson).unwrap();
        t
    }

    #[test]
    fn a_character_the_font_lacks_comes_from_a_fallback() {
        let mut t = painted_engine();
        let z = t.glyph(FontRole::Ui, 'z').unwrap();
        assert!(!z.indices.is_empty(), "'z' is not in the test font: Atkinson drew it");
        assert!(z.advance_em < 0.9, "scaled by Atkinson's own em, not the test font's 1000-unit squares");
        let x = t.glyph(FontRole::Ui, 'x').unwrap();
        assert_eq!(x.advance_em, 1.0, "the primary still wins for what it has");
        assert!(x.colors.is_none(), "a plain outline stays in the text colour");
    }

    #[test]
    fn colr_layers_keep_their_palette_and_the_ink_layer() {
        let mut t = painted_engine();
        let a = t.glyph(FontRole::Ui, 'A').unwrap();
        let colors = a.colors.expect("COLR glyph has colours");
        let has = |want: fn(&[f32; 4]) -> bool| colors.iter().any(want);
        assert!(has(|c| c[2] > 0.9 && c[0] < 0.1), "blue layer");
        assert!(has(|c| c[0] > 0.9 && c[2] < 0.1), "red layer");
        assert!(has(|c| c[0] < 0.0), "the 0xFFFF layer takes the text colour");
    }

    #[test]
    fn a_colr_v1_gradient_runs_left_to_right() {
        let mut t = painted_engine();
        let b = t.glyph(FontRole::Ui, 'B').unwrap();
        let colors = b.colors.expect("gradient glyph has colours");
        let (mut left, mut right) = (None, None);
        for (p, c) in b.positions.iter().zip(colors.iter()) {
            if p[0] < 0.01 {
                left = Some(*c);
            }
            if p[0] > 0.99 {
                right = Some(*c);
            }
        }
        let (l, r) = (left.unwrap(), right.unwrap());
        assert!(l[0] > 0.9 && l[1] < 0.1, "red at the left edge, got {l:?}");
        assert!(r[1] > 0.9 && r[0] < 0.1, "green at the right edge, got {r:?}");
    }

    #[test]
    fn colour_glyphs_draw_in_their_own_colours() {
        let mut t = painted_engine();
        let vp = Vec2::new(240.0, 80.0);
        let mut c = MeshCanvas::new(vp, &mut t);
        c.fill_rect(crate::geom::Rect::from_size(vp.x, vp.y), [1.0, 1.0, 1.0, 1.0]);
        c.text(FontRole::Ui, "AxB", Vec2::new(10.0, 40.0), 40.0, [0.0, 0.0, 0.0, 1.0], Align::Left);
        let list = c.finish();
        let fb = Framebuffer::rasterize(&list, 240, 80);
        if std::env::var_os("PAPERPULP_SAVE_RENDERS").is_some() {
            let _ = fb.save_png(std::env::temp_dir().join("paperpulp_colr_text.png"));
        }
        let px = |x: usize, y: usize| {
            let i = (y * 240 + x) * 4;
            [fb.pixels[i], fb.pixels[i + 1], fb.pixels[i + 2]]
        };
        let count = |f: &dyn Fn([u8; 3]) -> bool| (0..80).flat_map(|y| (0..240).map(move |x| (x, y))).filter(|&(x, y)| f(px(x, y))).count();
        assert!(count(&|p| p[2] > 200 && p[0] < 60 && p[1] < 60) > 50, "blue pixels from 'A'");
        assert!(count(&|p| p[0] > 200 && p[1] < 60 && p[2] < 60) > 50, "red pixels from 'A' and 'B'");
        assert!(count(&|p| p[1] > 200 && p[0] < 60 && p[2] < 60) > 20, "green pixels from 'B'");
        assert!(count(&|p| p[0] < 30 && p[1] < 30 && p[2] < 30) > 50, "black ink from 'x' and A's bar");
    }

    #[test]
    fn bitmap_emoji_become_a_mosaic() {
        let Ok(bytes) = std::fs::read(NOTO_EMOJI) else {
            eprintln!("no {NOTO_EMOJI} here: skipping the bitmap-emoji check");
            return;
        };
        let mut t = TextEngine::new();
        t.add_fallback_bytes(bytes).unwrap();
        let g = t.glyph(FontRole::Ui, '\u{1F600}').unwrap();
        let colors = g.colors.expect("CBDT emoji comes back coloured");
        assert!(!g.indices.is_empty());
        let quads = g.indices.len() / 6;
        assert!(quads < crate::stained_glass::MOSAIC_CELLS * crate::stained_glass::MOSAIC_CELLS, "runs merge: {quads} quads");
        assert!(colors.iter().any(|c| c[0] > 0.5 && c[1] > 0.3 && c[2] < 0.2), "a yellow-ish face");
        let top = g.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let bottom = g.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        assert!(top < -0.6 && bottom > -0.05 && bottom < 0.35, "sits on the baseline like a capital: {top}..{bottom}");
        if std::env::var_os("PAPERPULP_SAVE_RENDERS").is_some() {
            let vp = Vec2::new(360.0, 90.0);
            let mut c = MeshCanvas::new(vp, &mut t);
            c.fill_rect(crate::geom::Rect::from_size(vp.x, vp.y), [1.0, 1.0, 1.0, 1.0]);
            c.text(FontRole::Ui, "Hi \u{1F600}\u{1F33B}\u{1F98A}\u{1F347}!", Vec2::new(10.0, 45.0), 36.0, [0.0, 0.0, 0.0, 1.0], Align::Left);
            let list = c.finish();
            let _ = Framebuffer::rasterize(&list, 720, 180).save_png(std::env::temp_dir().join("paperpulp_emoji_text.png"));
        }
    }
}

/// Maximum size accepted when loading a font file from disk (64 MiB).
const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;

fn read_bounded_font(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let f = std::fs::File::open(path).map_err(|e| format!("failed reading font: {e}"))?;
    let mut buf = Vec::new();
    f.take(MAX_FONT_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed reading font: {e}"))?;
    if buf.len() as u64 > MAX_FONT_BYTES {
        return Err("font file exceeds 64 MiB safety limit".into());
    }
    Ok(buf)
}
