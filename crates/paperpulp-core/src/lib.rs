//! `paperpulp-core` — tactile, paper-folding vector UI primitives for Rust.

pub mod access;
pub mod canvas;
pub mod clipboard;
pub mod describe;
pub mod desk;
pub mod drag;
pub mod geom;
pub mod glyph;
pub mod motion;
pub mod oklch;
pub mod pages;
pub mod piece;
pub mod plaid;
pub mod prefs;
pub mod user_prefs;
pub mod prelude;
pub mod radial;
pub mod save_sheet;
pub mod seeds;
pub mod speech;
pub mod stained_glass;
pub mod bubble;
pub mod wake;
pub mod testkit;
pub mod text;
pub mod text_size;
pub mod var;
pub mod widgets;

pub use canvas::{capture, Canvas, DrawBatch, DrawList, Mark, MeshCanvas, Snapshot, Vertex};
pub use prefs::BookmarkStore;
pub use desk::{Accordion, Desk, Edge, LayoutStyle, Placement, Pocket};
pub use bubble::{Answer, Bubble, BubbleKind, DialogueEntry, DialogueLog, Voice};
pub use desk::{PieceHandle, PieceId, PocketId, Speaker, Spot};
pub use wake::Waker;
pub use drag::{lean, DragActive, DragDrop, DropOutcome, Flight, SnapBack};
pub use geom::{nearest, Rect, Vec2};
pub use glyph::{GlyphCtx, GlyphFn};
pub use motion::{Detent, Impulse, Spring};
pub use oklch::Lch;
pub use piece::{BoundPiece, Event, Fold, Key, KeyPos, Piece, PulpHost, Theme, Touch};
pub use pages::{Binding, ReadingDirection};
pub use plaid::{Plaid, Sett};
pub use radial::{RadialAction, RadialNode, RadialRequest, RadialTrigger, RadialVar, RadialWheel};
pub use var::{ListVar, PulseVar, TextVar, Var};
pub use seeds::{ParamSpec, Scale, Store, Val, VarSeeds};
pub use text::{Align, FontRole, TextEngine};
pub use widgets::{
    tether, Book, Shelf, Button, ChartVar, InTray, ColorWheel, CycleButton, Dial, DialGauge, GaugeState, GaugeWatch, Livery, TrendPer, InputMode,
    InkLife, Keyboard, KeyboardHandle, KeyboardLayout, KeyboardMsg, Label, LedColor, LedLight, LightnessLanes, Loupe, Orientation, Oscilloscope,
    Notebook, PlaidLoom, PrinterHandle, Teleprinter, PlotVar, PolygonGlyph, Popup, PopupHandle, RockerSwitch, RotaryChart, ScopeVar, ScrubNumber,
    BarMeter, CabinProgress, DigitalReadout, DisplayStyle, ProgressForm, GuardSwitch, LockoutSwitch, Slider, SparkVar, Sparkline, Stage, Prop, PropCtx, Look, WaferSwitch, TShirtPalette, TextInput, ToggleSwitch, WatchFace, WhatButton, XyPlotter,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_atkinson_fonts_measure_and_tessellate() {
        let mut eng = TextEngine::new();
        let ui_size = eng.measure(FontRole::Ui, "Welcome to PaperPulp", 16.0);
        let mono_size = eng.measure(FontRole::Mono, "440.0 Hz", 16.0);
        assert!(ui_size.x > 60.0 && ui_size.y > 10.0, "{ui_size:?}");
        assert!(mono_size.x > 40.0 && mono_size.y > 10.0, "{mono_size:?}");
        assert!(eng.cached_glyph_count() >= 15);
    }

    #[test]
    fn desk_survives_extreme_scrunches_without_overlap() {
        let mut desk = Desk::new();
        desk.add(Dial::new("Speed", 8, 3));
        desk.add(Slider::new("Glow", 0.62));
        desk.add(ColorWheel::new("Tint", [0.82, 0.36, 0.14]));
        desk.add(LightnessLanes::new("Shade", &[[0.82, 0.36, 0.14], [0.20, 0.58, 0.72]]));
        desk.add(
            Keyboard::grid("Deck", 2)
                .toggle('G', "Grid", Var::new(true))
                .toggle('S', "Snap", Var::new(false))
                .cap('W', "Save", "save")
                .cap('R', "Random", "rand"),
        );
        desk.add(Button::new("Reset"));

        let mut pocket = Pocket::new("Tools", Edge::Right, 180.0);
        pocket.contents.add(Slider::new("Warmth", 0.4));
        pocket.contents.add(Dial::new("Steps", 5, 2));
        desk.add_pocket(pocket);

        desk.popup(Popup::text("Welcome to PaperPulp — click OK to close this message!"));

        testkit::assert_scrunch_safe(&mut desk);
        desk.pockets[0].toggle();
        let _ = desk.frame(Vec2::new(800.0, 500.0), 1.0 / 60.0, &[Event::Key(Key::Escape)]);
        assert!(desk.popups.is_empty(), "Escape must dismiss popup on the exact next frame");
        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn a_keyboard_responds_same_frame_to_its_keys_and_the_pointer_once_engaged() {
        let on = Var::new(false);
        let mut pad = Keyboard::grid("Keys", 2).toggle('A', "A light", on.clone()).cap('B', "Bee", "b");
        let out = pad.handle();
        let rect = Rect::new(0.0, 0.0, 200.0, 120.0);
        let ignored = pad.input(&Event::KeyAt { pos: KeyPos::of('a'), shift: false }, rect, Fold::Open);
        assert!(!ignored.consumed && !on.get(), "not engaged: real keys aren't the board's");
        let _ = pad.input(&Event::PointerDown(Vec2::new(5.0, 5.0)), rect, Fold::Open); // engages (misses the caps)
        let t = pad.input(&Event::KeyAt { pos: KeyPos::of('a'), shift: false }, rect, Fold::Open);
        assert!(t.changed && on.get());
        let _ = pad.input(&Event::KeyAt { pos: KeyPos::of('b'), shift: false }, rect, Fold::Open);
        assert_eq!(out.take(), Some(KeyboardMsg::Command("b".into())));
    }

    #[test]
    fn loupe_clips_and_magnifies_drawlist_cleanly() {
        let mut desk = Desk::new();
        desk.add(ColorWheel::new("Tint", [0.22, 0.65, 0.48]));
        let src = desk.frame(Vec2::new(400.0, 300.0), 1.0 / 60.0, &[]);

        let mut text = TextEngine::new();
        let mut canvas = MeshCanvas::new(Vec2::new(400.0, 300.0), &mut text);
        let loupe = Loupe::new(Vec2::new(200.0, 160.0), Vec2::new(310.0, 90.0), 2.5, 48.0);
        loupe.draw(&mut canvas, &src, &Theme::default(), true, true);
        let out = canvas.finish();
        assert!(out.vertices.len() > 50 && out.indices.len() > 50);
        for v in &out.vertices {
            assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
        }
    }

    #[test]
    fn headless_cpu_raster_produces_non_blank_frame() {
        let mut desk = Desk::new();
        desk.add(Dial::new("Speed", 8, 5));
        desk.add(Slider::new("Glow", 0.75));
        desk.add(ColorWheel::new("Tint", [0.22, 0.65, 0.48]));
        desk.add(LightnessLanes::new("Shade", &[[0.22, 0.65, 0.48]]));
        desk.popup(Popup::text("Welcome to PaperPulp!"));

        let list = desk.frame(Vec2::new(640.0, 320.0), 1.0 / 60.0, &[]);
        assert!(!list.vertices.is_empty() && !list.indices.is_empty());

        let fb = testkit::Framebuffer::rasterize(&list, 640, 320);
        let distinct_colors: std::collections::HashSet<[u8; 3]> = fb
            .pixels
            .chunks_exact(4)
            .map(|px| [px[0], px[1], px[2]])
            .collect();
        assert!(distinct_colors.len() > 25);
    }

    #[test]
    fn ctrl_zoom_scales_text_immediately_and_stays_scrunch_safe() {
        let mut desk = Desk::new();
        desk.add(Dial::new("Speed", 8, 4));
        desk.add(Slider::new("Glow", 0.5));
        desk.popup(Popup::text("Readable at 200%!"));

        assert!((desk.theme.text_scale - 1.0).abs() < 1e-6);
        let _ = desk.frame(Vec2::new(800.0, 480.0), 1.0 / 60.0, &[Event::Key(Key::ZoomIn), Event::Key(Key::ZoomIn)]);
        assert!(desk.theme.text_scale > 1.25);
        testkit::assert_scrunch_safe(&mut desk);

        let _ = desk.frame(Vec2::new(800.0, 480.0), 1.0 / 60.0, &[Event::Key(Key::ZoomReset)]);
        assert!((desk.theme.text_scale - 1.0).abs() < 1e-6);

        for _ in 0..20 {
            desk.zoom_text(0.5);
        }
        assert!(desk.theme.text_scale <= 2.5);
        for _ in 0..20 {
            desk.zoom_text(-0.5);
        }
        assert!(desk.theme.text_scale >= crate::text_size::SCALE_MIN);
        assert!((desk.theme.text_scale - 0.5).abs() < 1e-6, "Cmd- reaches a 6 px body for small screens");
    }

    #[test]
    fn bound_vars_link_slider_polygon_and_tshirt_palette_live() {
        let mut desk = Desk::new();
        let sides = desk.add_bound(Slider::new("Sides", 0.34)); // -> 6-gon
        let shirt_body = Var::new([0.85, 0.42, 0.16]);
        let shirt_collar = Var::new([0.92, 0.88, 0.76]);
        let shirt_stripe = Var::new([0.22, 0.62, 0.70]);

        desk.add(PolygonGlyph::new("Polygon", sides.clone(), shirt_body.clone()));
        desk.add(TShirtPalette::new(
            "Tee Studio",
            shirt_body.clone(),
            shirt_collar.clone(),
            shirt_stripe.clone(),
        ));
        desk.add(Label::new("Live Font").with_color(shirt_body.clone()));

        // Mutating the shared Var updates immediately on the next frame and stays overlap-free.
        sides.set(0.8);
        shirt_body.set([0.20, 0.75, 0.45]);
        assert!((sides.get() - 0.8).abs() < 1e-5);
        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn text_input_supports_live_echo_and_enter_submit_modes() {
        let mut desk = Desk::new();
        let live = desk.add_text(TextInput::live("Live Echo", "Type..."));
        let cmd = desk.add_text(TextInput::on_enter("Command", "Hit Enter..."));

        let vp = Vec2::new(800.0, 300.0);
        let _ = desk.frame(vp, 1.0 / 60.0, &[]);
        let rects = desk.main.placements();

        // Click Live Echo box and type "hi" -> live updates immediately, no Enter needed.
        let _ = desk.frame(
            vp,
            1.0 / 60.0,
            &[
                Event::PointerDown(rects[0].rect.center()),
                Event::Key(Key::Char('h')),
                Event::Key(Key::Char('i')),
            ],
        );
        assert_eq!(live.non_empty().as_deref(), Some("hi"));
        assert!(live.is_focused());

        // Click Command box -> Live blurs cleanly; type "go" -> take_submitted() is None until Enter!
        let _ = desk.frame(
            vp,
            1.0 / 60.0,
            &[
                Event::PointerDown(rects[1].rect.center()),
                Event::Key(Key::Char('g')),
                Event::Key(Key::Char('o')),
            ],
        );
        assert!(!live.is_focused() && cmd.is_focused());
        assert_eq!(cmd.take_submitted(), None);

        // Press Enter -> take_submitted() returns Some("go") once, then None next frame!
        let _ = desk.frame(vp, 1.0 / 60.0, &[Event::Key(Key::Enter)]);
        assert_eq!(cmd.take_submitted().as_deref(), Some("go"));
        assert_eq!(cmd.take_submitted(), None);
        assert_eq!(cmd.last_submitted().as_deref(), Some("go"));

        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn all_stock_glyphs_render_cleanly_across_states() {
        assert!(glyph::ALL.len() >= 30, "expected >= 30 stock glyphs, got {}", glyph::ALL.len());
        let theme = Theme::default();
        let mut text = TextEngine::new();
        for &(name, draw_fn) in glyph::ALL {
            for state in 0..3 {
                let mut canvas = MeshCanvas::new(Vec2::new(96.0, 96.0), &mut text);
                let ctx = GlyphCtx {
                    rect: Rect::new(8.0, 8.0, 80.0, 80.0),
                    state,
                    states: 3,
                    smooth: state as f32,
                    t: 1.25,
                    flash: if state == 1 { 0.5 } else { 0.0 },
                    theme: &theme,
                    accent: theme.accent,
                };
                draw_fn(&mut canvas, &ctx);
                let list = canvas.finish();
                assert!(
                    !list.vertices.is_empty() && !list.indices.is_empty(),
                    "glyph `{name}` state {state} emitted no geometry"
                );
                for v in &list.vertices {
                    assert!(
                        v.pos[0].is_finite() && v.pos[1].is_finite(),
                        "glyph `{name}` state {state} emitted non-finite vertex {:?}",
                        v.pos
                    );
                }
            }
        }
    }

    #[test]
    fn button_pulse_and_cycle_button_step_and_sync() {
        let mut desk = Desk::new();
        let go = desk.add_button(Button::action("Undo").with_glyph(glyph::undo));
        let tour = desk.add_bound(
            CycleButton::new("Guided Tour", ["Off", "Look", "Paint"])
                .with_glyph(glyph::compass),
        );
        let light = desk.add_bound(
            CycleButton::new("Signal", ["Red", "Yellow", "Green"])
                .with_glyph(glyph::traffic_light),
        );
        let lamp = desk.add_bound(CycleButton::toggle("Lamp", false).with_glyph(glyph::bulb));

        let vp = Vec2::new(720.0, 260.0);
        let _ = desk.frame(vp, 1.0 / 60.0, &[]);
        let rects = desk.main.placements();

        // Action button fires PulseVar once per click.
        assert!(!go.take_pressed());
        let _ = desk.frame(vp, 1.0 / 60.0, &[Event::PointerDown(rects[0].rect.center())]);
        assert!(go.take_pressed());
        assert!(!go.take_pressed());
        assert_eq!(go.press_count(), 1);

        // CycleButton steps 0 -> 1 -> 2 -> 0 and wraps cleanly.
        assert_eq!(tour.get(), 0);
        for expected in [1usize, 2, 0] {
            let _ = desk.frame(vp, 1.0 / 60.0, &[Event::PointerDown(rects[1].rect.center())]);
            assert_eq!(tour.get(), expected);
        }

        // External Var mutation updates the CycleButton cleanly.
        light.set(2);
        lamp.set(1);
        let _ = desk.frame(vp, 1.0 / 60.0, &[]);
        assert_eq!(light.get(), 2);
        assert_eq!(lamp.get(), 1);

        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn tshirt_live_and_enter_text_plus_plaid_loom_foldout() {
        let mut desk = Desk::new();
        let body = Var::new([0.85, 0.42, 0.16]);
        let collar = Var::new([0.92, 0.88, 0.76]);
        let stripe = Var::new([0.22, 0.62, 0.70]);
        let shirt = TShirtPalette::new("Tee", body.clone(), collar.clone(), stripe.clone());
        let active_part = shirt.active_part_var();
        let open_loom = shirt.open_loom_var();
        let chest = shirt.chest_text_var();
        desk.add(shirt);

        let mut pocket = Pocket::new("Plaid Loom", Edge::Right, 260.0);
        let loom = PlaidLoom::new("Plaid Loom", body, collar, stripe, active_part);
        let sett = loom.sett_var();
        pocket.contents.add(loom);
        desk.add_pocket(pocket);

        let vp = Vec2::new(640.0, 360.0);
        let _ = desk.frame(vp, 1.0 / 60.0, &[]);
        let r = desk.main.placements()[0].rect;

        // 1. Default chest stripe text is "edit_me".
        assert_eq!(chest.get(), "edit_me");

        // 2. Click bottom "edit on enter" bar -> type "Tartan!" -> doesn't change chest until Enter.
        let enter_pt = Vec2::new(r.center().x, r.bottom() - 20.0);
        let mut evs = vec![Event::PointerDown(enter_pt)];
        for ch in "Tartan!".chars() {
            evs.push(Event::Key(Key::Char(ch)));
        }
        let _ = desk.frame(vp, 1.0 / 60.0, &evs);
        assert_eq!(chest.get(), "edit_me");
        let _ = desk.frame(vp, 1.0 / 60.0, &[Event::Key(Key::Enter)]);
        assert_eq!(chest.get(), "Tartan!");

        // 3. Click top-right folded_map fold-out button -> triggers open_loom PulseVar.
        let foldout_pt = Vec2::new(r.right() - 22.0, r.y + 18.0);
        let _ = desk.frame(vp, 1.0 / 60.0, &[Event::PointerDown(foldout_pt)]);
        assert!(open_loom.take_pressed());

        // 4. Open Plaid Loom pocket and verify Sett + scrunch safety.
        desk.pockets[0].toggle();
        let _ = desk.frame(vp, 0.3, &[]);
        assert_eq!(Sett::from_index(sett.get()), Sett::Royal);
        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn sliders_drag_strictly_along_their_drawn_axis_and_polygon_roundness_updates() {
        // 1. Horizontal slider in a TALL card (100x400) MUST still drag horizontally, never vertically!
        let mut h = Slider::horizontal("H", 0.2);
        let tall_rect = Rect::new(0.0, 0.0, 100.0, 400.0);
        let _ = h.input(&Event::PointerDown(Vec2::new(82.0, 380.0)), tall_rect, Fold::Open);
        let after_right = h.var().get();
        assert!(after_right > 0.85, "horizontal drag to right must increase value, got {after_right}");
        // Dragging purely vertically at the same x must NOT change a horizontal slider!
        let _ = h.input(&Event::PointerMove(Vec2::new(82.0, 40.0)), tall_rect, Fold::Open);
        assert!(
            (h.var().get() - after_right).abs() < 1e-4,
            "vertical motion must not move horizontal slider"
        );

        // 2. Vertical slider drags strictly up (increase) / down (decrease)
        let mut v = Slider::vertical("V", 0.2);
        let _ = v.input(&Event::PointerDown(Vec2::new(50.0, 50.0)), tall_rect, Fold::Open);
        let near_top = v.var().get();
        assert!(near_top > 0.85, "dragging vertical slider near top must increase value, got {near_top}");
        let _ = v.input(&Event::PointerMove(Vec2::new(50.0, 360.0)), tall_rect, Fold::Open);
        assert!(v.var().get() < 0.15, "dragging vertical slider near bottom must decrease value");

        // 3. Unified PolygonGlyph frame: bottom horizontal slider drives Sides, right vertical slider drives Roundness
        let sides = Var::new(0.2);
        let round = Var::new(0.2);
        let col = Var::new([0.85, 0.42, 0.16]);
        let mut poly = PolygonGlyph::new("N-Gon", sides.clone(), col).with_roundness(round.clone());
        let prect = Rect::new(0.0, 0.0, 240.0, 240.0);
        // Drag horizontal Sides bar to right -> high side count
        let _ = poly.input(&Event::PointerDown(Vec2::new(180.0, 224.0)), prect, Fold::Open);
        assert!(sides.get() > 0.75, "horizontal Sides bar failed: {}", sides.get());
        let _ = poly.input(&Event::PointerUp(Vec2::new(180.0, 224.0)), prect, Fold::Open);
        // Drag vertical Roundness bar near top -> high roundness
        let _ = poly.input(&Event::PointerDown(Vec2::new(220.0, 56.0)), prect, Fold::Open);
        assert!(round.get() > 0.75, "vertical Roundness bar failed: {}", round.get());
    }

    #[test]
    fn tartan_note_wraps_text_cleanly_and_loom_sett_updates_tshirt() {
        let mut text = TextEngine::new();
        let mut canvas = MeshCanvas::new(Vec2::new(300.0, 200.0), &mut text);
        let lines = TextInput::wrap_lines(
            &mut canvas,
            FontRole::Mono,
            "Square ruled tartan notebook paper keeps lines tidy!",
            12.0,
            120.0,
        );
        assert!(lines.len() >= 3, "expected wrapped lines, got {:?}", lines);

        let mut desk = Desk::new();
        let body = Var::new([0.85, 0.42, 0.16]);
        let collar = Var::new([0.92, 0.88, 0.76]);
        let stripe = Var::new([0.22, 0.62, 0.70]);
        let shirt = TShirtPalette::new("Tee", body.clone(), collar.clone(), stripe.clone());
        let active = shirt.active_part_var();
        let sett = shirt.sett_var();
        let angle = shirt.angle_var();
        desk.add(shirt);
        let _note = desk.add_text(TextInput::tartan_note("Tartan Note", "Write here..."));

        let mut pocket = Pocket::new("Plaid Loom", Edge::Right, 260.0);
        pocket.contents.add(
            PlaidLoom::new("Plaid Loom", body, collar, stripe, active)
                .with_sett(sett.clone())
                .with_angle(angle),
        );
        desk.add_pocket(pocket);

        // Render both woven tartan (Royal = 0) and Solid (6) on the T-shirt without overlap or NaNs
        for s_idx in [0usize, 1, 6] {
            sett.set(s_idx);
            let list = desk.frame(Vec2::new(900.0, 420.0), 1.0 / 60.0, &[]);
            assert!(!list.vertices.is_empty());
            for v in &list.vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
            }
        }
        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn layout_styles_stack_bookends_and_nested_accordion_stay_overlap_free() {
        let make_desk = |style: LayoutStyle| {
            let mut desk = Desk::new().with_layout(style);
            let col = Var::new([0.85, 0.42, 0.16]);
            let _ = desk.add_bound(CycleButton::new("Guided Tour", ["Off", "Look", "Paint"]));
            let _ = desk.add_bound(CycleButton::new("Action", ["Cut", "Graph", "Compute"]));
            let _ = desk.add_bound(CycleButton::new("Signal", ["Red", "Yellow", "Green"]));
            let _ = desk.add_button(Button::action("Reset"));
            desk.add(PolygonGlyph::new("N-Gon", Var::new(0.4), col.clone()));
            desk.add(TShirtPalette::new(
                "Tee",
                col,
                Var::new([0.92, 0.88, 0.76]),
                Var::new([0.22, 0.62, 0.70]),
            ));
            desk
        };

        // 1. LayoutStyle::Stack packs the 4 buttons into one vertical column on the left
        let mut stack_desk = make_desk(LayoutStyle::Stack);
        let vp = Vec2::new(1200.0, 480.0);
        let _ = stack_desk.frame(vp, 1.0 / 60.0, &[]);
        let p = stack_desk.main.placements();
        assert_eq!(p.len(), 6);
        for i in 0..3 {
            assert!(
                (p[i].rect.x - p[i + 1].rect.x).abs() < 0.5,
                "stacked buttons must share column x"
            );
            assert!(
                p[i].rect.bottom() < p[i + 1].rect.y,
                "stacked buttons must not overlap vertically"
            );
        }
        assert!(p[4].rect.x > p[0].rect.right());
        assert!(p[4].rect.h > p[0].rect.h * 2.5);
        testkit::assert_scrunch_safe(&mut stack_desk);

        // 2. LayoutStyle::Bookends places left bookend buttons < studio cards < right bookend buttons
        let mut book_desk = make_desk(LayoutStyle::Bookends);
        let _ = book_desk.frame(vp, 1.0 / 60.0, &[]);
        let bp = book_desk.main.placements();
        assert!(bp[0].rect.right() < bp[4].rect.x, "left bookend must sit left of studio cards");
        assert!(bp[5].rect.right() < bp[2].rect.x, "right bookend must sit right of studio cards");
        testkit::assert_scrunch_safe(&mut book_desk);

        // 3. Explicit nested Accordion::vertical inside Desk works and stays scrunch-safe
        let mut nested_desk = Desk::new();
        let mut col_group = Accordion::vertical("Controls");
        let pulse = col_group.add_button(Button::action("Go"));
        let _ = col_group.add_bound(CycleButton::new("Mode", ["A", "B"]));
        nested_desk.add(col_group);
        nested_desk.add(PolygonGlyph::new("N-Gon", Var::new(0.5), Var::new([0.8, 0.4, 0.2])));
        let _ = nested_desk.frame(Vec2::new(720.0, 360.0), 1.0 / 60.0, &[]);
        let col_rect = nested_desk.main.placements()[0].rect;
        // Inside the first button's guaranteed spine-sized slot, whatever the split of the rest.
        let hit = Vec2::new(col_rect.center().x, col_rect.y + 20.0);
        let _ = nested_desk.frame(Vec2::new(720.0, 360.0), 1.0 / 60.0, &[Event::PointerDown(hit)]);
        assert!(pulse.take_pressed(), "nested vertical Accordion button click should fire");
        testkit::assert_scrunch_safe(&mut nested_desk);
    }

    #[test]
    fn pocket_popout_breathes_at_one_third_hz_when_closed() {
        let mut desk = Desk::new();
        desk.add(Slider::new("Gain", 0.5));
        let mut pocket = Pocket::new("Tools", Edge::Right, 240.0);
        pocket.contents.add(Button::action("Hi"));
        desk.add_pocket(pocket);

        let vp = Vec2::new(640.0, 360.0);
        // Step 0.75s = quarter of a 3.0s cycle (~1/3 Hz) -> sin(pi/2) == +1.0
        for _ in 0..15 {
            let _ = desk.frame(vp, 0.05, &[]);
        }
        let peak = desk.pockets[0].breath_wave();
        assert!(peak > 0.95, "expected positive inhale peak near +1.0 at 0.75s, got {peak}");

        // Step another 1.50s (total 2.25s = 3/4 cycle) -> sin(3*pi/2) == -1.0
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.05, &[]);
        }
        let trough = desk.pockets[0].breath_wave();
        assert!(trough < -0.95, "expected negative exhale trough near -1.0 at 2.25s, got {trough}");

        // Opening the pocket keeps the 1/3 Hz breath active on the `×` icon by default
        desk.pockets[0].toggle();
        for _ in 0..40 {
            let _ = desk.frame(vp, 0.05, &[]);
        }
        let open_a = desk.frame(vp, 0.0, &[]);
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.05, &[]);
        }
        let open_b = desk.frame(vp, 0.0, &[]);
        assert!(!open_a.vertices.is_empty() && !open_b.vertices.is_empty());
        let tab = desk.pockets[0].tab_rect;
        let tab_verts = |dl: &DrawList| -> Vec<[f32; 2]> {
            dl.vertices
                .iter()
                .filter(|v| tab.contains(Vec2::new(v.pos[0], v.pos[1])))
                .map(|v| v.pos)
                .collect()
        };
        assert_ne!(
            tab_verts(&open_a),
            tab_verts(&open_b),
            "open pocket `×` icon should breathe (shrink/grow & bob) automatically"
        );
        for v in &open_b.vertices {
            assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
        }
    }

    #[test]
    fn radial_tree_blooms_navigates_branches_and_clamps_near_edges() {
        let tree = vec![
            RadialNode::branch(
                "Weave",
                vec![
                    RadialNode::leaf("Royal", "weave:royal").with_glyph(glyph::folded_map),
                    RadialNode::leaf("Holly", "weave:holly").with_glyph(glyph::folded_map),
                ],
            )
            .with_glyph(glyph::folded_map),
            RadialNode::leaf("Cut", "action:cut").with_glyph(glyph::cut),
            RadialNode::leaf("Reset", "action:reset").with_glyph(glyph::undo),
        ];

        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        let choice = desk.add_radial(RadialTrigger::new("Spokes", tree).with_glyph(glyph::star));
        desk.add(PolygonGlyph::new("N-Gon", Var::new(0.4), Var::new([0.85, 0.42, 0.16])));

        let vp = Vec2::new(720.0, 400.0);
        let _ = desk.frame(vp, 0.05, &[]);
        assert!(!desk.radial.is_open());

        // 1. Click near top-left edge of RadialTrigger -> blooms same frame and stays inside viewport!
        let trigger_rect = desk.main.placements()[0].rect;
        let click = Vec2::new(trigger_rect.x + 8.0, trigger_rect.y + 8.0);
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(click)]);
        assert!(desk.radial.is_open(), "clicking RadialTrigger should bloom radial wheel");
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.04, &[]);
        }
        let slots = desk.radial.spoke_slots();
        assert_eq!(slots.len(), 3);
        for s in &slots {
            assert!(
                s.center.x - s.radius >= -1.0
                    && s.center.x + s.radius <= vp.x + 1.0
                    && s.center.y - s.radius >= -1.0
                    && s.center.y + s.radius <= vp.y + 1.0,
                "radial petal must clamp cleanly inside viewport: {:?}",
                s
            );
        }

        // 2. Click spoke 0 ("Weave" branch) -> drills down to depth 1 with 2 child spokes
        let branch_pt = slots[0].center;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(branch_pt)]);
        assert_eq!(desk.radial.depth(), 1);
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.04, &[]);
        }
        let child_slots = desk.radial.spoke_slots();
        assert_eq!(child_slots.len(), 2);

        // 3. Press Escape -> climbs back up to root (depth 0), wheel stays open
        let _ = desk.frame(vp, 0.05, &[Event::Key(Key::Escape)]);
        assert_eq!(desk.radial.depth(), 0);
        assert!(desk.radial.is_open());

        // 4. Drill back into branch 0 and click child 1 ("Holly") -> delivers "weave:holly" and closes
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.04, &[]);
        }
        let root_branch_pt = desk.radial.spoke_slots()[0].center;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(root_branch_pt)]);
        for _ in 0..30 {
            let _ = desk.frame(vp, 0.04, &[]);
        }
        let holly_pt = desk.radial.spoke_slots()[1].center;
        let list = desk.frame(vp, 0.05, &[Event::PointerDown(holly_pt)]);
        assert_eq!(choice.take().as_deref(), Some("weave:holly"));
        assert!(!desk.radial.is_open());
        for v in &list.vertices {
            assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
        }
        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn breathing_paces_at_six_fps_and_freezes_without_focus() {
        let mut desk = Desk::new();
        let chart = ChartVar::live(86_400.0); // day chart: wants ~1 frame/s
        desk.add(RotaryChart::new("Daily", chart));
        let mut pocket = Pocket::new("Tools", Edge::Right, 160.0);
        pocket.contents.add(Label::new("hint"));
        desk.add_pocket(pocket);

        let vp = Vec2::new(640.0, 360.0);
        for _ in 0..20 {
            let _ = desk.frame(vp, 0.05, &[]);
        }
        // Closed pocket with contents breathes at 6 fps; the day chart would settle for 1 fps.
        assert!((desk.next_frame_in() - motion::BREATH_FRAME).abs() < 1e-6);

        desk.set_focused(false);
        let before = desk.pockets[0].breath_wave();
        for _ in 0..10 {
            let _ = desk.frame(vp, 0.2, &[]);
        }
        assert_eq!(desk.pockets[0].breath_wave(), before, "no breathing while unfocused");
        assert_eq!(desk.next_frame_in(), 1.0, "only the slow chart asks for frames now");

        desk.set_focused(true);
        let _ = desk.frame(vp, 0.2, &[]);
        assert_ne!(desk.pockets[0].breath_wave(), before, "breathing resumes with focus");
    }

    #[test]
    fn gauges_plotters_rotary_chart_and_hardware_controls_work_and_scrunch_safely() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);

        let power = desk.add_bound(ToggleSwitch::new("Power", true));
        let boost = desk.add_bound(RockerSwitch::new("Boost", false).with_marks("LO", "HI"));
        let led_ok = Var::new(true);
        desk.add(LedLight::new("Ready", LedColor::Green, led_ok.clone()).with_clickable(true));
        let freq = desk.add_bound(ScrubNumber::new("Freq", 2.0, 0.5, 10.0, 0.5).with_unit("Hz"));

        let rpm = Var::new(5.2); // kRPM
        desk.add(DialGauge::tachometer("Tach", rpm.clone()));
        desk.add(DialGauge::fuel("Fuel", Var::new(18.0)));
        let psi = Var::new(162.0); // beyond safety: flashing rim must scrunch safely too
        desk.add(
            DialGauge::new("Boiler #2 Pressure", psi)
                .with_range(0.0, 200.0, "PSI")
                .with_operating(90.0..=130.0)
                .with_safety_high(150.0)
                .with_ghosts(5.0, 3)
                .with_min_max()
                .with_trend(TrendPer::Minute)
                .with_status(Var::new("STARTUP")),
        );
        let watch = WatchFace::new("Chrono", 42.0);
        let secs = watch.seconds_var();
        desk.add(watch);

        let plot_var = PlotVar::new(vec![(-1.0, -0.5), (0.0, 0.8), (1.0, -0.2)]);
        desk.add(XyPlotter::new("XY Plot", plot_var));

        let scope = ScopeVar::new(64);
        let chart = ChartVar::playback(20.0);
        for i in 0..48 {
            let t = i as f32 * 0.2;
            scope.push(t.sin());
            chart.push_at(t as f64, 0.5 + 0.35 * (t * 0.5).sin());
        }
        desk.add(Oscilloscope::new("Scope", scope));
        desk.add(RotaryChart::new("Recorder", chart).with_unit("PSI"));

        let vp = Vec2::new(1340.0, 490.0);
        let dl = desk.frame(vp, 0.25, &[]);
        assert!(!dl.vertices.is_empty());
        assert!(secs.get() > 42.1, "running WatchFace should advance elapsed seconds");

        // ToggleSwitch click flips power from true -> false
        let p_rect = desk.main.placements()[0].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(p_rect.center())]);
        assert!(!power.get());

        // RockerSwitch right-half click turns boost on
        let r_rect = desk.main.placements()[1].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(Vec2::new(r_rect.right() - 16.0, r_rect.center().y))]);
        assert!(boost.get());

        // ScrubNumber `+` button increments freq from 2.0 -> 2.5
        let s_rect = desk.main.placements()[3].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(Vec2::new(s_rect.right() - 16.0, s_rect.center().y + 7.0))]);
        assert!((freq.get() - 2.5).abs() < 1e-3, "expected 2.5, got {}", freq.get());

        assert!(glyph::ALL.len() >= 39);
        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn prelude_callbacks_piece_handle_and_what_dialogue_log_survive_bubble_fade() {
        use crate::prelude::*;
        use std::rc::Rc;
        use std::cell::Cell;

        let clicks = Rc::new(Cell::new(0u32));
        let toggles = Rc::new(Cell::new(0u32));
        let rockers = Rc::new(Cell::new(0u32));
        let scrubs = Rc::new(Cell::new(0u32));

        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        let c1 = clicks.clone();
        let go = desk.add_button_handle(Button::new("Go").on_click(move || c1.set(c1.get() + 1)));
        let t1 = toggles.clone();
        let sw = desk.add_handle(ToggleSwitch::new("Pump", false).on_change(move |_| t1.set(t1.get() + 1)));
        let r1 = rockers.clone();
        let rk = desk.add_handle(RockerSwitch::new("Fan", false).on_change(move |_| r1.set(r1.get() + 1)));
        let s1 = scrubs.clone();
        let sc = desk.add_handle(
            ScrubNumber::new("Rate", 1.0, 0.0, 10.0, 1.0).on_change(move |_| s1.set(s1.get() + 1)),
        );
        let fuel = desk.gauge(DialGauge::percent("Fuel", Var::new(78.0)));
        let cabin = desk.cabin(CabinProgress::new("Cabin", Var::new(0.5)));
        let what_id = desk.add_what_button();

        let vp = Vec2::new(980.0, 440.0);
        let _ = desk.frame(vp, 0.05, &[]);

        // Fire callbacks via user clicks
        let r_go = desk.main.placements()[go.id().index()].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(r_go.center())]);
        assert_eq!(clicks.get(), 1);
        assert!(go.take_pressed());

        let r_sw = desk.main.placements()[sw.id().index()].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(r_sw.center())]);
        assert_eq!(toggles.get(), 1);
        assert!(sw.get());

        let r_rk = desk.main.placements()[rk.id().index()].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(Vec2::new(r_rk.right() - 12.0, r_rk.center().y))]);
        assert_eq!(rockers.get(), 1);
        assert!(rk.get());

        let r_sc = desk.main.placements()[sc.id().index()].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(Vec2::new(r_sc.right() - 12.0, r_sc.center().y + 7.0))]);
        assert_eq!(scrubs.get(), 1);
        assert!((sc.get() - 2.0).abs() < 1e-3);

        // PieceHandle acts as BOTH Var and Speaker
        fuel.set(64.0);
        cabin.set(0.85);
        assert!((fuel.get() - 64.0).abs() < 1e-3);

        desk.bubbles.set_clock(10.0);
        let _b1 = desk.say(&fuel, "Boiler check complete.");
        let _b2 = desk.think(&cabin, "Roof shingles are almost done.");
        let _ = desk.frame(vp, 0.05, &[]);
        let _ = desk.frame(vp, 0.05, &[]);
        assert_eq!(desk.bubbles.live_count(), 2);

        // Advance past the 6-second bubble fade timeout -> bubbles vanish from desk
        desk.bubbles.set_clock(18.0);
        let _ = desk.frame(vp, 0.05, &[]);
        assert_eq!(desk.bubbles.live_count(), 0, "speech/thought bubbles should fade after 6 s");

        // DialogueLog still remembers every faded message with resolved speaker names
        let entries = desk.dialogue_log().entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].speaker_name, "Fuel");
        assert_eq!(entries[0].text, "Boiler check complete.");
        assert_eq!(entries[1].speaker_name, "Cabin");
        assert_eq!(entries[1].kind, BubbleKind::Thought);

        // Clicking WHAT? opens the archival transcript sheet, renders cleanly, and Escape closes it
        let r_what = desk.main.placements()[what_id.index()].rect;
        let dl_open = desk.frame(vp, 0.05, &[Event::PointerDown(r_what.center())]);
        assert!(desk.is_dialogue_log_open());
        assert!(!dl_open.vertices.is_empty());

        let _ = desk.frame(vp, 0.05, &[Event::Key(Key::Escape)]);
        assert!(!desk.is_dialogue_log_open());

        testkit::assert_scrunch_safe(&mut desk);
    }

    #[test]
    fn hand_to_ear_glyph_and_book_dialogue_log_pagination_and_scrunch() {
        assert_eq!(glyph::ALL.len(), 40);
        assert!(glyph::ALL.iter().any(|(name, _)| *name == "hand_to_ear"));

        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        let fuel = desk.gauge(DialGauge::percent("Fuel", Var::new(72.0)));
        let cabin = desk.cabin(CabinProgress::new("Cabin", Var::new(0.65)));
        let what_id = desk.add_what_button();

        let vp = Vec2::new(820.0, 500.0);
        let _ = desk.frame(vp, 0.05, &[]);

        for i in 0..14 {
            desk.bubbles.set_clock(10.0 + i as f64 * 12.0);
            if i % 2 == 0 {
                let _ = desk.say(&fuel, format!("Line pressure reading #{i} held steady at 4.2 bar."));
            } else {
                let _ = desk.think(&cabin, format!("Course #{i} notched cleanly into the gable wall."));
            }
            let _ = desk.frame(vp, 0.05, &[]);
        }
        assert_eq!(desk.dialogue_log().len(), 14);

        let r_what = desk.main.placements()[what_id.index()].rect;
        let dl_wide = desk.frame(vp, 0.05, &[Event::PointerDown(r_what.center())]);
        assert!(desk.is_dialogue_log_open());
        assert!(!dl_wide.vertices.is_empty());

        let _ = desk.frame(vp, 0.05, &[Event::Key(Key::Left)]);
        let _ = desk.frame(vp, 0.05, &[Event::Key(Key::Right)]);
        let dl_narrow = desk.frame(Vec2::new(340.0, 280.0), 0.05, &[]);
        assert!(!dl_narrow.vertices.is_empty());

        let _ = desk.frame(vp, 0.05, &[Event::Key(Key::Escape)]);
        assert!(!desk.is_dialogue_log_open());
    }

    #[test]
    fn star_menu_shows_up_to_three_recent_messages_within_24h_for_speaker() {
        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        let gauge = desk.gauge(DialGauge::percent("Pressure", Var::new(62.0)));
        let other = desk.gauge(DialGauge::temperature("Boiler", Var::new(84.0)));
        let vp = Vec2::new(720.0, 460.0);
        let _ = desk.frame(vp, 0.05, &[]);

        desk.bubbles.set_clock(10.0);
        let _ = desk.say(&gauge, "Yesterday's warm-up check.");
        let _ = desk.frame(vp, 0.05, &[]);

        let base = 90_000.0;
        desk.bubbles.set_clock(base - 3600.0 * 2.0);
        let _ = desk.say(&gauge, "First recent check (dropped by 3-cap).");
        let _ = desk.frame(vp, 0.05, &[]);

        desk.bubbles.set_clock(base - 240.0);
        let _ = desk.say(&gauge, "Valve A trimmed down 3%.");
        let _ = desk.say(&other, "Boiler unrelated chatter.");
        let _ = desk.frame(vp, 0.05, &[]);

        desk.bubbles.set_clock(base - 45.0);
        let _ = desk.think(&gauge, "Line steady near 62%.");
        let _ = desk.frame(vp, 0.05, &[]);

        desk.bubbles.set_clock(base - 12.0);
        let _ = desk.say(&gauge, "All clear on main manifold.");
        let _ = desk.frame(vp, 0.05, &[]);

        desk.bubbles.set_clock(base);
        let _ = desk.frame(vp, 0.05, &[]);
        let r_gauge = desk.main.placements()[gauge.id().index()].rect;
        let dl = desk.frame(vp, 0.05, &[Event::PointerDown(r_gauge.center())]);
        assert!(desk.radial.is_open());
        assert!(!dl.vertices.is_empty());

        let notes = desk.radial_context_notes();
        assert_eq!(notes.len(), 3, "should keep only the 3 newest messages within 24h");
        assert_eq!(notes[0].0, "4m");
        assert_eq!(notes[0].1, "Valve A trimmed down 3%.");
        assert_eq!(notes[1].0, "45s");
        assert_eq!(notes[1].1, "Line steady near 62%.");
        assert_eq!(notes[2].0, "12s");
        assert_eq!(notes[2].1, "All clear on main manifold.");

        let _ = desk.frame(vp, 0.05, &[Event::Key(Key::Escape)]);
        assert!(!desk.radial.is_open());
        assert!(desk.radial_context_notes().is_empty());
    }



    #[test]
    fn dialogue_logbook_saves_txt_and_exports_as_book() {
        let dir = std::env::temp_dir().join(format!("paperpulp-dl-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let mut desk = Desk::new().with_layout(LayoutStyle::Stack);
        desk.set_dialogue_save_dir(&dir);
        let boiler = desk.gauge(DialGauge::temperature("Boiler", Var::new(82.0)));
        let what_id = desk.add_what_button();
        let vp = Vec2::new(920.0, 520.0);
        let _ = desk.frame(vp, 0.05, &[]);

        desk.bubbles.set_clock(15.0);
        let _ = desk.say(&boiler, "Manifold nominal at 82 C.");
        let _ = desk.frame(vp, 0.05, &[]);

        // Export directly as a standalone Book for debug / review
        let exported_book = desk.dialogue_log_book("Event Log");
        assert!(exported_book.text_var().get().contains("Manifold nominal at 82 C."));

        // Open the hand-to-ear dialogue logbook, click Save, press Enter to write .txt
        let r_what = desk.main.placements()[what_id.index()].rect;
        let _ = desk.frame(vp, 0.05, &[Event::PointerDown(r_what.center())]);
        assert!(desk.is_dialogue_log_open());

        let card = crate::widgets::what::DialogueSheet::card_rect(vp);
        let close_x = card.right() - 28.0;
        let clear_x = close_x - 46.0;
        let copy_x = clear_x - 44.0;
        let save_x = copy_x - 44.0;
        let save_center = Vec2::new(save_x + 20.0, card.y + 17.0);
        let dl_prompt = desk.frame(vp, 0.05, &[Event::PointerDown(save_center)]);
        assert!(!dl_prompt.vertices.is_empty());

        let _ = desk.frame(vp, 0.05, &[Event::Key(Key::Enter)]);
        let files: Vec<_> = std::fs::read_dir(&dir)
            .expect("save dir")
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(files.len(), 1);
        let body = std::fs::read_to_string(files[0].path()).expect("read log");
        assert!(body.contains("Boiler: Manifold nominal at 82 C."));

        let _ = std::fs::remove_dir_all(&dir);
    }

}
