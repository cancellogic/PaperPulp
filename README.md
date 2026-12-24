# PaperPulp

**A pure-Rust, triangle-based GUI toolkit for device-independent interfaces—where layouts fold instead of breaking, hardware controls behave like real instruments, and the pieces can talk.**

![The instrument bench mid-story: Boiler #2 latched in alarm, an urgent note from Engineering, the chronograph wondering if it's getting warm, and a lunch question still waiting](https://github.com/cancellogic/paperpulp/raw/HEAD/docs/images/instrument_bench.png)

*The `instrument_bench` example, nine seconds after someone flipped Drive to HI.*

![Two plaid triangles on a card, talking in comic-book bubbles](https://github.com/cancellogic/paperpulp/raw/HEAD/docs/images/hello_triangles.png)

PaperPulp renders everything—text, gauges, switches, charts, books, icons, and speech bubbles—as **vector triangles** (tessellated by [lyon](https://github.com/nical/lyon), drawn by [wgpu](https://wgpu.rs)). There is no pixel-grid layout engine, no embedded browser, and no scrollbar soup. When a window shrinks, stretches, or changes aspect ratio, every piece **folds** cleanly through defined forms (`Open → Compact → Spine → Pip`) while staying razor-sharp at any DPI.

Runs natively on **Windows, macOS, and Linux** (x86_64 and ARM, including low-power boards like Raspberry Pi 4/5), with a headless CPU-testable core (`paperpulp-core`) that needs no GPU or windowing system.

> **Status: experimental (`0.x`).** Active development; APIs may change before `1.0`. Zero `unsafe` blocks across all three crates.

---

## Why a Triangle-Based GUI?

Most GUI frameworks assume a familiar rectangular desktop window with pixel metrics and vertical scrollbars. PaperPulp starts from two different premises:

1. **Geometry, not pixels.** Because every curve, dial tick, glyph, and card edge is pure triangle geometry, a PaperPulp interface scales smoothly from a 4K studio monitor down to a tiny sidecar strip without blurry textures or broken 1px borders.
2. **Fold, don't scroll or clip.** Every piece knows how to collapse gracefully as space tightens—a full `Book` folds into a titled spine on a `Shelf`; a `CabinProgress` log cabin automatically compacts into a circular percent ring or horizontal/vertical bar; gauges restack into tidy columns; star menus (`★`) bloom wherever there is room.

That makes PaperPulp naturally suited for **device-independent displays**: write your interface once and it won't turn into an unusable pile of clipped widgets when resized into a narrow corner panel, rotated to portrait, moved onto an odd touch display, or run on whatever "back-of-the-hand" curved screen ships on the iPhone 20.

---

## Strengths & Weaknesses (An Honest Look)

### Where PaperPulp Shines
- **Resolution- & shape-independent layouts:** Vector triangles plus `Open / Compact / Spine / Pip` folding handle extreme resizes, weird aspect ratios, and mixed DPIs without overlapping controls or hidden scrollbars.
- **Short path from CLI to GUI:** With `use paperpulp::prelude::*;`, `PieceHandle<T>`, and `show("Title", desk)`, wrapping an existing Rust command-line tool in a tactile window takes ~15 lines of code.
- **Event-driven & light on hardware:** A still window sleeps and draws nothing—even with an `on_frame` hook polling sensors. Ambient motion paces at 6 fps and freezes when unfocused, making it friendly to laptops, kiosks, and fanless boards.
- **Instruments that act like real gear:** Stale-sensor `DialGauge` (blinking `OFF` flag, 10 s shrinking needle, optional operating/safety bands, 2 Hz latched alarms, ghost needles, min/max pointers), clockwise `RotaryChart` recorder, `Oscilloscope`, `XyPlotter`, horizontal/vertical `Sparkline`, reflective LCD & Amber/Green LED `DigitalReadout`, `WaferSwitch`, `GuardSwitch`, and LOTO `LockoutSwitch`.
- **Self-explaining interfaces:** Any piece can `say`, `think`, or `ask` in comic-book bubbles (with syntax-styled code lines), tuck its last 3 messages (within 24 h) under its `★` star menu, and feed a hardcover **hand-to-ear dialogue logbook** that saves to `.txt` or exports as a `Book`.
- **Paper, not infinite scrolling:** Two-page `Book` spreads (with clickable crimson silk ribbon bookmarks and optional per-user `BookmarkStore`), spiral `Notebook`s, and an 80-column greenbar `Teleprinter` any thread can `writeln!` to.
- **Keyboard- & knob-first:** Every piece, pocket, bubble, and radial `★` menu works from Tab, arrows, Space, and Enter—four buttons and a rotary encoder can drive a whole kiosk.
- **Small security footprint:** Pure safe Rust (`0 unsafe`), no embedded web engine or scripting runtime, no network stack, no shell/process spawning, bounded file reads, symlink-refusing atomic writes, confined save prompts, and owner-only (`0600`) bookmark and clipboard fallback files.
- **Headless-testable core:** `paperpulp-core` has zero GPU/window dependencies and ships with a CPU rasterizer (`Framebuffer`) so layouts, input, and visual regressions run in plain `cargo test`.

### Weaknesses & Trade-offs (When to Pick Something Else)
- **Not for scrolling document editors, spreadsheets, or form-heavy CRUD apps:** PaperPulp intentionally folds and paginates rather than doing infinite scrolling or multi-thousand-row virtual tables. For dense business forms or rich text editors, look at [egui](https://github.com/emilk/egui), [iced](https://iced.rs), or [Slint](https://slint.dev).
- **Not native OS chrome:** PaperPulp has its own tactile paper-and-panel visual language rather than mimicking macOS AppKit, Windows WinUI, or GTK.
- **GPU driver memory overhead:** PaperPulp's own code and data are lightweight, but opening a hardware-accelerated GPU context (`wgpu` + OS Vulkan/Metal/DX12 drivers) still consumes tens of megabytes of RAM at startup. If spending ~50 MB of system memory to wrap a tiny 5 KB CLI feels unreasonable, a plain CLI or terminal UI is the leaner tool for the job.
- **Triangle cost on massive dense text:** Tessellating vector outlines is great for instruments, cards, books, and logs, but not designed for rendering a 100,000-line syntax-highlighted code editor at 120 fps.
- **Emoji & complex text shaping limits:** COLR vector color glyphs scale cleanly, while bitmap emoji (`CBDT`/`sbix`) render as a small tile mosaic (up to 32 × 32). SVG-in-OpenType and full bidirectional/complex-script editing are not supported.
- **0.x maturity & platform caveats:** APIs are still settling; WebAssembly (`paperpulp-web`) is planned but not yet wired; and Wayland drag-and-drop currently requires XWayland (`PAPERPULP_X11=1`) due to an upstream `winit` limitation.

---

## Use Cases

### 1. Turn a Rust CLI into a Friendly GUI in ~15 Lines
Already have a Rust CLI that processes files, talks to a device, or runs a build? Swap path flags and stdout prints for a drag-and-drop `InTray`, a `Teleprinter` (standard `writeln!`), a `CabinProgress` indicator that shrinks cleanly into a ring or bar when space is tight, and the hand-to-ear dialogue logbook:

```rust
use paperpulp::prelude::*;
use std::fmt::Write as _;

fn main() {
    let mut desk = Desk::new();

    let tray = InTray::new("Drop Inputs").accept(&["csv", "txt"]).multiple(true);
    let files = tray.files();
    desk.add(tray);

    let progress = desk.cabin(CabinProgress::new("Batch", Var::new(0.0)));
    let printer = Teleprinter::new("Run Log").with_waker(desk.waker());
    let mut log = printer.handle();
    desk.add(printer);

    let p = progress.var().clone();
    let run = desk.add(Button::new("Run Job").on_click(move || {
        let count = files.take().len();
        let _ = writeln!(log, "processed {count} file(s)");
        p.set(1.0); // auto-folds Cabin -> Ring -> Bar as the window shrinks
    }));
    let _recall = desk.add_what_button(); // hand-to-ear hardcover dialogue logbook

    desk.say(run, "Drop files above, then press Run.");
    show("My CLI, Now a GUI", desk);
}
```

### 2. Device- & Aspect-Ratio-Independent Displays
Because every control is pure triangles and folds across `Open / Compact / Spine / Pip` (and `CabinProgress` adapts automatically between `Cabin`, `Ring`, `Horizontal`, and `Vertical` forms—or lets the user switch from its `★` menu), the exact same Rust code stays legible on a desktop monitor, a portrait tablet, a skinny status strip docked to one edge of a screen, or future unconventional wearable displays.

### 3. Hardware, Lab & Field Instrument Benches
Monitor sensors, serial/GPIO/I2C gear, or build pipelines with dials that visibly flag stale data, latch 2 Hz alarms until acknowledged, record history on a clockwise paper `RotaryChart` (with built-in `★ → Save` to `.csv` and 2× `.png`), and guard dangerous actions behind `GuardSwitch` covers or `LockoutSwitch` LOTO padlocks.

### 4. Self-Documenting & Debuggable Tools
Instead of burying help in an external PDF, attach a `Book` right on the desk (with a clickable ribbon bookmark that remembers the last open spread per user/app), let controls teach themselves via `say`/`think`/`ask` bubbles, and export your runtime dialogue history straight into a readable `Book` (`desk.dialogue_log_book(...)`) or `.txt` file for bug reports.

---

## Try the 9 Examples

```sh
git clone https://github.com/cancellogic/paperpulp
cd paperpulp

cargo run --release --example hello_triangles    # two plaid triangles, one card, a conversation
cargo run --release --example instrument_bench   # a short lunch-hour plant disaster you steer
cargo run --release --example scrunch_bench      # press Help for a seven-lesson PaperPulp training
cargo run --release --example paper_bench        # a book and two notebooks: pages, not scrolling
cargo run --release --example bookshelf          # disappointing fairy tales; click a spine to take one down
cargo run --release --example plant_log          # a teleprinter any thread can writeln! to
cargo run --release --example cargo_cult         # cargo with buttons: run the other demos without typing (help book at the printer's edge)
cargo run --release --example glyph_keys         # a wordless keyboard of glyphs over a little pumpkin patch
cargo run --release --example vaudeville         # two paper puppets on a stage: pose them, key a dance, reopen the curtain to watch it
```

The examples' source is in `crates/paperpulp-desktop/examples/` (they ship with the `paperpulp-desktop` crate).

In `instrument_bench`, it's three minutes to noon and nothing happens until you flip the tempting **HI** switch. Messages from Engineering, Accounting, and the plant floor walk you through backing off, resetting a gauge, and acknowledging alarms. Resize the window at any point and watch the entire desk fold cleanly.

---

## Use It in Your Program

```sh
cargo add paperpulp
```

The `paperpulp` crate is the front door: the whole core plus the desktop window host, with `use paperpulp::prelude::*;` and `paperpulp::show("Title", desk)`. Embedding PaperPulp in a renderer or window of your own instead? Depend on `paperpulp-core` (and `paperpulp-wgpu`, the ready-made wgpu renderer) directly.

### Custom Triangle Pieces (`hello_triangles.rs`)
Built-in pieces cover switches, buttons, gauges, plotters, meters, books, and logs. Writing your own vector piece takes five methods on `Piece`:

```rust
use paperpulp::{
    Answer, Canvas, Desk, DesktopApp, Event, Fold, Piece, Plaid, Rect, Sett, Spot, Theme, Touch, Vec2, Vertex,
};

const TRI: Spot = Spot::from_fractions(0.08, 0.46, 0.32, 0.46);
const ANGLE: Spot = Spot::from_fractions(0.60, 0.46, 0.32, 0.46);
const YELLOW: [f32; 3] = [0.98, 0.70, 0.04];
const BLUE: [f32; 3] = [0.02, 0.10, 0.52];

struct Pennants;

impl Piece for Pennants {
    fn title(&self) -> &str { "Tri & Angle" }
    fn size_hint(&self, fold: Fold) -> Vec2 {
        match fold {
            Fold::Open => Vec2::new(420.0, 300.0),
            Fold::Compact => Vec2::new(240.0, 150.0),
            Fold::Spine => Vec2::new(34.0, 34.0),
            Fold::Pip => Vec2::new(10.0, 10.0),
        }
    }
    fn input(&mut self, _ev: &Event, _rect: Rect, _fold: Fold) -> Touch { Touch::NONE }
    fn step(&mut self, _dt: f32) {}
    fn draw(&self, c: &mut dyn Canvas, rect: Rect, _fold: Fold, theme: &Theme) {
        c.fill_rounded_rect(rect, theme.radius, theme.sheet);
        pennant(c, TRI.within(rect), true, Plaid::from_palette(Sett::Royal, YELLOW, BLUE, BLUE));
        pennant(c, ANGLE.within(rect), false, Plaid::from_palette(Sett::Gingham, BLUE, YELLOW, YELLOW));
    }
}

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

---

## Core Building Blocks

### Talking Pieces (`say`, `think`, `ask`) & Dialogue Recall
| Call | What it does |
|---|---|
| `desk.say(who, "text")` | A speech bubble (6 s default). |
| `desk.think(who, "text")` | A thought cloud for hints, musings, and notes. |
| `desk.ask(who, "text", &[("Label", "id"), ...])` | A question bubble with a `★` radial choice menu (`bubble.answer()` → `Some(Answer::Choice(id))`; never picks a default for you). |
| `.for_secs(3.0)` / `.until_clicked()` | Controls how long a bubble stays up. |
| `` "Like this:\n`let x = 1;`" `` | Lines wrapped in backticks render in monospace code style. |
| `desk.voice()` | Thread-safe handle (`Clone + Send`) for speaking from background threads and waking a sleeping window. |
| `desk.add_what_button()` | Adds the animated hand-to-ear button that opens a hardcover two-page dialogue logbook (with **Save `.txt`**, **Copy**, **Clear**, and page turns). |
| `desk.dialogue_log_book("Event Log")` | Exports the full recorded dialogue log as a standard `Book` piece (great for debugging and user reports). |

Bubbles are kept to four lines (longer messages fold into an expandable yellow **…** badge), stay clear of their speaker and active alarms, glide rather than jump, and can be dragged anywhere. Opening any speaker's `★` star menu also tucks a translucent slip underneath showing up to 3 messages spoken by that piece within the last 24 hours.

### Gauges, Plotters & Hardware Controls
```rust
let psi = Var::new(110.0);
let boiler = DialGauge::new("Boiler #2 Pressure", psi.clone())
    .with_range(0.0, 200.0, "PSI")
    .with_operating(90.0..=130.0) // green band: drawn only because you asked for it
    .with_safety_high(150.0)      // past this: flashing 2 Hz latched alarm, dial grows
    .with_stale_after(30.0)       // blinks OFF and shrinks needle if updates stop
    .with_min_max()
    .with_ghosts(5.0, 3);         // ghost needle every 5 s, three shown
let watch = boiler.watch();       // keep inspecting state & operator actions after adding
desk.add(boiler);
```

Also included: `RotaryChart` (clockwise paper disc + unrolled strip + `★ → Save → Values/Chart`), `Oscilloscope`, `XyPlotter`, horizontal & vertical `Sparkline`, `BarMeter`, reflective LCD & Amber/Green LED `DigitalReadout`, `CabinProgress` (`Auto`, `Cabin`, `Ring`, `Horizontal`, `Vertical`), `WaferSwitch`, `GuardSwitch`, and `LockoutSwitch`.

### Books, Notebooks, Bookmarks & Saving
- `Book` lays out fixed-size two-page spreads once and folds to a titled spine on a `Shelf`; `Notebook` provides spiral-bound left/right/top layouts.
- Both include `★ → Save .txt` and `Copy` (via the shared inline `SaveSheet` filename prompt, strictly confined to the target save directory).
- Every `Book` displays a clickable crimson silk **bookmark ribbon** at the spine gutter (and a ribbon tail on shelf spines) to jump back to the last-closed spread. Bookmarks default to session-only (`BookmarkStore::in_memory()`) and can opt into user-isolated, app-specific persistence (`BookmarkStore::for_current_app()` / `BookmarkStore::user_app("my-app")`) stored with hashed titles and owner-only `0600`/`0700` permissions.

### Teleprinter, File Drops & Clipboard
- **Teleprinter:** `let mut out = printer.handle(); writeln!(out, "boiler #2 {psi:6.1} psi")?;` writes from any thread onto 80-column greenbar paper (up to 1 MiB kept) with **Copy**, **Save .txt**, **Reset**, **Size** and **WRAP** in its star menu, a ▶ / ⏸ in its header (click or Space: pause where you are, or play on; paused it counts the lines that arrived, "⏸ 1220"), and run marks (`handle.mark("$ cargo build")`; `handle.copy_last_run()` copies from the last one). It prints at the reader's text size: a narrow card shows the paper's left part with long rows fading at the edge (or re-wrapped, with WRAP on). Click it and, for three minutes or until you click elsewhere, it asks the desk for room to show all its columns, the way an alarm does (bubbles dodge it) but without the alarm. On a card too narrow to read upright (under 16 columns) but tall enough to show three times as much sideways, the paper turns a quarter clockwise, reading top to bottom like the spines, newest line on the left. Folded flat, its newest text streams along the spine like ticker tape.
- **InTray:** `InTray::new("Paper").accept(&["pdf", "txt"])` accepts dragged files from the OS file manager without making users type paths. Wrong file kinds bounce off with a brief note.
- **Clipboard:** Uses the system clipboard by default (`clipboard` feature); if unavailable, falls back safely to an exclusive owner-only (`0600`) temporary file and reports its path.

### Glyph Keyboards
`Keyboard` is a keyboard of glyphs, the wordless settings screen pumpkin patch and tinsel each grew, made general. You say what keys *mean*; it draws them:

```rust
let board = Keyboard::ansi("Patch keys")
    .toggle('1', "Jack", jack_on)                  // on / off (lit while on)
    .knob('W', "Shape", shape)                     // the W-S-X column is one setting:
        .top("Tall", 1.5).bottom("Squat", 0.55)    //   W heads for Tall, X for Squat,
        .home(0.85).glyph(pumpkin)                 //   S snaps home; each key draws the glyph at its value
    .toggle('N', "Night", night).glyph(jack_o_lantern) // your own glyph; it may animate
    .cycle('G', "Wind", wind, &[0.0, 0.25, 0.5, 0.75, 1.0]) // one key round a series (Shift + G steps back)
    .pair('H', 'J', "Rain", rain).left("Dry", 0.0).right("Downpour", 10.0) // two neighbours, a bar along their feet
    .cycle('M', "Moon", moon, &[0.0, 0.5, 1.0]).glyphs([new_moon, half_moon, full_moon]) // a look per step
    .cap('T', "Faster", "faster")                  // a command for the app (KeyboardHandle::take)
    .standard_exits()                              // Esc: put everything back; Delete: fresh; Enter: keep
    .opens_with('`');
desk.set_keyboard(board);                          // floats over the dimmed desk when opened
```

- **Show the ends.** A knob's top and bottom keys draw its glyph *at* their ends and its home key the live value, so what a key does is visible before it's pressed. Above each knob's column sits tinsel's meter: one tick per step, the default standing taller, only the current step lit. The ends are named in code, never implied by a range's order.
- **Outlines are gauges.** A cycle key's outline glows clockwise from the top centre as far as the value's place in its series (half way: the right half); a lit toggle glows all the way round. A knob's three keys (and its meter, a tab on top) are joined by narrow necks, like two kissing rounded rectangles, as are a pair's two keys, whose neck sits on the floor so the bar's bead slides straight through; the whole figure's outline brightens when any of them is pressed.
- **Keys by position** (`KeyPos`, US-layout names): `knob('Q', …)` is the column left of W on any layout. While a board is open (or engaged, as a piece on the desk) a real key presses its cap, and the character it would have typed is dropped.
- **Glyphs:** any of PaperPulp's (`glyph::save`), or `fn(&mut dyn Canvas, &GlyphCtx, value) -> Option<f32>`, which returns how soon it wants another frame (`None` = still). Still keys cost nothing; Reduce motion freezes their clock.
- **Wordless, never nameless:** hover a key (or press it) for its name in a small bubble; Read aloud speaks presses ("Leaves, More leaves: 9").
- `Keyboard::ansi` draws every key (waiting ones answer with a dull pulse); `Keyboard::iso` is the European shape (L-shaped Enter, extra key by left Shift), bound by the same physical places; `Keyboard::grid(title, cols)` is a macro pad of just the bound keys. It replaces `KeyDeck`.

### Keyboard Navigation
| Key | With the focus ring on a piece | Once a piece is engaged (Enter / click) |
|---|---|---|
| `Tab`, `Shift+Tab` | Moves between desk pieces, pocket tabs, and speech bubbles | Releases piece and moves on |
| Arrow keys | Moves the focus ring in that direction | Steers the piece (turns pages, steps sliders/dials/numbers, walks `★` menu petals) |
| `Space`, `Enter` | Clicks or opens tabs/questions; `Enter` engages controls | `Enter` releases numbers, sliders, or dials |
| `+` / `−` | Nudges focused numeric/dial controls one step | Same |
| `PageUp`, `PageDown`, `Home`, `End` | Pages books, notebooks, and teleprinter | Ten-step / end-to-end jump on sliders & dials |
| `Escape` | Clears focus / closes active sheet or logbook | Releases the piece |
| `1` … `9`, `0` | In an open `★` menu: picks that petal (its number sits large and quiet behind the label) | Same |
| `Cmd+,` / `Ctrl+,` | Opens or closes the reader's preferences | Same |
| `Cmd+Shift+R` / `Ctrl+Shift+R` | Reads the focused piece aloud (a book reads on from the open page to the end, the teleprinter its last run); again to stop | Same |

### Accessibility, Read Aloud & Reader Preferences
Triangles carry no meaning, so every piece also **describes itself in words**: "Boiler #2 Pressure, alarm, not acknowledged, 163 PSI, gauge". Two things use that description:

- **Screen readers** (VoiceOver, Narrator, Orca) see the desk through [AccessKit](https://accesskit.dev): every piece, nested columns as groups, pockets, bubbles. Folded pieces keep their full description, so folding is invisible to a listener. Screen-reader actions press the same keys a keyboard user would. Bubbles and alarms are announced, and alarms interrupt. Default feature `accessibility` in `paperpulp-desktop`.
- **Read aloud** speaks bubbles as they appear ("Fred, in Accounting, asks: extra boiler? Answers: 1, Yes. 2, No.") in the system's own voice: `say` on macOS, `spd-say` or `espeak-ng` on Linux and the Pi (`sudo apt install speech-dispatcher`), SAPI on Windows. Nothing is bundled. With no voice installed you get a short notice, never a crash, and Read aloud steps aside while a screen reader is listening.

The **⚙ tab** on the left edge (or `Cmd/Ctrl+,`) opens the reader's preferences: Read aloud and which kinds it reads (says, thinks, asks, alarms), speech rate, text size, how long bubbles stay (short, normal, long, until clicked), and **Reduce motion** (no breathing or springs, and alarms glow steadily instead of flashing). They belong to the *person*, not the app: one private file shared by every PaperPulp app. A kiosk can hide the tab with `DesktopApp::without_prefs_tab()`, but the shortcut always works, so an app can't lock a reader out of their own settings. Your own pieces join in by overriding `Piece::describe`.

### One Type Scale, Sized by the Reader
Every piece draws its words at one of five sizes from `paperpulp_core::text_size`, fixed ratios of a 12 px body:

| `TEXT_TINY` | `TEXT_SMALL` | `TEXT_NORMAL` | `TEXT_LARGE` | `TEXT_HUGE` |
|---|---|---|---|---|
| 0.66× | 0.8× | 1× (12 px) | 1.2× | 1.5× |
| text the reader can spare (unused by default) | units, captions, chart ticks | labels, values, menus, pages | titles, button words | headlines |

The **reader** chooses how big that is, not the app: `Cmd/Ctrl +` and `−` (or Text size in the ⚙ preferences) run the
body from 6 px (small low-resolution screens) to 30 px, saved for every PaperPulp app. Star menus grow with it.
Instrument faces are the exception: a gauge's digits and OFF flag stay sized to the dial (`text_size::instrument`),
and the gauge's own **DIGITAL** petal is the way to bigger digits. Your own pieces should use the same five sizes.

Pieces make room for bigger text rather than squeezing it: each says how much of it is words (`Piece::wordiness`, 1 by default; gauges and plots about 0.2, since only their title row needs to grow), the layout scales what it asks for accordingly, and when the window can't give that much, pieces fold (Open → Compact → spine) instead of shrinking their words. A piece alone on the desk never folds below its 1× size. Columns keep one width. A `RockerSwitch` widens to fit its marks (keep them to 1 to 5 characters; a debug build says so once if not), and headers with a readout stack "59" over "PSI" and then trim the title ("Chart…") before anything collides.

`PAPERPULP_FRAME_METER=1` (or `DesktopApp::with_frame_meter()`) draws the effort meter: a thin bar along the window's bottom edge, how much of each frame's time the work takes (layout, drawing, upload; not the waits for the display), green to amber to red at the budget, dim while the app rests. `Desk::frame_load()` gives the number, to show anywhere (on a key, as tinsel does on its space bar).

`PAPERPULP_SNAPSHOT_KEYS="`qqn"` presses keys first (by where they sit on a US keyboard; a capital is Shift + that key) for pictures of keyboard-driven screens. `PAPERPULP_SNAPSHOT=shot.png` draws your app once into a PNG without opening a window (for README pictures);
`PAPERPULP_TEXT_SCALE=2` with it shows how the layout holds up at another text size.

### Fonts, Fallback Scripts & Emoji
PaperPulp bundles Atkinson Hyperlegible Next and Atkinson Hyperlegible Mono. Missing characters (symbols, CJK, emoji) fall back in registration order:

```rust
desk.text.add_fallback_file("/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf")?;
// Or register common OS symbol / CJK / emoji fonts in one call:
DesktopApp::new("My app", desk).with_system_fonts().run()?;
```

---

## Install & Platform Notes

Install Rust via **rustup**: <https://www.rust-lang.org/tools/install>
- **Linux:** install a C linker if needed (e.g. `sudo apt install build-essential`). Note: on Wayland desktops, `winit` does not yet deliver OS file drops, so pass `PAPERPULP_X11=1` (or `DesktopApp::with_x11()`) if you use `InTray` drag-and-drop.
- **macOS & Windows:** works out of the box once Rust (and Visual Studio C++ build tools on Windows) are installed.

### Low-Power & Single-Board Hardware (Raspberry Pi 4 / 5)
Because PaperPulp sleeps when idle and caps animations, it runs well on Vulkan-capable SBCs:
- **Pi 5 (tested on 64-bit Raspberry Pi OS Trixie, 2560 × 1440):** install `mesa-vulkan-drivers`, enable Wayland in `raspi-config`, and run `cargo run --release --example bookshelf` as a normal user (in `video`/`render` groups).
- **Pi 4 (expected to work, Vulkan 1.2):** try 1080p with `PAPERPULP_MSAA=1` (disables edge smoothing) and `PAPERPULP_MAX_FPS=30`.
- **Pi 3 and older:** not supported (no Vulkan driver for `wgpu`).
- Use `bash tools/pi_check.sh` to benchmark examples sequentially.

### WebAssembly
**Planned, not yet working.** `paperpulp-core` already uses [`web-time`](https://crates.io/crates/web-time) and bundles its fonts. What remains is a thin `paperpulp-web` host crate (winit web backend + wgpu on WebGPU/WebGL2 + `<canvas>` + [trunk](https://trunkrs.dev)). Contributions welcome.

---

## Workspace

| Crate | What it does |
|---|---|
| `paperpulp` | The front door: everything in `paperpulp-core` plus the desktop host, one dependency. |
| `paperpulp-core` | Pieces, folding layout, text, bubbles, 40 stock glyphs, bookmark/save helpers, and the triangle canvas. Zero GPU/window dependencies; testable headless. |
| `paperpulp-wgpu` | Renders a frame's triangles with `wgpu`. |
| `paperpulp-desktop` | `winit` window host with a sleeping event loop, clipboard integration, and `prelude::*` + `show()`. |

See [DESIGN.md](https://github.com/cancellogic/paperpulp/blob/HEAD/DESIGN.md) for the guiding design rules (fold instead of scroll; instruments behave like real gear; out-of-range readings must be impossible to miss; no assumed answers) and [HANDOFF.md](https://github.com/cancellogic/paperpulp/blob/HEAD/HANDOFF.md) for the development log.

### Shipping on Windows

Rust programs are console programs by default, so a release `.exe` started from the desktop opens a black console
window behind the app. Put this line at the very top of your app's `main.rs` (every example has it):

```rust
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
```

Debug builds keep the console, so panics and log lines still show while you develop.

**Resizing.** Whether a window's layout flows live while you drag its edge is a Windows setting, not the app's. With
"Show window contents while dragging" on (Performance Options, part of "Adjust for best appearance"), PaperPulp
re-lays out continuously, as on macOS and the Pi. With it off ("Adjust for best performance", which some remote
access tools and updates also choose), Windows drags only an outline and the app lays out once, when you let go.
To check it: Win+R, `SystemPropertiesPerformance`. (Checked on a real PC: fluid with it on.)

## License

PaperPulp is released under the [MIT License](https://github.com/cancellogic/paperpulp/blob/HEAD/LICENSE).

The bundled fonts, Atkinson Hyperlegible Next and Atkinson Hyperlegible Mono, are **not** MIT—they are licensed under the SIL Open Font License 1.1; see [`crates/paperpulp-core/assets/fonts/OFL.txt`](https://github.com/cancellogic/paperpulp/blob/HEAD/crates/paperpulp-core/assets/fonts/OFL.txt).
