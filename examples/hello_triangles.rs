// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Hello, PaperPulp (`cargo run --example hello_triangles`).
//!
//! Two plaid triangles, Tri and Angle, share one card and talk. The whole recipe: make a piece (five methods), put it
//! on a desk, make it talk, and read the answer when it asks.

use paperpulp_core::{
    Answer, Canvas, Desk, Event, Fold, Piece, Plaid, Rect, Sett, Spot, Theme, Touch, Vec2, Vertex,
};
use paperpulp_desktop::DesktopApp;

// Where each character stands, as fractions of the card: drawn there, spoken from there. Like a comic panel,
// characters stand low and the sky is left for balloons.
const TRI: Spot = Spot::from_fractions(0.08, 0.46, 0.32, 0.46);
const ANGLE: Spot = Spot::from_fractions(0.60, 0.46, 0.32, 0.46);

// Colours are linear light, so a deep blue is numerically small.
const YELLOW: [f32; 3] = [0.98, 0.70, 0.04];
const BLUE: [f32; 3] = [0.02, 0.10, 0.52];

struct Pennants;

impl Piece for Pennants {
    fn title(&self) -> &str {
        "Tri & Angle"
    }
    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(420.0, 300.0),
            Fold::Compact => Vec2::new(240.0, 150.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }
    fn input(&mut self, _ev: &Event, _rect: Rect, _fold: Fold) -> Touch {
        Touch::NONE // they only talk
    }
    fn step(&mut self, _dt: f32) {}
    fn draw(&self, c: &mut dyn Canvas, rect: Rect, _fold: Fold, theme: &Theme) {
        c.fill_rounded_rect(rect, theme.radius, theme.sheet);
        // Siblings, not twins: a yellow Royal tartan pointing right, a blue gingham pointing left.
        pennant(c, TRI.within(rect), true, Plaid::from_palette(Sett::Royal, YELLOW, BLUE, BLUE));
        pennant(c, ANGLE.within(rect), false, Plaid::from_palette(Sett::Gingham, BLUE, YELLOW, YELLOW));
    }
}

/// A triangle with its flat side on one edge of `area` and its point at the other, filled, then woven.
fn pennant(c: &mut dyn Canvas, area: Rect, points_right: bool, cloth: Plaid) {
    let (flat, tip) = if points_right { (area.x, area.right()) } else { (area.right(), area.x) };
    let corners = [Vec2::new(flat, area.y), Vec2::new(tip, area.center().y), Vec2::new(flat, area.bottom())];
    let base = [cloth.base[0], cloth.base[1], cloth.base[2], 1.0];
    let verts: Vec<Vertex> = corners.iter().map(|p| Vertex { pos: [p.x, p.y], color: base }).collect();
    c.push_raw_triangles(&verts, &[0, 1, 2]);
    cloth.draw_in_convex_polygons(c, &[&corners], area.center());
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut desk = Desk::new();
    let card = desk.add(Pennants);

    desk.say((card, TRI), "Hi! I'm Tri.");
    desk.think((card, ANGLE), "...and I'm Angle. Together we're a pun.");
    let mut question = Some(desk.ask((card, TRI), "Want to see how we talk?", &[("Yes", "yes"), ("No", "no")]));

    DesktopApp::new("Hello, PaperPulp", desk)
        .with_size(640.0, 420.0)
        .on_frame(move |desk, _dt| {
            // The answer arrives on the handle when someone picks one. Nothing is answered for them.
            if let Some(Answer::Choice(id)) = question.as_ref().and_then(|q| q.answer()) {
                if id == "yes" {
                    desk.say((card, TRI), "Like this:\n`desk.say((card, TRI), \"Hi!\");`").for_secs(10.0);
                    desk.think((card, ANGLE), "And me:\n`desk.think((card, ANGLE), \"Hmm.\");`").for_secs(10.0);
                } else {
                    desk.think((card, ANGLE), "Shy. I like that.");
                }
                question = None;
            }
        })
        .run()?;
    Ok(())
}
