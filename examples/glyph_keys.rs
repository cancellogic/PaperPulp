// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! A glyph keyboard over a little pumpkin patch (`cargo run --example glyph_keys`).
//!
//! Press ` (the key left of 1) or click Keys: the board floats over the dimmed patch and takes the real keyboard.
//! - 1 2 3: the cultivars (Jack, Ghost, Gourd), on and off.
//! - Q-A-Z, leaves; W-S-X, shape; E-D-C, size. The top and bottom keys show where they go (the tall pumpkin on W,
//!   the squat one on X); the home key shows where it is now, and snaps back.
//! - N: night, with a flickering jack-o'-lantern on its key. M: the moon (new, half, full: a look per step).
//! - G: wind, one key round a series (calm, breeze, wind, gale, storm; Shift + G steps back): the key's outline
//!   glows round as far as the wind goes.
//! - H J: rain, a pair: H toward dry, J toward a downpour, with a bar along their feet.
//! - Escape puts everything back, Delete replants, Enter keeps. Hover any key for its name.
//!
//! Keys are by position, so on AZERTY the leaves column is A-Q-W: wherever Q sits on a US keyboard.

use paperpulp_core::{Canvas, Desk, Event, Fold, GlyphCtx, Keyboard, KeyboardMsg, Piece, Rect, Theme, Touch, Var, Vec2};
use paperpulp_core::{Button, LayoutStyle};
use paperpulp_desktop::DesktopApp;

const CULTIVARS: [(&str, [f32; 4]); 3] = [
    ("Jack", [0.93, 0.45, 0.08, 1.0]),
    ("Ghost", [0.90, 0.88, 0.80, 1.0]),
    ("Gourd", [0.42, 0.62, 0.20, 1.0]),
];
const VINE: [f32; 4] = [0.20, 0.42, 0.16, 1.0];
const STEM: [f32; 4] = [0.36, 0.26, 0.12, 1.0];
const CANDLE: [f32; 4] = [1.0, 0.82, 0.30, 1.0];

/// Everything the board turns, shared with the patch that shows it.
#[derive(Clone)]
struct Settings {
    grown: [Var<bool>; 3],
    leaves: Var<f32>,
    shape: Var<f32>,
    size: Var<f32>,
    night: Var<bool>,
    moon: Var<f32>,
    wind: Var<f32>,
    rain: Var<f32>,
    planting: Var<f32>,
}

struct Patch(Settings);

impl Piece for Patch {
    fn title(&self) -> &str {
        "Patch"
    }
    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(520.0, 320.0),
            Fold::Compact => Vec2::new(260.0, 160.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }
    fn input(&mut self, _ev: &Event, _rect: Rect, _fold: Fold) -> Touch {
        Touch::NONE
    }
    fn step(&mut self, _dt: f32) {}

    // roadmap: nine plots in a 3 × 3 grid, each nudged by a hash of (plot, planting) so "replant" moves them. Plot k
    // grows the k-th cultivar among those switched on (none on: bare soil). Leaves are discs on a ring around the
    // fruit; the fruit is drawn by `pumpkin`, the same function the keys use.
    fn draw(&self, c: &mut dyn Canvas, rect: Rect, _fold: Fold, theme: &Theme) {
        let s = &self.0;
        let night = s.night.get();
        let moonlight = if night { s.moon.get() * 0.05 } else { 0.0 };
        let soil = if night { [0.08 + moonlight, 0.07 + moonlight, 0.10 + moonlight * 1.4, 1.0] } else { [0.36, 0.27, 0.18, 1.0] };
        c.fill_rounded_rect(rect, theme.radius, soil);
        if night && s.moon.get() > 0.0 {
            moon(c, Vec2::new(rect.right() - 40.0, rect.y + 36.0), 18.0, s.moon.get());
        }
        let wind = s.wind.get();
        for k in 0..(wind * 12.0) as u32 {
            let y = rect.y + rect.h * hash(k, 7);
            let x = rect.x + rect.w * hash(k, 9) * 0.8;
            let len = rect.w * (0.06 + 0.1 * wind);
            c.stroke_line(Vec2::new(x, y), Vec2::new(x + len, y - len * 0.08), 1.5, [0.85, 0.9, 0.95, 0.35]);
        }
        let rain = s.rain.get();
        for k in 0..(rain * 14.0) as u32 {
            let x = rect.x + rect.w * hash(k, 3);
            let y = rect.y + rect.h * hash(k, 5);
            c.stroke_line(Vec2::new(x, y), Vec2::new(x - 4.0 - wind * 8.0, y + 12.0), 1.4, [0.6, 0.75, 0.95, 0.55]);
        }
        let on: Vec<usize> = (0..3).filter(|&i| s.grown[i].get()).collect();
        if on.is_empty() {
            return;
        }
        let cell = Vec2::new(rect.w / 3.0, rect.h / 3.0);
        let seed = s.planting.get() as u32;
        for k in 0..9u32 {
            let jx = (hash(k, seed) - 0.5) * cell.x * 0.35;
            let jy = (hash(k + 17, seed) - 0.5) * cell.y * 0.30;
            let at = Vec2::new(rect.x + cell.x * ((k % 3) as f32 + 0.5) + jx, rect.y + cell.y * ((k / 3) as f32 + 0.55) + jy);
            let r = cell.y.min(cell.x) * 0.22 * s.size.get();
            let leaves = s.leaves.get().round() as u32;
            let sway = wind * r * 0.35; // leaves lean with the wind
            for l in 0..leaves {
                let a = l as f32 / leaves.max(1) as f32 * std::f32::consts::TAU + hash(k, l) * 0.6;
                c.fill_circle(Vec2::new(at.x + a.cos() * r * 1.5 + sway, at.y + a.sin() * r * 1.1), r * 0.42, VINE);
            }
            let colour = CULTIVARS[on[k as usize % on.len()]].1;
            pumpkin(c, at, r, s.shape.get(), colour, night.then_some(1.0));
        }
    }
}

/// A cheap repeatable 0..1 from two numbers (for "where does plot k go in planting n").
fn hash(a: u32, b: u32) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

// roadmap: a pumpkin of radius `r` (half its width) and `shape` = height / width, as three overlapping rounded
// ribs (the middle one in front) and a stem. `glow` (0..1) lights a jack-o'-lantern's face from inside.
fn pumpkin(c: &mut dyn Canvas, at: Vec2, r: f32, shape: f32, colour: [f32; 4], glow: Option<f32>) {
    let h = 2.0 * r * shape;
    let shade = [colour[0] * 0.78, colour[1] * 0.78, colour[2] * 0.78, colour[3]];
    for (dx, w, col) in [(-0.42, 1.1, shade), (0.42, 1.1, shade), (0.0, 1.25, colour)] {
        let rib = Rect::new(at.x + dx * r - w * r * 0.5, at.y - h * 0.5, w * r, h);
        c.fill_rounded_rect(rib, rib.w.min(rib.h) * 0.5, col);
    }
    c.fill_rounded_rect(Rect::new(at.x - r * 0.1, at.y - h * 0.5 - r * 0.3, r * 0.2, r * 0.38), r * 0.06, STEM);
    if let Some(g) = glow {
        let lit = [CANDLE[0], CANDLE[1] * (0.75 + 0.25 * g), CANDLE[2], 0.55 + 0.45 * g];
        for side in [-1.0, 1.0] {
            c.fill_circle(Vec2::new(at.x + side * r * 0.36, at.y - h * 0.12), r * 0.15, lit);
        }
        c.fill_rounded_rect(Rect::new(at.x - r * 0.42, at.y + h * 0.08, r * 0.84, h * 0.16), h * 0.06, lit);
    }
}

/// The moon at `phase` (0 new, 0.5 half, 1 full): a pale disc with the dark part laid over it.
fn moon(c: &mut dyn Canvas, at: Vec2, r: f32, phase: f32) {
    let pale = [0.92, 0.92, 0.82, 1.0];
    let dark = [0.10, 0.10, 0.14, 1.0];
    c.fill_circle(at, r, pale);
    if phase < 0.99 {
        let shift = r * 2.0 * phase.clamp(0.0, 1.0);
        c.fill_circle(Vec2::new(at.x - shift, at.y), r * 1.02, dark);
    }
}

// One look per moon phase (a cycle's `.glyphs([…])`): each is its own drawing function.
fn new_moon(c: &mut dyn Canvas, g: &GlyphCtx<'_>, _: f32) -> Option<f32> {
    c.fill_circle(g.center(), g.radius() * 0.55, [0.25, 0.27, 0.32, 1.0]);
    None
}
fn half_moon(c: &mut dyn Canvas, g: &GlyphCtx<'_>, _: f32) -> Option<f32> {
    moon(c, g.center(), g.radius() * 0.55, 0.5);
    None
}
fn full_moon(c: &mut dyn Canvas, g: &GlyphCtx<'_>, _: f32) -> Option<f32> {
    moon(c, g.center(), g.radius() * 0.55, 1.0);
    None
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let s = Settings {
        grown: [Var::new(true), Var::new(false), Var::new(true)],
        leaves: Var::new(5.0),
        shape: Var::new(0.85),
        size: Var::new(1.0),
        night: Var::new(false),
        moon: Var::new(0.5),
        wind: Var::new(0.25),
        rain: Var::new(2.0),
        planting: Var::new(1.0),
    };

    // Say what the keys mean; the board draws them.
    let mut board = Keyboard::ansi("Patch keys");
    for (i, (name, colour)) in CULTIVARS.into_iter().enumerate() {
        let key = char::from(b'1' + i as u8);
        board = board.toggle(key, name, s.grown[i].clone()).glyph(move |c: &mut dyn Canvas, g: &GlyphCtx<'_>, on: f32| {
            let mut col = colour;
            col[3] = if on > 0.5 { 1.0 } else { 0.3 }; // off: a ghost of itself
            pumpkin(c, g.center(), g.radius() * 0.62, 0.85, col, None);
            None
        });
    }
    let board = board
        .knob('Q', "Leaves", s.leaves.clone())
        .top("More leaves", 12.0)
        .bottom("Fewer leaves", 0.0)
        .home(5.0)
        .steps(12)
        .glyph(|c: &mut dyn Canvas, g: &GlyphCtx<'_>, n: f32| {
            let n = n.round() as u32;
            for l in 0..n {
                let a = l as f32 / n.max(1) as f32 * std::f32::consts::TAU;
                c.fill_circle(Vec2::new(g.center().x + a.cos() * g.radius() * 0.55, g.center().y + a.sin() * g.radius() * 0.55), g.radius() * 0.2, VINE);
            }
            None
        })
        .knob('W', "Shape", s.shape.clone())
        .top("Tall", 1.5)
        .bottom("Squat", 0.55)
        .home(0.85)
        .steps(8)
        .glyph(|c: &mut dyn Canvas, g: &GlyphCtx<'_>, shape: f32| {
            let r = g.radius() * 0.62 / shape.max(1.0); // tall ones narrower, so they fit the key
            pumpkin(c, g.center(), r, shape, CULTIVARS[0].1, None);
            None
        })
        .knob('E', "Size", s.size.clone())
        .top("Bigger", 1.5)
        .bottom("Smaller", 0.5)
        .home(1.0)
        .glyph(|c: &mut dyn Canvas, g: &GlyphCtx<'_>, size: f32| {
            pumpkin(c, g.center(), g.radius() * 0.5 * size, 0.85, CULTIVARS[0].1, None);
            None
        })
        .toggle('N', "Night", s.night.clone())
        .glyph(|c: &mut dyn Canvas, g: &GlyphCtx<'_>, on: f32| {
            // A jack-o'-lantern: lit at night, its candle flickering (still with Reduce motion: the clock stops).
            let flicker = 0.6 + 0.25 * (g.t * 11.0).sin() + 0.15 * (g.t * 23.0).sin();
            pumpkin(c, g.center(), g.radius() * 0.62, 0.85, CULTIVARS[0].1, (on > 0.5).then_some(flicker));
            (on > 0.5).then_some(1.0 / 30.0)
        })
        .cycle('M', "Moon", s.moon.clone(), &[0.0, 0.5, 1.0])
        .glyphs([new_moon, half_moon, full_moon])
        .cycle('G', "Wind", s.wind.clone(), &[0.0, 0.25, 0.5, 0.75, 1.0])
        .glyph(|c: &mut dyn Canvas, g: &GlyphCtx<'_>, wind: f32| {
            // Streaks: more and longer as the wind rises.
            let n = 1 + (wind * 4.0).round() as usize;
            for i in 0..n {
                let y = g.center().y - g.radius() * 0.5 + g.radius() * i as f32 / n.max(1) as f32;
                let len = g.radius() * (0.4 + wind);
                c.stroke_line(Vec2::new(g.center().x - len * 0.5, y), Vec2::new(g.center().x + len * 0.5, y), 1.6, g.theme.ink);
            }
            None
        })
        .pair('H', 'J', "Rain", s.rain.clone())
        .left("Dry", 0.0)
        .right("Downpour", 10.0)
        .home(2.0)
        .glyph(|c: &mut dyn Canvas, g: &GlyphCtx<'_>, rain: f32| {
            // A cloud with as many drops as the rain at this end.
            let cloud = [0.80, 0.84, 0.90, 1.0];
            let (x, y, r) = (g.center().x, g.center().y - g.radius() * 0.25, g.radius());
            c.fill_circle(Vec2::new(x - r * 0.25, y), r * 0.3, cloud);
            c.fill_circle(Vec2::new(x + r * 0.2, y - r * 0.08), r * 0.36, cloud);
            for i in 0..(rain * 0.6).round() as usize {
                let dx = (i as f32 - 2.5) * r * 0.2;
                c.stroke_line(Vec2::new(x + dx, y + r * 0.35), Vec2::new(x + dx - r * 0.06, y + r * 0.6), 1.5, [0.6, 0.75, 0.95, 1.0]);
            }
            None
        })
        .standard_exits()
        .opens_with('`');
    let keys = board.handle();

    let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
    let patch = desk.add(Patch(s.clone()));
    let open = Button::new("Keys");
    let pressed = open.var();
    desk.add(open);
    desk.set_keyboard(board);
    desk.say(patch, "Press ` (left of 1) for the keys.");

    DesktopApp::new("PaperPulp — Glyph keys", desk)
        .with_size(900.0, 560.0)
        .on_frame(move |desk, _dt| {
            if pressed.take_pressed() {
                desk.open_keyboard();
            }
            while let Some(msg) = keys.take() {
                if msg == KeyboardMsg::Fresh {
                    s.planting.set(s.planting.get() + 1.0); // replant
                }
            }
        })
        .run()?;
    Ok(())
}
