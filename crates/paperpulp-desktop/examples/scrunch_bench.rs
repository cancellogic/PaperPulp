// Release builds on Windows are windowed apps: no black console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Interactive PaperPulp showcase:
//! - Automatic `LayoutStyle::Stack` (with live `Stack` / `Bookends` / `Shelf` switching):
//!   compact controls (`Guided Tour`, `Spokes`, `Action`, `Signal`, `Reset`) auto-stack into a crisp
//!   vertical column beside full-height studio cards (`N-Gon`, `Tee Palette`, `Tartan Note`)
//! - Tree-structured **Radial Spoke Wheel** (`RadialTrigger` / `RadialNode`): click `Spokes` to bloom
//!   close-by vector glyphs (`Weave` -> 7 tartans, `Shape` -> presets, `Layout` -> Stack/Bookends/Shelf,
//!   `Loom`, `Zoom +`, `Reset`) with click-or-drag selection and center-hub back navigation
//! - Built-in 1/3 Hz breathing Pocket tabs (`+` when closed, `×` when open)
//! - Unified **N-Gon Studio**, live-tartan **Tee Palette**, and square-ruled wrapped **Tartan Note**
//! - **Help** runs a seven-lesson PaperPulp training: each lesson shows one line of code in a bubble, runs it on the
//!   desk in front of you, then *asks* whether to go on. The lessons (`Training`, at the bottom of this file) are
//!   plain Rust you can copy.

use std::time::Instant;

use paperpulp_core::{
    PieceId,
    glyph, Accordion, Answer, Bubble, Button, CycleButton, Desk, Edge, LayoutStyle, PlaidLoom, Pocket,
    PolygonGlyph, Popup, RadialNode, RadialTrigger, TShirtPalette, TextInput, Var,
};
use paperpulp_desktop::DesktopApp;

fn build_zoom_spokes() -> Vec<RadialNode> {
    vec![
        RadialNode::leaf("Increase Font Size\n(Ctrl+)", "zoom_in")
            .with_glyph(glyph::zoom)
            .with_glyph_state(0) // magnifying glass with `+`
            .with_color([0.45, 0.80, 0.60]),
        RadialNode::leaf("Decrease Font Size\n(Ctrl-)", "zoom_out")
            .with_glyph(glyph::zoom)
            .with_glyph_state(1) // magnifying glass with `-`
            .with_color([0.85, 0.58, 0.36]),
    ]
}

fn build_spoke_tree() -> Vec<RadialNode> {
    vec![
        RadialNode::branch(
            "Weave",
            vec![
                RadialNode::leaf("Royal", "weave:0").with_glyph(glyph::folded_map).with_color([0.85, 0.42, 0.16]),
                RadialNode::leaf("Watch", "weave:1").with_glyph(glyph::folded_map).with_color([0.22, 0.62, 0.70]),
                RadialNode::leaf("Holly", "weave:2").with_glyph(glyph::folded_map).with_color([0.22, 0.68, 0.38]),
                RadialNode::leaf("Candy", "weave:3").with_glyph(glyph::folded_map).with_color([0.92, 0.44, 0.62]),
                RadialNode::leaf("Pane", "weave:4").with_glyph(glyph::graph).with_color([0.78, 0.64, 0.36]),
                RadialNode::leaf("Gingham", "weave:5").with_glyph(glyph::calendar).with_color([0.55, 0.64, 0.88]),
                RadialNode::leaf("Solid", "weave:6").with_glyph(glyph::paint_brush).with_color([0.92, 0.88, 0.76]),
            ],
        )
        .with_glyph(glyph::folded_map)
        .with_color([0.85, 0.42, 0.16]),
        RadialNode::branch(
            "Shape",
            vec![
                RadialNode::leaf("Tri", "shape:tri").with_glyph(glyph::play),
                RadialNode::leaf("Hex", "shape:hex").with_glyph(glyph::star),
                RadialNode::leaf("Oct", "shape:oct").with_glyph(glyph::gear),
                RadialNode::leaf("Round", "shape:round").with_glyph(glyph::bulb),
            ],
        )
        .with_glyph(glyph::star)
        .with_color([0.98, 0.62, 0.18]),
        RadialNode::branch(
            "Layout",
            vec![
                RadialNode::leaf("Stack", "layout:stack").with_glyph(glyph::open),
                RadialNode::leaf("Bookends", "layout:bookends").with_glyph(glyph::pinch),
                RadialNode::leaf("Shelf", "layout:shelf").with_glyph(glyph::calendar),
            ],
        )
        .with_glyph(glyph::open)
        .with_color([0.22, 0.62, 0.70]),
        RadialNode::leaf("Loom", "toggle_loom")
            .with_glyph(glyph::paint_brush)
            .with_color([0.78, 0.64, 0.36]),
        RadialNode::branch("Zoom", build_zoom_spokes())
        .with_glyph(glyph::zoom)
        .with_glyph_state(0)
        .with_color([0.55, 0.78, 0.66]),
        RadialNode::leaf("Reset", "reset")
            .with_glyph(glyph::undo)
            .with_color([0.88, 0.46, 0.42]),
    ]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Declarative automatic layout: compact controls auto-stack into a tidy vertical column!
    let mut desk = Desk::new().with_layout(LayoutStyle::Stack);

    let body_color = Var::new([0.85, 0.42, 0.16]);
    let collar_color = Var::new([0.92, 0.88, 0.76]);
    let stripe_color = Var::new([0.22, 0.62, 0.70]);

    // Stacked control column: Guided Tour, Radial Spokes, Action, Signal, Reset
    let tour = desk.add_bound(
        CycleButton::new("Guided Tour", ["Off", "Look", "Paint", "Zoom"])
            .with_glyph(glyph::compass)
            .with_color(body_color.clone()),
    );
    let radial_choice = desk.add_radial(
        RadialTrigger::new("Spokes", build_spoke_tree())
            .with_glyph(glyph::star)
            .with_color(body_color.clone()),
    );
    let tool_action = desk.add_bound(
        CycleButton::new("Action", ["Cut", "Graph", "Compute"])
            .with_glyphs([glyph::cut, glyph::graph, glyph::compute])
            .with_color(body_color.clone()),
    );
    let signal = desk.add_bound(
        CycleButton::new("Signal", ["Red", "Yellow", "Green"])
            .with_glyph(glyph::traffic_light),
    );
    let signal_id = desk.last_added(); // add_bound returned the value; this is the piece, for talking
    let reset = desk.add_button(
        Button::action("Reset")
            .with_glyph(glyph::undo)
            .with_color(body_color.clone()),
    );
    let reset_id = desk.last_added();
    let help = desk.add_button(Button::action("Help").with_glyph(glyph::bulb).with_color(body_color.clone()));
    let help_id = desk.last_added();

    // Unified N-Gon Studio: Polygon + horizontal Sides slider + vertical Roundness slider
    let sides = Var::new(0.34); // 6-gon
    let roundness = Var::new(0.35);
    let ngon_id = desk.add(
        PolygonGlyph::new("N-Gon", sides.clone(), body_color.clone())
            .with_roundness(roundness.clone()),
    );

    // T-Shirt frame with live "edit_me", subtle-plaid "edit on enter", clickable swatches & Loom fold-out
    let shirt = TShirtPalette::new(
        "Tee Palette",
        body_color.clone(),
        collar_color.clone(),
        stripe_color.clone(),
    );
    let active_part = shirt.active_part_var();
    let loom_sett = shirt.sett_var();
    let loom_angle = shirt.angle_var();
    let open_loom = shirt.open_loom_var();
    let chest_text = shirt.chest_text_var();
    let tee_id = desk.add(shirt);

    // Wrapped, square-ruled Tartan Note on the right
    let note_input = desk.add_text(
        TextInput::tartan_note("Tartan Note", "Type a wrapped note & press Enter...")
            .with_color(body_color.clone()),
    );
    let note_id = desk.last_added();

    // Fold-out Plaid Loom pocket on the right edge (tab gently breathes at ~1/3 Hz in both + and × states!)
    let mut pocket = Pocket::new("Plaid Loom", Edge::Right, 280.0);
    pocket.contents.add(
        PlaidLoom::new(
            "Plaid Loom",
            body_color.clone(),
            collar_color,
            stripe_color,
            active_part,
        )
        .with_sett(loom_sett.clone())
        .with_angle(loom_angle.clone()),
    );

    let mut pocket_row = Accordion::horizontal("Tools");
    let layout_mode = pocket_row.add_bound(
        CycleButton::new("Layout", ["Stack", "Bookends", "Shelf"])
            .with_glyph(glyph::open)
            .with_color(body_color.clone()),
    );
    let _gallery = pocket_row.add_bound(
        CycleButton::new(
            "Stock Glyphs",
            glyph::ALL.iter().map(|(name, _)| *name),
        )
        .with_initial(glyph::ALL.len() - 1)
        .with_glyphs(glyph::ALL.iter().map(|(_, f)| *f)),
    );
    pocket.contents.add(pocket_row);
    let loom_pocket_idx = desk.add_pocket(pocket);

    desk.popup(Popup::text(
        "New here? Press Help for a short PaperPulp lesson. Or click Spokes, drag the N-Gon sliders, open the + Pocket.",
    ));

    let cast = Cast { help: help_id, tee: tee_id, ngon: ngon_id, signal: signal_id, note: note_id, reset: reset_id };
    let mut training = Training::default();
    let lesson_color = body_color.clone();

    let mut last_tour = 0usize;
    let mut last_layout = 0usize;
    DesktopApp::new("PaperPulp — Scrunch Bench", desk)
        .with_size(1340.0, 490.0)
        .on_frame(move |desk, _dt| {
            let mut do_reset = reset.take_pressed();
            if help.take_pressed() {
                training.start(desk, &cast);
            }
            training.tick(desk, &cast, &lesson_color, do_reset);

            if let Some(cmd) = radial_choice.take() {
                if let Some(idx_str) = cmd.strip_prefix("weave:") {
                    if let Ok(idx) = idx_str.parse::<usize>() {
                        loom_sett.set(idx);
                        desk.popup(Popup::text(format!("Radial spoke -> Weave #{idx}")));
                    }
                } else {
                    match cmd.as_str() {
                        "shape:tri" => { sides.set(0.0); roundness.set(0.15); }
                        "shape:hex" => { sides.set(0.34); roundness.set(0.35); }
                        "shape:oct" => { sides.set(0.58); roundness.set(0.25); }
                        "shape:round" => { sides.set(0.85); roundness.set(0.92); }
                        "layout:stack" => {
                            layout_mode.set(0);
                            desk.set_layout(LayoutStyle::Stack);
                            last_layout = 0;
                        }
                        "layout:bookends" => {
                            layout_mode.set(1);
                            desk.set_layout(LayoutStyle::Bookends);
                            last_layout = 1;
                        }
                        "layout:shelf" => {
                            layout_mode.set(2);
                            desk.set_layout(LayoutStyle::Shelf);
                            last_layout = 2;
                        }
                        "toggle_loom" => {
                            if let Some(p) = desk.pocket_mut(loom_pocket_idx) {
                                p.toggle();
                            }
                        }
                        "zoom_in" => {
                            desk.zoom_text(0.15);
                            let pct = (desk.theme.text_scale * 100.0).round() as i32;
                            desk.popup(Popup::text(format!("Font size increased to {pct}% (Ctrl+ / Ctrl- / Ctrl+0)")));
                        }
                        "zoom_out" => {
                            desk.zoom_text(-0.15);
                            let pct = (desk.theme.text_scale * 100.0).round() as i32;
                            desk.popup(Popup::text(format!("Font size decreased to {pct}% (Ctrl+ / Ctrl- / Ctrl+0)")));
                        }
                        "reset" => {
                            do_reset = true;
                        }
                        _ => {}
                    }
                }
            }

            if open_loom.take_pressed() {
                if let Some(p) = desk.pocket_mut(loom_pocket_idx) {
                    p.toggle();
                }
            }
            let cur_layout = layout_mode.get();
            if cur_layout != last_layout {
                last_layout = cur_layout;
                let style = match cur_layout {
                    0 => LayoutStyle::Stack,
                    1 => LayoutStyle::Bookends,
                    _ => LayoutStyle::Shelf,
                };
                desk.set_layout(style);
                desk.popup(Popup::text(format!("LayoutStyle::{style:?}")));
            }
            if do_reset {
                sides.set(0.34);
                roundness.set(0.35);
                body_color.set([0.85, 0.42, 0.16]);
                tour.set(0);
                signal.set(0);
                tool_action.set(0);
                chest_text.set("edit_me");
                loom_sett.set(0);
                loom_angle.set(0.34);
                layout_mode.set(0);
                desk.set_layout(LayoutStyle::Stack);
                desk.reset_text_scale();
                last_layout = 0;
                desk.popup(Popup::text("Reset to defaults!"));
            }
            let cur_tour = tour.get();
            if cur_tour != last_tour {
                last_tour = cur_tour;
                let note = match cur_tour {
                    1 => "Tour 1/3 — Spokes: click Spokes to walk the radial tree right beside your cursor.",
                    2 => "Tour 2/3 — Paint: click any T-shirt colour circle or the breathing + Pocket for Plaid Loom.",
                    3 => {
                        let anchor = desk
                            .main
                            .placements()
                            .first()
                            .map(|p| paperpulp_core::Vec2::new(p.rect.right() + 70.0, p.rect.center().y + 40.0))
                            .unwrap_or(paperpulp_core::Vec2::new(220.0, 140.0));
                        desk.open_radial_with("Zoom", anchor, build_zoom_spokes(), radial_choice.clone());
                        "Tour 3/3 — Zoom: pick Increase/Decrease Font Size from the spokes (or press Ctrl+ / Ctrl- / Ctrl+0)."
                    }
                    _ => "Guided Tour finished — click again anytime to replay.",
                };
                desk.popup(Popup::text(note));
            }
            if let Some(submitted) = note_input.take_submitted() {
                if !submitted.trim().is_empty() {
                    desk.popup(Popup::text(format!("Note: {submitted}")));
                }
            }
        })
        .run()?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The training: seven lessons, each one line of real code shown by the teacher (the Help button), then run.
// ---------------------------------------------------------------------------------------------------------------

/// Pieces the lessons talk through.
struct Cast {
    help: PieceId,
    tee: PieceId,
    ngon: PieceId,
    signal: PieceId,
    note: PieceId,
    reset: PieceId,
}

/// Each lesson's board: prose, then code lines (a line wrapped in backticks is drawn as code).
const LESSONS: [&str; 7] = [
    "1/7  say: a piece speaks.\n`desk.say(tee, \"Nice shirt!\");`",
    "2/7  think: musings get a cloud.\n`desk.think(ngon, \"Am I a hexagon?\");`",
    "3/7  ask: a star, a menu, never a default.\n`let q = desk.ask(signal, \"Go?\",`\n`    &[(\"Yes\", \"y\"), (\"No\", \"n\")]);`",
    "4/7  how long a bubble lives:\n`desk.say(note, \"Gone in 3...\")`\n`    .for_secs(3.0); // or .until_clicked()`",
    "5/7  a Var is one shared value. Everything wearing body changes:\n`body.set(TEAL);`",
    "6/7  a button: add it, then poll it.\n`let reset = desk.add_button(`\n`    Button::action(\"Reset\"));`\n`if reset.take_pressed() { ... }`",
    "7/7  a notice across the top:\n`desk.popup(Popup::text(\"Hello!\"));`",
];

const TEAL: [f32; 3] = [0.16, 0.58, 0.60];

/// Where a lesson is.
enum Step {
    Idle,
    /// The code is up; it runs after a beat so you read it first.
    Showing { lesson: usize, since: Instant },
    /// It ran; some lessons wait for you (answer the ask, press Reset). `nudged`: one hint if you seem stuck.
    Running { lesson: usize, since: Instant, demo: Option<Bubble>, nudged: bool },
    /// "Next?" is on the teacher's star.
    Asking { lesson: usize, q: Bubble },
}

struct Training {
    step: Step,
    /// The teacher's bubbles for the current lesson, dismissed when it moves on.
    board: Vec<Bubble>,
}

impl Default for Training {
    fn default() -> Self {
        Self { step: Step::Idle, board: Vec::new() }
    }
}

impl Training {
    fn start(&mut self, desk: &mut Desk, who: &Cast) {
        self.show(desk, who, 0);
    }

    fn show(&mut self, desk: &mut Desk, who: &Cast, lesson: usize) {
        self.wipe();
        self.board.push(desk.say(who.help, LESSONS[lesson]).until_clicked());
        self.step = Step::Showing { lesson, since: Instant::now() };
    }

    fn wipe(&mut self) {
        for b in self.board.drain(..) {
            b.dismiss();
        }
    }

    fn tick(&mut self, desk: &mut Desk, who: &Cast, body: &Var<[f32; 3]>, reset_pressed: bool) {
        let secs = |t: &Instant| t.elapsed().as_secs_f32();
        match &mut self.step {
            Step::Idle => {}
            Step::Showing { lesson, since } if secs(since) > 1.5 => {
                let lesson = *lesson;
                // Run exactly what the bubble shows.
                let demo = match lesson {
                    0 => Some(desk.say(who.tee, "Nice shirt!").for_secs(6.0)),
                    1 => Some(desk.think(who.ngon, "Am I a hexagon?").for_secs(6.0)),
                    2 => Some(desk.ask(who.signal, "Go?", &[("Yes", "y"), ("No", "n")])),
                    3 => Some(desk.say(who.note, "Gone in 3...").for_secs(3.0)),
                    4 => {
                        body.set(TEAL);
                        None
                    }
                    5 => None, // the Reset button already exists; now we wait for it
                    _ => {
                        desk.popup(Popup::text("Hello! (from lesson 7: desk.popup)"));
                        None
                    }
                };
                if let Some(d) = &demo {
                    self.board.push(d.clone()); // so a restart clears a pending demo question too
                }
                self.step = Step::Running { lesson, since: Instant::now(), demo, nudged: false };
            }
            Step::Showing { .. } => {}
            Step::Running { lesson, since, demo, nudged } => {
                let lesson = *lesson;
                let done = match lesson {
                    2 => match demo.as_ref().and_then(|q| q.answer()) {
                        Some(Answer::Choice(id)) => {
                            desk.say(who.signal, format!("q.answer() is Choice(\"{id}\")")).for_secs(6.0);
                            true
                        }
                        Some(_) => true,
                        None => {
                            if !*nudged && secs(since) > 8.0 {
                                *nudged = true;
                                self.board.push(desk.think(who.help, "Click Signal's bubble, then pick from its star menu.").for_secs(8.0));
                            }
                            false
                        }
                    },
                    5 => {
                        if reset_pressed {
                            desk.say(who.reset, "Pressed! (and Reset put the colour back, too)").for_secs(5.0);
                            true
                        } else {
                            if !*nudged && secs(since) > 6.0 {
                                *nudged = true;
                                self.board.push(desk.think(who.help, "Go on, press Reset.").for_secs(8.0));
                            }
                            false
                        }
                    }
                    4 => secs(since) > 2.5,
                    3 => secs(since) > 3.5,
                    _ => secs(since) > 2.0,
                };
                if done {
                    let last = lesson + 1 == LESSONS.len();
                    let q = if last {
                        desk.ask(who.help, "That's the core. Again?", &[("From the top", "top"), ("Done", "done")])
                    } else {
                        desk.ask(who.help, "Next?", &[("Next", "next"), ("Again", "again"), ("Stop", "stop")])
                    };
                    self.board.push(q.clone());
                    self.step = Step::Asking { lesson, q };
                }
            }
            Step::Asking { lesson, q } => {
                let lesson = *lesson;
                match q.answer() {
                    Some(Answer::Choice(id)) => match id.as_str() {
                        "next" => self.show(desk, who, lesson + 1),
                        "again" => self.show(desk, who, lesson),
                        "top" => self.show(desk, who, 0),
                        _ => {
                            self.wipe();
                            desk.think(who.help, "This whole lesson is plain Rust at the bottom of scrunch_bench.rs.")
                                .for_secs(8.0);
                            self.step = Step::Idle;
                        }
                    },
                    Some(_) => {
                        self.wipe();
                        self.step = Step::Idle;
                    }
                    None => {}
                }
            }
        }
    }
}
