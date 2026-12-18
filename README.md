# PaperPulp

**A small, opinionated Rust GUI for instrument panels, dashboards and kiosks, where the pieces can talk.  Multiplatform - windows,mac, linux and even a Raspberry Pi 5 with trixie**

![Two plaid triangles on a card, talking in comic-book bubbles](docs/images/hello_triangles.png)

PaperPulp draws everything as vector triangles (tessellated by [lyon](https://github.com/nical/lyon), drawn by
[wgpu](https://wgpu.rs)), so it stays crisp at any size. Its layout folds instead of scrolling or overlapping: as the
window shrinks, each piece steps down from open to compact to a spine to a dot, and round dials restack two to a column.
And any piece can **say**, **think** or **ask** something in a comic-book bubble that finds calm space, never covers
an alarm, and never answers a question for you.

> **Status: experimental, 0.x.** It runs well on Windows and macOS. The Raspberry Pi is the target but hasn't been
> thouroughly tested. APIs will change before 1.0.

It grew out of the `pulp` module of [tinsel](https://github.com/cancellogic/tinsel), a screensaver that runs at
20–30 fps on a Raspberry Pi 5, but not limited to the Pi4 OR 5, your paperpulp app should run in a variety of linux, mac and windows situations.

## What is PaperPulp?
A collection of gui elements you can stack in a window and mostly automatically layout despite changes in screen size.   You might put a app together with elements like a file path drop, a temperature gauge that remembers highs and lows and alarms, a line printer to record copy and save data, and a manual boox that can be opened and read with a click.  In some cases, this description is getting nearly as long as the rust code for a small paperpulp app on screen. 

## What isn't PaperPulp?
Paperpulp works with triangles - not pixels.  Much up down scrolling text editor apps are NOT ideal for the paperpulp GUI.   

## What it's for

- **Instrument panels:** gauges with engineering units, operating and safety bands that only appear if you program
  them, 2 Hz latched alarms you acknowledge from a star menu, ghost needles, min/max pointers, trend readouts. Plus an
  oscilloscope, an XY plotter and a clockwise rotary chart recorder that lifts its pen when the signal stops.
- **Dashboards and kiosks** that must stay readable from a wide monitor down to a small touch panel.
- **Small hardware:** a piece draws only when something about it changes (a click, a spring still moving, a new
  reading in a `Var`), so a still window draws nothing at all, even with an `on_frame` hook polling sensors; animations idle at 6 fps and freeze when the window loses
  focus; drawing never outruns the monitor's refresh and can be capped lower (`PAPERPULP_MAX_FPS=30`);
  multisampling is configurable down to none for a Pi (`PAPERPULP_MSAA=1`).
- **Apps that explain themselves:** pieces can teach their own controls in bubbles, including lines of code.
- **Keyboard all the way:** Tab and the arrows move a visible focus ring between pieces; Space and Enter do what a
  click does; star menus are steered with the arrows. Four buttons and a knob can drive a whole kiosk.
- **A teleprinter for logs:** `writeln!(printer, ...)` from any thread onto 80-column greenbar paper that feeds in
  live, holds when you scroll back, and tears off.
- **Paper instead of scrolling:** a `Book` (two-page spread that folds to a titled spine on a `Shelf`, turns from
  the keyboard, and has a star menu to close, turn and enlarge it) and a spiral `Notebook` (bound left, right or top).
  Pages are laid out once at a fixed paper size and replayed, so a still book costs almost nothing and page 3 is page 3
  at every window size.

What it's **not** for (yet): forms-heavy business apps, large tables, rich text editing. If you need those today, look
at [egui](https://github.com/emilk/egui), [iced](https://iced.rs) or [Slint](https://slint.dev). PaperPulp shows values
and alerts on them; your app decides where the values come from (GPIO, I2C, a socket, a file).

## Install Rust

Get Rust from the official installer, **rustup**: <https://www.rust-lang.org/tools/install>

- **Linux, macOS, Raspberry Pi OS:** run the one-line command on that page, then open a new terminal. On Debian or
  Raspberry Pi OS you may also need a C linker: `sudo apt install build-essential`. Use a 64-bit OS on the Pi.
- **Windows:** download and run `rustup-init.exe` from the same page. It will offer to install the Visual Studio C++
  build tools if they're missing.

Check it worked: `cargo --version`.

## On a Raspberry Pi
Use a raspberry pi 4 or 5 - drivers are not available on older boards.   
Tested on a **Raspberry Pi 5 (8 GB)** with a fresh install of **Raspberry Pi OS 64bit Trixie**, driving a 2560 × 1440 screen.
(On the release before Trixie we couldn't get it running; on Trixie it worked first time.)

1. Install Raspberry Pi OS Trixie (64-bit).
2. `sudo raspi-config` → **Advanced Options** → **Wayland** → **W2**, then reboot.
3. Vulkan drivers and a checking tool:
   ```sh
   sudo apt install mesa-vulkan-drivers vulkan-tools
   vulkaninfo --summary     # should list the Pi's V3D GPU
   ```
4. Install Rust with rustup (above), **as your normal user**: never run `cargo` with `sudo`. Your user needs to be in the
   `video` and `render` groups for the GPU (the default user already is; check with `groups`).
5. Build and run from a terminal on the Pi's own desktop:
   ```sh
   cargo run --release --example bookshelf
   ```
   A clean build of the examples takes about 3 minutes on a Pi 5. Later builds recompile only what changed.

| Board | Status |
|---|---|
| Pi 5 | Tested (8 GB, Trixie, 2560 × 1440). Six demos open together: about 80 % GPU busy, 17 % CPU, settling at 32 °C. Still windows now sleep, so expect less. |
| Pi 4 | Expected to work (its GPU has Vulkan 1.2), untested. Roughly a quarter of a Pi 5's GPU: try 1920 × 1080, `PAPERPULP_MSAA=1`, `PAPERPULP_MAX_FPS=30`. |
| Pi 3 and older | Not supported (no Vulkan driver for wgpu to use). |

Tuning for the Pi: `PAPERPULP_MAX_FPS=30` halves the drawing rate of anything animating, and `PAPERPULP_MSAA=1` turns off
edge smoothing (cheaper, slightly jagged). `bash tools/pi_check.sh` runs the examples one by one and reports CPU use.

## Try the examples

```sh
git clone https://github.com/cancellogic/paperpulp
cd paperpulp
cargo run --release --example hello_triangles    # two plaid triangles, one card, a conversation
cargo run --release --example instrument_bench   # a short lunch-hour plant disaster you steer
cargo run --release --example scrunch_bench      # press Help for a seven-lesson PaperPulp training
cargo run --release --example paper_bench        # a book and two notebooks: pages, not scrolling
cargo run --release --example bookshelf          # disappointing fairy tales; click a spine to take one down
cargo run --release --example plant_log          # a teleprinter any thread can writeln! to
cargo run --release --example cargo_cult         # cargo with buttons: run the other demos without typing
```

In the instrument bench, it's three minutes to noon and nothing happens until you flip the tempting **HI** switch.
Messages from Engineering, Accounting and the plant floor walk you through backing off, resetting a gauge and
acknowledging alarms. Then resize the window and watch everything fold.

## Use it in your program

PaperPulp isn't on crates.io yet, so depend on the repository:

```toml
[dependencies]
paperpulp-core = { git = "https://github.com/cancellogic/paperpulp" }
paperpulp-desktop = { git = "https://github.com/cancellogic/paperpulp" }
```

A **piece** is anything on the desk. Built-in pieces cover switches, buttons, gauges, plotters and text. Your own piece
takes five methods. Here is the whole program from the picture: two plaid triangles named Tri and Angle
([examples/hello_triangles.rs](examples/hello_triangles.rs)):

```rust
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
```

### say, think, ask

| | |
|---|---|
| `desk.say(who, "text")` | A speech bubble. Lasts 6 s by default. |
| `desk.think(who, "text")` | A thought cloud, for musings, hints and suspicions. |
| `desk.ask(who, "text", &[("Label", "id"), ...])` | A question with a ★. Clicking it opens the choices as a radial menu. Read `bubble.answer()` → `Some(Answer::Choice(id))`. There is never a default answer. |
| `.for_secs(3.0)` / `.until_clicked()` | How long a bubble lives. |
| `` "Like this:\n`let x = 1;`" `` | A line wrapped in backticks is drawn as code. |
| `desk.voice()` | A thread-safe handle with the same verbs, for other threads. It wakes a sleeping window. |

**Who** can be a piece (the `PieceId` that `desk.add` returned), a spot on a piece (`(card, Spot)`), a pocket
(`PocketId`), or a piece inside a pocket. For pieces added with `add_button` / `add_bound` / `add_text`, which return
the piece's value, call `desk.last_added()` straight after to get its `PieceId`.

Bubbles are kept to **four lines**; longer messages end in a yellow **…** badge that unrolls the rest. They never
cover their speaker or an alarming gauge, try not to hide buttons or other speakers, glide rather than jump, and can be
dragged anywhere (where an alarm will still nudge them aside).

### Gauges and alarms

```rust
let psi = Var::new(110.0);
let boiler = DialGauge::new("Boiler #2 Pressure", psi.clone())
    .with_range(0.0, 200.0, "PSI")
    .with_operating(90.0..=130.0) // green band: only drawn because you asked for it
    .with_safety_high(150.0)      // past this: flashing 2 Hz latched alarm, dial grows
    .with_min_max()
    .with_ghosts(5.0, 3);         // a ghost needle every 5 s, three shown
let watch = boiler.watch();       // keep reading state and operator actions after handing it over
desk.add(boiler);
// ... each frame: psi.set(read_sensor()); if watch.alarm_unacknowledged() { ... }
```

### Keyboard

| Key | With the focus ring on something | Once a piece is engaged (Enter, or a click) |
|---|---|---|
| Tab, Shift+Tab | the next / previous place: desk pieces (inside open columns too), then pocket tabs and what's in open pockets, then speech bubbles | lets go, and moves on |
| arrows | move the ring to the nearest place that way | belong to the piece: a book turns pages; a number, slider or dial steps (Up / Right go up) |
| Space, Enter | do what a click does (a pocket tab opens, a question bubble offers its answers); Enter engages books, text fields, numbers, sliders and dials | Enter lets go of a number, slider or dial |
| + / − | nudge a focused number, slider or dial one step | same |
| PageUp, PageDown, Home, End | books, notebooks and the teleprinter page and jump | ten steps / to either end, for numbers, sliders and dials |
| Escape | clears the focus | lets go of the piece |

In an open star menu, the arrows walk the petals and Enter picks one. So an alarm can be acknowledged with Tab to the
gauge, Enter, →, Enter.

### Fonts, other alphabets and emoji

Text uses the bundled Atkinson Hyperlegible fonts. Characters they don't have (arrows, CJK, emoji) are looked up in
**fallback fonts**, in the order you add them:

```rust
desk.text.add_fallback_file("/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf")?;
// or, on the desktop, the usual system symbol / CJK / emoji fonts in one go:
DesktopApp::new("My app", desk).with_system_fonts().run()?;
```

Colour fonts draw in their own colours, as triangles like everything else. **COLR** fonts (layered, and v1 gradients)
are vector: crisp at any size, with gradients approximated. **Bitmap emoji** (CBDT / sbix, such as the usual Noto
Color Emoji) are shrunk to a mosaic of up to 32 × 32 squares: sharp at text sizes, visibly tiled when drawn huge.
SVG-in-OpenType glyphs aren't supported. `with_system_fonts` reads a few tens of megabytes of font at startup, which
is why it's opt-in.

### Dropping files in

An `InTray` takes files dragged from a file manager, so nobody types a path:

```rust
let tray = InTray::new("Paper").accept(&["pdf", "txt"]); // .multiple(true) keeps a list, .folders(true) takes folders
let paper = tray.files();                                // a ListVar<PathBuf>: .first(), .get(), .take(), .clear()
desk.add(tray);
```

Wrong kinds of file bounce off with a short note. While files are dragged over the window, every tray glows. A drop
goes to the tray under the pointer, else the focused one, else the first. `Desk::drop_files` feeds files in from
anywhere else, too. **Wayland:** winit doesn't deliver drops there yet, so on a Wayland desktop (the Pi) run with
`PAPERPULP_X11=1` (or `DesktopApp::with_x11()`), which uses XWayland instead. X11, macOS and Windows just work.

### Copying output

The teleprinter's star menu has **Copy run**, **Copy all** and **Save txt**. Save txt writes everything on the paper to
`<title>-<date>-<time>.txt` (UTC) in the folder the app started in, or `Teleprinter::with_save_dir(..)`; it never
overwrites, and prints the path on the paper. `handle.save_txt()` does it from code. Start a run with `handle.mark("$ cargo build")`: a
tear-line across the paper, and "Copy run" copies from the last one, with long lines whole (not as the paper wrapped
them). Any thread can ask: `handle.copy_last_run()`, which is how cargo_cult offers "Copy its output?" after a failed
job. Copies go to the system clipboard on the desktop (the `clipboard` feature, on by default). Without one, the text
goes to a temp file and the paper prints its path. Your own pieces can copy with `paperpulp_core::clipboard::copy`.
On Linux, copied text is held by the app: it's gone when the app closes, unless a clipboard manager keeps it.

### A teleprinter

```rust
use std::fmt::Write as _;
let printer = Teleprinter::new("Plant Log").with_waker(desk.waker()); // wakes a sleeping window on new lines
let mut out = printer.handle();                                      // Clone + Send: give one to every thread
desk.add(printer);
writeln!(out, "boiler #2  {psi:6.1} psi")?;
```

## WebAssembly

**Planned, not yet working.** The core library is close. It's plain Rust with embedded fonts, and its one
browser-hostile dependency (`std::time::Instant`) has already been replaced with
[`web-time`](https://crates.io/crates/web-time). What's missing is a browser host, a small `paperpulp-web` crate playing
the role `paperpulp-desktop` plays today (winit's web backend, wgpu on WebGPU or WebGL2, async device setup, a
`<canvas>`), plus a [trunk](https://trunkrs.dev) setup to build and serve it. Help is welcome.

## Workspace

| Crate | What it does |
|---|---|
| `paperpulp-core` | Pieces, layout, text, bubbles, the triangle canvas. No GPU, no window: testable headless. |
| `paperpulp-wgpu` | Draws a frame's triangles with wgpu. |
| `paperpulp-desktop` | A winit window with an event loop that sleeps until something changes. |

[DESIGN.md](DESIGN.md) explains the design rules (fold instead of scroll; instruments behave like the real thing; out-of-range
readings must be impossible to miss; no assumed answers). [HANDOFF.md](HANDOFF.md) is the working log.

## License

PaperPulp is released under the [MIT License](LICENSE).

The bundled fonts, Atkinson Hyperlegible Next and Atkinson Hyperlegible Mono, are **not** MIT. They are licensed under
the SIL Open Font License 1.1; see [`crates/paperpulp-core/assets/fonts/OFL.txt`](crates/paperpulp-core/assets/fonts/OFL.txt).
