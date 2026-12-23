//! One type scale for every piece, so the reader (not each widget's author) decides how big text is.
//!
//! Roadmap:
//! - Widgets draw words at one of five sizes, fixed ratios of a 12 px body: Tiny 0.66, Small 0.8, Normal 1, Large 1.2,
//!   Huge 1.5. That is the usual 1.2-step type ladder (0.69, 0.83, 1, 1.2, 1.44), rounded to numbers you can keep in
//!   your head. Labels and values are Normal, secondary lines (units, captions, chart ticks) Small, titles Large.
//!   Nothing in PaperPulp uses Tiny by default; it is there for text the reader has said they can spare.
//! - The reader's text size (Cmd/Ctrl + and −, saved with their preferences for every PaperPulp app) multiplies the
//!   whole scale on the canvas: 0.5× (6 px body, small low-resolution screens) to 2.5× (30 px).
//! - Instruments are the one exception: a gauge's digits, a clock face, a DIGITAL readout are sized to fit their
//!   piece (and grow with it), and still ride the reader's multiplier.
//! - Sizes are logical pixels, not points: 12 px is about 9 pt.

/// Text the reader has agreed to squint at. About 7.9 px at 1×.
pub const TEXT_TINY: f32 = BODY_PX * 0.66;
/// Secondary lines: units, captions, chart ticks, "3 of 12". 9.6 px at 1×.
pub const TEXT_SMALL: f32 = BODY_PX * 0.8;
/// Body text: labels, values, menu choices, pages. 12 px at 1×.
pub const TEXT_NORMAL: f32 = BODY_PX;
/// Titles. 14.4 px at 1×.
pub const TEXT_LARGE: f32 = BODY_PX * 1.2;
/// Headlines (a book's cover). 18 px at 1×.
pub const TEXT_HUGE: f32 = BODY_PX * 1.5;

/// Atkinson Hyperlegible Mono's advance per pixel of font size (measured): with a monospace face, a string's width
/// is arithmetic, so a `size_hint` can ask for room for its words without a canvas.
pub const MONO_ADVANCE: f32 = 0.632;
/// The UI font's average advance per character, in ems, for sizing before any text is measured: ordinary titles
/// measure 0.48–0.56 ("Release build" 0.48, "Power" 0.56); this sits near the top so estimates err roomy.
pub const UI_ADVANCE: f32 = 0.54;

/// The body size everything else is a ratio of, before the reader's multiplier.
pub const BODY_PX: f32 = 12.0;

/// Smallest reader multiplier: a 6 px body.
pub const SCALE_MIN: f32 = 0.5;
/// Largest reader multiplier: a 30 px body.
pub const SCALE_MAX: f32 = 2.5;

/// A size for text that belongs to an instrument's face (a gauge's digits, its OFF flag): `px` on screen whatever the
/// reader's text size, because the face it must fit doesn't grow with Cmd+. The reader's way to bigger digits is the
/// gauge's own DIGITAL petal, or a bigger piece.
pub fn instrument(c: &dyn crate::canvas::Canvas, px: f32) -> f32 {
    px / c.text_scale().max(0.01)
}

/// `text` as it fits in `max_w` (on-screen pixels) at `size`: whole, or cut short with "…". Empty if not even "…" fits.
pub fn fit_width(c: &mut dyn crate::canvas::Canvas, role: crate::text::FontRole, text: &str, size: f32, max_w: f32) -> String {
    if c.measure_text(role, text, size).x <= max_w {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.trim_end().chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let cut: String = chars.iter().collect::<String>().trim_end().to_string() + "…";
        if c.measure_text(role, &cut, size).x <= max_w {
            return cut;
        }
    }
    String::new()
}

thread_local! {
    static READER_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

/// The reader's text size on this (UI) thread, as the desk last set it: what layouts and `size_hint`s may read.
pub fn reader_scale() -> f32 {
    READER_SCALE.with(std::cell::Cell::get)
}

/// Set by the desk before each layout (from `Theme::text_scale`), like `motion::set_reduce_motion`.
pub fn set_reader_scale(scale: f32) {
    READER_SCALE.with(|s| s.set(clamp_scale(scale)));
}

/// How much a piece's requested room grows with the reader's text size. Pieces give `size_hint` at 1×; the layout
/// multiplies Open and Compact hints by this, so bigger words get bigger pieces (and pieces fold, rather than
/// squeeze their words, when the window runs out). Fully with bigger text; half as fast below 1×, so a small-text
/// reader gets denser desks without instruments shrinking to stamps.
pub fn hint_factor() -> f32 {
    let s = reader_scale();
    if s >= 1.0 { s } else { 0.5 + 0.5 * s }
}

/// A reader multiplier made safe: inside `SCALE_MIN..=SCALE_MAX`, and 1× for nonsense (NaN, ∞).
pub fn clamp_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(SCALE_MIN, SCALE_MAX)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_keeps_its_ratios_and_the_multiplier_stays_sane() {
        assert_eq!(TEXT_NORMAL, 12.0);
        assert!((TEXT_SMALL / TEXT_NORMAL - 0.8).abs() < 1e-6 && (TEXT_TINY / TEXT_NORMAL - 0.66).abs() < 1e-6);
        assert!((TEXT_LARGE / TEXT_NORMAL - 1.2).abs() < 1e-6 && (TEXT_HUGE / TEXT_NORMAL - 1.5).abs() < 1e-6);
        assert_eq!(clamp_scale(0.1), 0.5);
        assert_eq!(clamp_scale(9.0), 2.5);
        assert_eq!(clamp_scale(f32::NAN), 1.0);
        assert_eq!(clamp_scale(1.25), 1.25);
    }

    #[test]
    fn instrument_text_ignores_the_readers_multiplier() {
        let mut text = crate::text::TextEngine::new();
        let canvas = crate::canvas::MeshCanvas::with_text_scale(crate::geom::Vec2::new(100.0, 100.0), &mut text, 2.0);
        assert_eq!(crate::canvas::Canvas::text_scale(&canvas), 2.0);
        assert_eq!(instrument(&canvas, 14.0), 7.0, "drawn at 7, scaled by 2: 14 px on screen, as the face wants");
    }
}
