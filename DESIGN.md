# PaperPulp (`paperpulp`) — Design & Architecture

**A tactile, paper-folding, zero-bloat vector UI primitive kit for Rust.**

PaperPulp grew out of `tinsel`'s `src/pulp/` interface. It is **not** a general-purpose CSS/form framework like Slint, Iced, or Dioxus, and it is **not** a gray developer-inspector overlay like `egui`. It occupies a focused niche: **owned, carefully drawn analogue instruments on a non-overlapping paper desk**, rendered as plain triangles with zero runtime takeover.

---

## 1. Core Design Principles

1. **"Touch Wins" — Next-Frame Responsiveness**
   - Every frame runs strictly in order: `events -> input (immediate mutation) -> app reacts -> physics step(dt) -> draw -> present`.
   - Animations are **interruptible physics** (`Spring`, `Detent`) or **non-blocking flourishes** (`Impulse`), never locked timeline tweens that finish "playing out" before accepting the next touch.
   - When grabbed, controls track 1:1 with zero latency; when released, springs settle smoothly into detents.

2. **Paper Mechanics — Survive Weird & Scrunched Windows**
   - Real paper doesn't spawn overlapping modal windows on top of your work or hide behind double scrollbars when space gets tight—**paper folds and tucks**.
   - **Accordion**: Sibling leaves automatically fold down into tactile **spines** (icon + live color/needle pip) as the window narrows or flattens. Touching a spine unfolds it on the next frame while folding a quiet neighbor.
   - **Pocket Folder**: Secondary sheets tuck into edge pockets with visible folder tabs. Pulling a pocket open claims **empty desk space beside the active view first**—never overlapping unless the window is truly cramped.
   - **Widget Folding LOD (`Fold`)**: Every instrument adapts across 4 states based on the rectangle it actually receives: `Open -> Compact -> Spine -> Pip`. Even a 12px × 1200px ribbon degrades gracefully to live status pips without overlapping triangles or panics.
   - **Empty-Desk-First Popups**: `Popup::text(...)` docks into open space or a clean banner edge unless explicitly modal.

3. **Zero Runtime Takeover & Multiplatform by Construction**
   - `paperpulp-core` depends **only** on `lyon`, `ttf-parser`, `bytemuck`, and `std` (zero GPU or OS windowing deps).
   - Any host implementing the tiny `PulpHost` trait works automatically: normal desktop (`paperpulp-desktop`), an existing `wgpu` live canvas (`paperpulp-wgpu`), foreign native windows (XScreenSaver XID, Windows `/p` child HWND), Raspberry Pi fullscreen, or headless CPU raster (`testkit`).

4. **Built-in Crisp Vector Text + Wordless Craft**
   - Uses `ttf-parser` -> `lyon::tessellation::FillTessellator` with a per-glyph mesh cache (zero texture atlases, zero extra shaders, razor-sharp inside magnifying `Loupe`s, works in headless CPU raster).
   - Ships unmodified **Atkinson Hyperlegible Next** (`Font::Ui`) and **Atkinson Hyperlegible Mono** (`Font::Mono`) under **SIL OFL 1.1** behind default Cargo features (`font-ui`, `font-mono`), plus one-line loading for any external `.ttf`/`.otf` such as **Fira Code**.

5. **Headless Deterministic Testing as a First-Class Feature**
   - Built-in CPU rasterizer (`testkit`) and scrunch/key-mash fuzz harness verify zero NaNs, zero panics, and zero unintended overlap across extreme aspect ratios (`1280×800`, `2560×300`, `240×1000`, `160×120`, `1200×12`) in plain `cargo test` with no display.

6. **Instruments Do What the Real One Does (Function Over Costume)**
   - If PaperPulp offers an instrument, it carries the functions that make the real instrument useful, not just its look. A few faithful instruments beat dozens of pretty displays. See §8.

---

## 2. Crate Architecture

```text
paperpulp/
├── crates/
│   ├── paperpulp-core/      # Headless core: geom, motion, oklch, canvas, text, desk, pieces, seeds, testkit
│   ├── paperpulp-wgpu/      # Thin 1-pipeline wgpu renderer + scissor batches (OverlayHost for existing apps)
│   └── paperpulp-desktop/   # Batteries-included winit + wgpu DesktopHost + foreign-window escape hatch
│       └── examples/        # The demos, shipped with the crate (instrument_bench, cargo_cult, glyph_keys, …)
└── docs/images/             # README pictures
```

---

## 3. Extraction Map from `tinsel/src/pulp/`

| Tinsel Module | PaperPulp Destination | Notes |
|---|---|---|
| `oklch.rs` | `paperpulp-core::oklch` | Ported cleanly with full unit tests |
| `palette.rs` | `paperpulp-core::widgets::{dial, slider, wheel, lanes, loupe, tint_disc}` | Decoupled from `GpuVertex` -> `Canvas`; adds `Fold` tiers |
| `seeds.rs` + `mod.rs` | `paperpulp-core::seeds` | Generic `ParamSpec` + `Store` + comment-preserving save/load |
| `keybox.rs` | `paperpulp-core::widgets::keyboard` | `Keyboard`: tinsel's / pumpkin patch's grammar (toggles, column knobs, exits) by physical position, glyph caps |
| `designer.rs` / `tuner.rs` mechanics | `paperpulp-core::motion` & `drag` | Interruptible `Spring`/`Flight`, `DragDrop<T>` with snap-back |
| `fuzz.rs` + `mirror.rs` | `paperpulp-core::testkit` | Headless CPU rasterizer + scrunch/fuzz verification |
| Domain screens (`barber`, `tailor`, `temper`, `sitter`, `loom`, `picker`) | Remain in `tinsel` | `tinsel` consumes `paperpulp-core` + `paperpulp-wgpu` |

---

## 4. Roadmap & Milestones

- **Milestone 1 (Core Foundation)**: `paperpulp-core` workspace, `geom`, `motion` (`Spring`/`Detent`/`Impulse`), `oklch`, `canvas` (`lyon` Fill + Stroke + rounded rects + scissor clip batches), `text` (`ttf-parser` -> `lyon` glyph cache with Atkinson Hyperlegible Next & Mono + custom `.ttf` loader), `testkit` CPU rasterizer.
- **Milestone 2 (Paper Layout & Analogue Pieces)**: `Piece` trait + `Fold`, `Desk`, `Accordion`, `Pocket`, `Popup`, and first core instruments (`Dial`, `Slider`, `ColorWheel`, `Button`, `Label`), verified by headless `scrunch_fuzz` across extreme window geometries.
- **Milestone 3 (Live GPU & Desktop Hosts)**: `paperpulp-wgpu` (`OverlayHost`, `desired_maximum_frame_latency = 1`, MSAA, scissor batching), `paperpulp-desktop` (`DesktopHost` on `winit`), and interactive `scrunch_bench` example.
- **Milestone 4 (Full Tinsel Parity & Extraction)**: `KeyDeck`, `Loupe`, `Lanes`, `DragDrop<T>`, generic `seeds` persistence, and optional `tinsel` integration proof.

---

- **Milestone 5 (`paperpulp-programmer` — Visual Interface Builder -> Rust Code)**:
  - Built in `paperpulp` itself (dogfooding the library!):
    - **Instrument Pocket**: drag-and-drop palette (`Dial`, `Slider`, `ColorWheel`, `LightnessLanes`, `KeyDeck`, `Button`, `Popup`) powered by `paperpulp-core::DragDrop`.
    - **Live Scrunchable Preview Desk**: resize the live preview box from 1280×800 down to 160×120 *while designing* to see exact Accordion & Pocket folding behavior and `Ctrl+`/`Ctrl-` low-vision text scaling.
    - **Inspector Pocket**: edit titles, step counts, default values, and `seeds::ParamSpec` names.
    - **Clean Rust Codegen**: emits plain, idiomatic Rust (`let mut desk = Desk::new(); ...` + `ParamSpec` table)—no hidden runtime DSL, no macros, directly copy-pasteable or writable to a `.rs` file.

---

## 7. Low-Vision Readability (`Ctrl+` / `Ctrl-` / `Ctrl+0`)

Because PaperPulp bundles Braille Institute's **Atkinson Hyperlegible** fonts and renders them as resolution-independent `lyon` vector triangles:
- `Ctrl+` / `Cmd+` (or `Ctrl+ScrollUp`) scales all readable text up immediately on the next frame (up to 250%).
- `Ctrl-` / `Cmd-` scales down (to 75%), and `Ctrl+0` / `Cmd+0` resets to 100%.
- Popups and layout margins adapt automatically without bitmap blurriness or overlap.

---

## 8. Instruments: Function Over Costume

### 8.1 The rule
A real instrument earns its place by what it lets you *learn or catch*. PaperPulp instruments copy that.

- **Test for any feature:** does it change what the user can learn from the signal, or how quickly they catch trouble? If yes, it belongs. If it only imitates the look (extra fade steps, flourish animations), keep it cheap or leave it out.
- **Few, deliberate instruments.** No catalogue of dozens. Each one should be easy to code against (a few builder calls) and give real functionality for that small effort.
- **A few well-placed hub menus** carry the controls a real front panel would have. Presets, like real selector switches, beat fiddly continuous controls.

### 8.1a Where the GUI ends
**PaperPulp presents values and alerts on them; the app knows where values come from.**
- *In:* showing a value, history or state well, and making trouble impossible to miss (faces, scales,
  operating/safety bands, latched alarms, chart paper and zoom, digital readouts).
- *Out:* anything that needs knowledge of the signal's source (hardware, wiring, capture, protocols,
  decoding, heavy signal processing). That belongs to the app or a separate instrument package.
- Build instruments the maintainer actually uses; ones designed blind tend to come out wrong.

### 8.1b Pieces can talk (speech and thought bubbles)
- Three verbs: `desk.say(piece, text)`, `desk.think(piece, text)`, `desk.ask(piece, text, &[(label, id)])`;
  `desk.voice()` is a thread-safe handle with the same three for other threads.
  Statements last 6 s by default (`.for_secs`, `.until_clicked`). A speaker's bubbles chain as linked balloons.
- Questions: `.choices(&[(label, id)])` shows a **star** (PaperPulp's one sign for "there's a menu here"); clicking
  the bubble opens the choices as a radial menu, so no big OK/Cancel buttons. Answers arrive on the `Bubble` handle as
  `Choice(id)`, `Clicked`, `Dismissed` or `TimedOut`. **No default answer**: closing the menu answers nothing, and a
  timed question reports `TimedOut`, never a guess.
- Bubbles overlap by nature, so they follow rules: never cover their speaker, an *urgent* (alarming) piece, or the
  popup banner; prefer not to cover other speakers (ambiguity); if there's no legal spot, wait unshown and
  unexpired. Planned: overflow to the teleprinter.
- Bubbles prefer *calm* space (few layers of drawing underneath, judged from last frame's mesh), float rather than
  jump (gliding, or fading out and back when the path would cross forbidden ground), are idempotent (`say` is safe
  every frame), wake a sleeping desk from any thread, and show at most four lines: more text ends in a yellow "..."
  badge, and clicking it unrolls the whole message (growing smoothly, never vanishing for lack of room).
- Thought (cloud, trailing puffs) is for musings and suspicions; speech (tail) is for statements.
- A line wrapped in backticks is drawn as code (mono, spaces kept, code lines share a left edge), so pieces can
  teach their own API. Bubbles also try not to hide compact controls; a bubble that says "press Reset" must not sit on it.
- **Hands on.** Bubbles act on *release*, like buttons. Press and move more than 8 px and it's a drag instead: the chain
  follows the pointer and stays where it's dropped (*pinned*). The order of authority is **alarms > the user > our
  guess**: automatic placement never moves a pinned chain, but an alarm (or a resize that pushes it out of the window)
  nudges it to the nearest clear spot, and it glides back to the user's spot when that clears. A chain away from its
  speaker trails a *straw*: a short opaque taper, then a two-tone hairline at 25 % opacity, so whatever it crosses
  stays readable. Holding a statement pauses its clock; dropping it restarts it.
- Speakers: a piece (`usize` from `add`), a pocket (`PocketId` from `add_pocket`), or `Speaker::InPocket(pocket, i)`.
  A piece inside a *closed* pocket speaks through the pocket's tab, so its words are never lost behind the folder.

### 8.2 Leaning into PaperPulp's advantages
- **Everything is vector (lyon triangles).** Zoom is honest: you see the data's resolution, never blurry pixels. Graticules, scales and traces stay crisp at any size or DPI. Prefer *transforming* data (e.g. unrolling a chart wedge into an XY strip) over magnifying pixels.
- **Folds are status displays.** Every instrument must say something useful at every fold: `Open` = full panel, `Compact` = essentials, `Spine` = live mini value, `Pip` = status/alarm lamp. A real panel has both the big display and the lamp you see from across the room.
- **Behaviour is testable headlessly.** "The trigger holds the waveform still", "the alarm latches", "ink rides the paper" should be `cargo test` assertions via `testkit`, not hopes.

### 8.3 The shared instrument contract (proposed — build once, before the next instrument)
Every instrument draws on the same small set of parts:

| Part | Rule |
|---|---|
| **Feed** | Values in engineering units, stored **raw** (never clamped at ingest). Time-stamped where history matters (`ChartVar`); last-N where it doesn't. |
| **Range & units** | Display range is separate from storage, so rescaling ("fit to data", presets) never loses data. |
| **Bands** | Optional *operating* range and *safety* limits, low and/or high, in engineering units. Convention borrowed from aircraft instrument markings: green = normal operating, yellow = caution, red line = limit. |
| **Alarm** | See §8.4. |
| **Hub menu** | One radial menu per instrument, opened from a star on its hub or face: speed/timebase, range, history, readout, etc. |
| **Readout** | A digital latest value is always available alongside the analogue face. |
| **Pacing** | Instruments redraw at full rate when their data changes (wake on data). *Hints* (breathing) run at 6 fps and freeze when the window is unfocused. *Alarms* never pause. |

### 8.4 Out of range must be impossible to miss
- **Out of the operating range:** caution styling (yellow band reached, readout tinted).
- **Beyond a safety limit:** the whole instrument changes state, at every fold, including `Pip`. Use **colour plus shape plus motion plus text**, never colour alone (colour-blind safe): red hatched band, a pulsing rim at a calm, steady rate, and the readout replaced by e.g. `HIGH 132 PSI`.
- **Latch it.** Like a real annunciator or the maximum-reading pointer on a pressure gauge, an excursion stays shown, with its peak and time, until the user acknowledges it, even if the value has since recovered. Trouble that happened while nobody was looking must still be visible.
- **Hysteresis** on every band edge, so a value sitting on a limit doesn't flicker.
- Alarms ignore focus/idle pacing; they are the one thing allowed to keep the desk awake.

### 8.5 Instrument set and their must-have functions
- **Chart recorder** (one time record `ChartVar`, drawn as rotary disc or XY strip): clockwise paper, pen-up gaps, speed presets, history (turns/days) retained, rescale, latest-value readout, drag-to-unroll zoom (5/60 wedge on click), quick "O" = whole series.
- **Oscilloscope:** **trigger** first (level, rising/falling edge, auto/normal/single-shot): it's what makes a repeating waveform stand still. Then time/div, volts/div, cursors, measurements (peak-to-peak, frequency, mean). Today's scrolling display becomes "roll mode".
- **Multimeter readout:** large digits, auto/manual range, hold, min/max/average recording, relative (zero) mode.
- **Spectrum view:** FFT with window choice, averaging, peak hold, peak marker readout, linear/log scale.
- **Dial gauges** (tachometer, pressure, temperature, fuel): the bands and alarms of §8.4, plus a maximum-reading tell-tale pointer.
- *Candidate, undecided:* seismograph/helicorder (same time record, drawn as stacked rows; verify real behaviour before building).
- *Check against §8.1a:* the oscilloscope trigger (borderline: it exists to hold the display steady) and
  the spectrum FFT (signal processing, so likely the app's job, with PaperPulp drawing supplied bins).
- *Out of scope (decided 2026-12-15):* **logic analyzer.** Its value is capture and decoding, both outside
  the GUI; the maintainer doesn't use one, so its design would be guesswork.

### 8.6 Known gaps in today's code against this section
- ~~`DialGauge` single one-sided colour-only zone~~ **Done 2026-12-15:** engineering units; optional operating
  range (green) and low/high safety limits (hatched red), yellow between; 2 % hysteresis; annunciator-style latch
  (2 Hz flash → acknowledge via hub-star menu only, never a stray tap → steady red until recovered); rim black / hazard stripes / red; ghost
  needles `with_ghosts(interval, count)`; min/max pointers; trend `with_trend(TrendPer)`; app status word
  `with_status(Var<&'static str>)`; text fits itself (shrink, then trim, never trimming a number).
  Hub star → radial menu (acknowledge / reset min/max / Size: 3x digits under the needle). Needle colour never
  changes with state (DIGITAL/digital flip-flop label). An unacknowledged alarm springs the dial out to fill its card
  (title on a plate) *and* the card itself takes twice its share of the accordion and is never folded to a spine,
  until acknowledged. Framework hook: `Piece::layout_weight()` (default 1; >1 = more room + layout priority). Liveries: Classic, Black, White, Navy, Forest, Amber, Brown (band colours fixed; bands cased).
- ~~A piece cannot open the radial menu itself~~ **Done:** `Piece::take_radial_request()`; the desk polls the
  main accordion and pockets after input. `RadialTrigger` uses the same path (private mailboxes removed).
- `ChartVar` clamps readings to `0..=1` at ink time (rescale can't recover clipped data), and `set_period` wipes the paper. It needs storage in fixed time bins independent of display period.
- Wake-on-data (a waker in feeds) is not built; slow instruments currently cap at 1 frame/s.

---

## 5. Non-Goals

To stay small, fast, and distinct:
- No multiline rich-text editor, IME/RTL shaping, or virtualized tables.
- No CSS parser or custom UI DSL (pure Rust only).
- No async runtime requirement (`tokio` not required).
- No sprawling instrument catalogue: a few instruments with real functions (§8), not many costumes.
- No hardware capture, protocol decoding, or signal-source knowledge (§8.1a).

---

## 6. Licensing

- Rust code: **MIT**
- Bundled default fonts (`AtkinsonHyperlegibleNext.ttf`, `AtkinsonHyperlegibleMono.ttf`): **SIL Open Font License 1.1** (see `crates/paperpulp-core/assets/fonts/OFL.txt`). Unmodified originals; disable with `default-features = false`.


## 9. Paper instead of scrolling (book and notebook built; teleprinter planned)

PaperPulp's answer to "content longer than the card" is the one paper gives: **turn the page**. Each page is a fixed
layout that never reflows under the reader, page numbers are stable landmarks ("it's on page 3"), and turning is a
gesture with an end, which scrolling isn't. Three pieces:

- **Notebook:** one page in view, spiral-bound. The binding is part of the drawing and tells you which way pages turn:
  **left, right or top**. Top binding (a reporter's pad) flips pages up and over; side bindings turn sideways.
- **Book:** a two-page spread with a spine down the middle. Reading order decides which page is on the left.
- **Teleprinter:** a continuous paper roll for logs and `println!`-style output. New lines feed in at the bottom;
  older lines roll up and away. It *is* scrolling, but honest about it: a roll of paper (Reset for a clean sheet). A
  `pp_println!` macro and an optional `log` crate bridge feed it, and bubbles that overflow can land here.

**Binding follows reading direction; don't hard-code left.** Left binding is the convention for left-to-right
scripts. Arabic, Hebrew, Persian and Urdu books bind on the **right**, and so do traditional Chinese and Japanese
books set vertically (manga reads right to left). Plan: a `Binding { Left, Right, Top }` (a notebook can also take
`Bottom` for flip-charts) and a `ReadingDirection { Ltr, Rtl }` on the theme. A book's binding and page order derive
from the direction unless set explicitly, and "next page" gestures and keys (PgDn, arrows) mirror with it.

**Honest limit:** mirroring the binding is easy. Showing right-to-left *text* is not: the text engine has no
bidirectional layout or complex shaping yet (needed for Arabic joining, for example). Right binding will be there for
when the text side catches up, and for left-to-right content that a right-to-left reader's app may still show.

Settled with the user (2026-12-16):
- **A book page holds text (and emoji).** Very flat paper. **The page turn cheats:** fast and cheap, one or two
  in-between frames (the turning page squashes toward the spine and the next page unfolds from it), never a
  simulated curl.
- **Books shelve like books.** A book's `Fold::Spine` *is* a book spine: title running down it. A row of folded books
  in a `Shelf` layout is a bookshelf, with no new layout code needed.
- **Fonts and emoji are the app's choice, not ours;** our job is to make any font usable. That needs two things the
  text engine lacks today: a **fallback chain** (a glyph missing from the first font is looked up in the next, so an
  emoji font can sit behind Atkinson), and **colour glyphs**. Vector colour emoji (COLR tables) tessellate into our
  triangles like any outline. Bitmap emoji (Apple's sbix, Noto's CBDT) need an image primitive in the renderer.
- **An image primitive (textured quads) is the real stitch in time:** one addition unlocks bitmap emoji, photos, and
  previews of external documents. Today every pixel PaperPulp draws is a coloured triangle.

**PDF: read no, write maybe.** lyon covers only the path-filling slice of a PDF renderer. A reader also needs the file
parser, the content-stream interpreter, embedded font formats, image codecs, arbitrary clipping paths (we clip to
rectangles), shading and blending. Pure-Rust work exists (`hayro`; its `hayro-interpret` emits drawing commands to
an abstract device, so a PaperPulp device is conceivable later), but showing PDFs is not our job: **open them in
the system viewer or browser.** Writing PDF is different and cheap: a frame is already a list of coloured triangles,
so "print this panel" or "print today's chart paper" (real chart recorders print) would be a small exporter.

**Built (session 19):** `Book` (spread / single page / spine / dot) and `Notebook` (left, right or top binding, ruled,
coil drawn over the page) on a shared `pages` module. Pages are snapshots: laid out once, replayed after that
(`Canvas::mark` / `capture_since` / `rollback` / `replay`). Measured on x86 for a dense 27 KB book: first frame 17 ms
(paginates the whole book), every later frame 0.3 ms, against 15 ms if it were laid out each frame. While nothing moves
the desk draws no frames at all.

**Data entry in a notebook, cheapest first:**
1. **Tick boxes:** cheap, and as the user says, worth about one bit each. Fine for checklists, not for notes.
2. **Fill-in blanks:** a page template with labelled lines ("Pressure: ____"), each blank a small text field. Structured,
   easy to read back, and only the blank being typed in needs live drawing; the rest of the page stays a snapshot.
3. **Ink:** finger or stylus strokes stored as point lists, drawn as lyon strokes, and snapshotted when the pen lifts,
   so a written page costs the same as a printed one. Free-form, touch-panel friendly, and no keyboard needed on a Pi
   kiosk. Recognising what was written is the app's job, not ours: on-device recognisers take exactly this
   input (stroke point lists), and a multimodal model can read a rendered PNG of the page.
Recommendation: ink first (it fits paper best and suits touch panels), then fill-in blanks for structured logs.


## 10. Keyboard focus (built, session 22)

PaperPulp today routes keys only to pieces that ask for them (`wants_keyboard`, i.e. a text field that was clicked).
Proposal, from the user's sketch:

- **Focus is visible:** an accent ring around the focused piece (and a brighter spine for a folded one). Clicking a
  piece focuses it too. Focus is a desk-level `Option<PieceId>`, which is another reason to land `PieceId` first.
- **The focused piece gets first refusal of every key** (`Piece::key(&mut self, Key) -> bool`). A book takes Space
  (next page), Backspace (previous), PageUp/PageDown, Home/End; a button takes Space/Enter (press); a toggle flips.
- **Keys the piece refuses navigate:** arrows move focus *spatially* (to the nearest piece in that direction, using the
  laid-out rects, which works however the desk has folded) and Tab / Shift+Tab move in add order.
- **Enter "engages"** a piece that needs every key (a text field, a scrubber): while engaged, arrows belong to it, and
  Escape lets go. That is the user's "arrows move focus, Enter firms it up".
- **Why it matters beyond keyboards:** arrows + Enter + Escape is a d-pad. A Pi kiosk with four GPIO buttons, or a
  rotary encoder with a push switch, drives the whole UI with no mouse. It is also the foundation for screen readers.
- Settled: Space means "activate" everywhere; for a book, activating is turning the page. Arrows navigate until a
  piece is engaged (Enter or a click), then belong to it until Escape.
- As built: `Piece::key` (focus level), `wants_keyboard` (engaged level), `Desk::focus` / `set_focus`, a ring drawn
  just outside the focused piece, `piece::click_center` for "a key press is a click in the middle", and the radial
  wheel steered by arrows / Tab and picked with Enter / Space.
- Session 25 closed the gaps. The focus is a *place*, not just a `PieceId`: a path of leaf indices into the desk
  (through open nested Accordions; a column is a way in, never a stop), a pocket's tab, a path inside an open pocket,
  or a speech bubble. Tab / Shift+Tab walk them in that order, wrapping; arrows pick spatially among the same rects.
  Enter / Space on a pocket tab opens it; on a bubble they do what a click does. `Desk::focus()` still answers with a
  `PieceId` (the top-level piece holding the focus) for callers that only care about the desk. Engaged pieces inside
  pockets get their keys too. Numbers, sliders and dials share one key map (`piece::ValueKeys`, `Nudge`), so they
  can't drift apart: + / − nudge when focused; engaged, arrows step, PageUp / PageDown go ten, Home / End go to the
  ends, Escape / Enter / Tab let go.

## 16. Glyph keyboards, and "show the ends" (session 27)

- **Two apps, one grammar.** Pumpkin patch (unpublished, Windows) and tinsel both grew a wordless settings keyboard,
  with different keys but the same language: the number row toggles members of a set (cultivars, the cast); each
  letter column is a knob (one key steps one way, the home-row key resets, the third steps the other way); Escape,
  Delete and Enter are close-without-keeping, start-fresh, keep. `Keyboard` speaks that grammar directly
  (`toggle`, `knob`, `cap`, `standard_exits`); `KeyDeck` (a thin early extraction with text legends) is gone.
- **Show the ends (a standing rule).** Anything with a direction (knobs, steppers, sliders) shows on the control
  itself what it changes toward. Tinsel's code had the top key step *down*; pumpkin patch's aspect knob put tall
  on top: both readable only once learned. A knob's top and bottom keys draw its glyph at their end values and the
  home key the live value, so direction never needs a manual, whichever way the numbers run. Ends are
  named in code (`.top("Tall", 1.5).bottom("Squat", 0.55)`), not implied by a range's order; the names are also the
  keys' spoken names.
- **Positions, not characters.** `Event::KeyAt(KeyPos)` (US-layout names, from winit's physical key codes, never
  with Cmd / Ctrl / Alt) arrives just before the `Key`; a piece that takes it makes the desk drop that `Key`, so one
  press never acts twice. Only an engaged board (clicked) or the open overlay takes positions: the desk's own keys
  (Tab, number keys on star menus, Cmd+) are untouched otherwise. The overlay's opener is the app's choice
  (`opens_with`), with no default, and is ignored while someone is typing in a piece.
- **Meters (tinsel's).** Above each knob's column, in a slim gap the ANSI layout keeps between the number row and
  the letters: one tick per step, bottom end left, top end right; the default's tick taller; only the current step
  lit (a pointer, not a fill, so the default stays visible). On a grid board (no columns) the meter runs short
  along the home key's foot.
- **Outlines as gauges (27b).** `cycle(key, name, var, series)`: one key round a series, Shift + key backward (the
  layout's Shift keys are never bindable, so Shift is always free). The outline is the gauge: an LED stroke clockwise
  from the top centre over the value's *place in the series* (index / (n − 1), so {12, 20, 30, 60} lights quarters),
  wrapping back to plain at the start. Toggles are two-step cycles: lit = full ring (it replaced the accent-tinted
  rim). Shape, not just colour, so it reads without colour vision. This is the cure for tinsel's frame rate across
  F1-F4: one key.
- **One setting, one shape.** `pair(left, right, …)`: neighbours on one row (enforced), `.left` / `.right` ends,
  a bar along their feet (track, default tick, lit marker), no home key (want home: use a knob). Knobs and pairs are
  one figure: keys joined by necks (two kissing rounded rectangles: quarter-circle fillets of half the gap, a waist
  of 40 % of the key, narrower where staggered rows share less edge so openings stay clear of corners), rims left
  open across each neck; a pair's neck is floored (flush with the feet, 36 % of key height, its facing corners
  squared) so the bar's bead slides straight through; a column's meter is a rounded tab budding off its top key (ANSI), ticks inside. Any press
  brightens the whole figure's outline; joined keys don't shake on a refused press (it would tear the neck), their
  outline pulses instead. Grid boards join only keys that actually meet across one gap.
- **A look per step:** `.glyphs([a, b, c])` (fn items coerce to one fn-pointer type in an array), indexed by the
  cycle's place or the toggle's state; otherwise one glyph told the value.
- **Glyphs that may move.** A cap glyph is `fn(&mut dyn Canvas, &GlyphCtx, value) -> Option<f32>`: the value it
  shows, and how soon it wants another frame. Library glyphs (`fn(&mut dyn Canvas, &GlyphCtx)`) are accepted as
  still ones (`IntoCapGlyph`, two marker types so `.glyph(...)` takes either). With Reduce motion the board passes a
  frozen clock and ignores glyphs' frame requests.
- **Wordless on screen, never nameless:** every key has a name (hover bubble, a press's bubble with the new value,
  Read aloud, `describe`).
- **ISO (28).** `Keyboard::iso`: inverted-L Enter over two rows (`Slot.foot`; one outline from `ell_outline` +
  `rounded_corners`, face and glyph in the top part, clicks on either part), the key left of Enter on the home row
  (`Char('\\')`: the same physical code as US backslash), short left Shift with `KeyPos::IntlBackslash` beside it.
  Bindings are by place, so an app's `.knob('Q', …)` lands on the same key on either board. winit can't tell us
  which board is plugged in: the app (or its user) chooses.

## 18. Layout and labels, tidied (28)

- **One way to split a strip.** Rows and stacked columns now share `split_room` (spine first, then compact length
  for pieces promised room, then the rest by what each would like) and `share_room` (shave the ballooned, give to the
  folded). The column path used to scale everything together, which squeezed folded columns to 18–26 px dots
  beside a 461 px neighbour. A column claims as one: its widest piece's sizes, its strongest pull.
- **Marks, not initials.** A folded piece letters its spine with the mark its accordion picks (`Piece::set_mark`,
  `marks_for`): first letters, and where neighbours collide, word initials for several-word titles or a growing
  prefix ("Ch" / "Cl" for Check / Clippy, "LT" / "LP" for Lower Tank / Lower Pump), numbers only for ties. Only
  colliding marks grow. Pieces that letter their spine: Button, BarMeter, DialGauge, XyPlotter, Sparkline, Accordion.
- **The LED family.** The rocker's green bar now sits under the slide toggle's slot (and its small inline form) and
  as a pilot light under the lockout's lever well, following each one's spring. Not on the guard switch: its "on" is
  *armed*, a danger state, and a green go-light would say the opposite.

## 19. The stage (29)

- **`Stage`**, a piece of props in depth with a curtain: the first step toward the vaudeville (puppet, timeline and
  physics come after). A prop is a name, a drawing (`Fn(&mut dyn Canvas, &PropCtx)`, any glyph, animated with
  `.live()`), a place across (−1..1), a smooth depth (0 front .. 1 back) and a size (fractions of the opening's
  height). Building one: `Stage::new`, then `.prop(name, draw).at(across, depth).size(w, h)` per prop.
- **Depth** sets scale (1 → 0.55) and where the feet meet a raked floor; props sort back to front every frame.
  Q / E snap through `DEPTH_STOPS` (five), the wheel moves 0.04 a notch, a drag moves across and in depth together.
- **Shapes, not boxes:** each prop is captured (`canvas::capture`) every frame and replayed through its pose. The
  same triangles answer clicks (front-most prop whose triangles hold the point) and make the selection halo (the
  silhouette in accent colour, nudged to eight compass points, under the prop). Swelling the silhouette about its
  middle was tried first and pushed the glow off the far ends.
- **Bumps, fudged:** props within 0.08 depth whose boxes first overlap both get kicked (a loose spring each for a
  turn about the upright axis, drawn as cos-squash plus a slight skew, and a rock about the feet), opposite ways.
- **Curtain:** two drapes on a spring plus a scalloped pelmet carrying the title; C or a click on cloth toggles it;
  a closed curtain takes clicks for itself.
- **Canvas:** `fill_polygon(pts, colour)`, a provided method, so props draw paper shapes without lyon paths.
- **`Look` (29b):** what a prop is. A plain drawing fn is one (blanket impl); a type implements it for handles:
  `press(at, size) -> bool` (true: the look takes the drag, false: the stage moves the prop), `drag`, `release`,
  `key(ch)` (after the stage's own keys, for the selected prop), `step`, `moving`, `words` (joins `describe`).
  Positions arrive in the box's own pixels via `Pose::unmap` (inverse of depth, rock and twist). Hit pre-checks
  use the drawn extent, so a raised arm above its box still answers.
- **The puppets (vaudeville example, 29b):** rig space in units of height, feet at the origin; rigid paper parts
  pinned at joints (brass pins drawn); forward kinematics from the hips; two-bone reach (law of cosines, pick the
  solution whose middle joint bends inward within range; out of reach, aim at the nearest reachable point on the
  way). Handles: hands, feet, head (tilt ±0.6), gaze ring. Face: big low-set eyes, pupils toward the gaze point,
  brows (raise, tilt, cock), lids (and a lid line when heavy), lips as two curves; six expressions as numbers
  blended over ~0.2 s, eyes closed as its own channel. Costumes: dancer (Royal plaid shirt), princess (Candy
  dress, rigid skirt pinned at hips, long hair and crown on the head).
- **Timeline (29c), `widgets/timeline.rs`:** time in whole frames at 60 fps (`FPS`, `SEQUENCE` = 1200), the step
  ladder (`STEP_LADDER`, default 15 f), and `Track` (sorted keys, one per frame; `Blend::Smooth` = smoothstep
  between keys, `Blend::Hold` for stepped channels; ends hold; no keys = the channel is free). A prop's channels
  are across, depth, then `Look::pose()` (with `set_pose`, `stepped`). Auto-keying: every edit (drag on release,
  keys, wheel, a look's key or chip) compares channels before and after and keys the changed ones at the bead; a
  first key after frame 0 also keeps the old value at 0. Delete removes the selected prop's keys at the bead.
- **Bead line:** in the pelmet under the title (29d), glowing (wide faint gold strokes under a bright core; a
  haloed bead with a red centre) so it reads as a control: second ticks (taller every 5 s), key ticks (selected
  prop bright, others faint), the bead (ringed while playing), "1.70 s · step 15 f · 0.25 s". Dragging it scrubs.
  Z / X step by the step; A / S move along the ladder.
- **Playback:** opening the curtain (after it was closed) plays from the top at normal speed; the first click,
  touch, scroll or key stops it and does nothing else; left alone it stops at 20 s.
- **Prop star menus (29g):** the selected prop wears the books' star at its drawn shape's top corner (inside the
  opening, curtain up). Petals: Send back, Bring forward, Key the pose here (every channel at the bead), Clear keys
  (a branch, Here / All, so a stray tap can't wipe a dance), then `Look::menu()` (ids prefixed `look.` by the
  stage, unprefixed for `Look::menu_pick`). Picks run inside `edit`, so they're keyed like any other edit.
- **Puppet channels:** 10 joint angles, gaze x/y, expression index and eyes (the last two stepped). The number row
  (7 chips: six expressions, then eyes) shows above a puppet whose head was the last thing picked; chips are
  buttons and keys 1–7 do the same.

## 17. The effort meter (27b)

- Tinsel's space bar showed CPU work per frame against its safety net's budget. PaperPulp keeps the number and makes
  the display a programmer's tool: the host times each frame's work (desk.frame, hook, access tree, encode, submit;
  not `get_current_texture` or `present`, which wait on the display), the budget is one refresh interval (the
  monitor's rate, else 60 Hz), and `Desk::note_frame_work` eases a load toward work / budget with a 0.5 s time
  constant in real time between samples. `PAPERPULP_FRAME_METER=1` or `.with_frame_meter()` draws a 3 px bar along
  the bottom edge over everything (no layout space), dim when nothing is due. Its reading is taken before the canvas
  borrows the desk. The meter never asks for frames of its own: a resting app stays at rest.

## 15. One type scale (session 26d)

- **The reader sizes text; widgets only choose a step.** `text_size`: Tiny 0.66, Small 0.8, Normal 1 (12 px), Large
  1.2, Huge 1.5: the usual 1.2-step type ladder, rounded. Labels and values Normal; units, captions, chart ticks Small;
  titles and button words Large. Nothing uses Tiny by default. The reader's multiplier (`Theme::text_scale`,
  0.5..=2.5, saved in `user_prefs`) is applied once, on the canvas.
- **No hidden multipliers.** The canvas used to multiply every size by 1.15; it's gone, so a size in the code is the
  size on screen at 1×. Today's look survives almost unchanged (most labels were "10.5", i.e. 12.1 px).
- **Instruments are sized to themselves.** Face text (gauge digits, units, status word, OFF flag, E / F) divides out
  the reader's multiplier (`text_size::instrument`, via `Canvas::text_scale`), because the dial doesn't grow with
  Cmd+. Bigger digits come from the DIGITAL petal or a bigger piece.
- **Star menus scale as a whole:** petals, ring, hub and title pill grow with the multiplier; labels are Normal; the
  big quiet numeral is sized to its petal.
- **Layout makes room (26f).** Pieces give `size_hint` at 1×; the accordion scales Open and Compact hints by the
  reader's multiplier (`text_size::hint_factor`, a UI-thread switch the desk sets before layout) times
  `Piece::wordiness` (1 = all words; instruments ~0.2). Existing folding (`Fold::from_rect`) then does the rest:
  when the window can't give the room, pieces fold rather than squeeze their words. A lone piece gets the whole desk
  and never folds below its 1× compact size (folding only helps if a neighbour gets the room). Columns already share
  one width (the column takes its widest member's want). Builder methods say *what* a piece is, never *how* to lay
  it out: no `.shrinky()`.
- **Headers:** `pages::header_row` for every title + readout row: one line, else the readout stacks its number over
  its unit, then the title is trimmed with "…" (`text_size::fit_width`). The teleprinter's header also grows with
  its title's line height; other pieces' header bars don't yet (titles can sit tight to the content at 2×).
- **Teleprinter as a reader's piece:** reader-size print, natural-width paper, fade or WRAP for rows past the edge,
  1 MiB roll, ticker-tape spine. Clicking it is "I'm reading this": its layout weight rubber-bands (climbs while
  narrower than its columns, eases back inside a dead band, ≥ 1.02 so it stays urgent) for 3 minutes or until a
  click elsewhere.

## 14. Accessibility: words for triangles (session 26)

- **One description, two listeners.** `Piece::describe -> Description` (role, name, value, alarm, toggled, numeric
  range, long text, actions) feeds both Read aloud and the screen-reader tree, so they can't disagree. `spoken()`
  orders words the screen-reader way (name, alarm, value, role); long text is read only when asked for.
- **The tree is the Tab order.** `Desk::access_tree` walks `focusables()`: nested columns become groups, pockets
  become groups beside their tab, bubbles hang off the root. Ids are hashed from addresses, so they survive resizes.
  Folded pieces stay fully described. Actions become key presses (`injected`, handled next frame), so every piece's
  own key handling and the star menus are reused rather than duplicated.
- **Core stays library-free.** `access` and `speech` are plain Rust; the desktop host translates to AccessKit
  (`access_host.rs`) and drives the system voice (`voice.rs`) by running `say` / `spd-say` / `espeak-ng` /
  PowerShell with text on stdin, never through a shell. One voice thread: alarms interrupt, otherwise the newest
  waiting line wins (WHAT? holds the history). A web host could map the same tree to ARIA.
- **Two voices never overlap.** When a screen reader is listening, everything that would be read aloud goes to the
  AccessKit live region instead (assertive for alarms).
- **Preferences belong to the person** (`user_prefs.rs`): one private file for every PaperPulp app, written with the
  `prefs` helpers. Reduced motion and bubble linger are UI-thread switches (thread-local, like `var::changes`), so
  every piece honours them unasked; reduced motion also stops alarm flashing (photosensitivity). A desk touches the
  file only when the host calls `load_user_prefs`, so tests never read the reader's real settings.
- **Number keys on star menus**: 1..9, 0; drawn on the petals and read with each item. Ten petals at most.

## 13. Files in (session 25)

- Dropped files don't travel in `Event` (it's `Copy`, and a path isn't): the host calls `Desk::drop_files(paths, at)`
  and `Desk::files_hovering(on)`, and pieces opt in with `Piece::accepts_files / drop_files / files_hovering`.
  Routing reuses the keyboard's place list (`focusables`), so whatever Tab can reach, a drop can reach: under the
  pointer, else the focus, else the first taker. `at` is only passed if the pointer moved during the drag; a position
  from before the drag would pick the wrong tray.
- `InTray` holds paths, never opens files: what to do with them is the app's. Data lives in `ListVar<T>`, a shared
  list that wakes the desk like any var.
- winit 0.30 has no Wayland drag-and-drop; `with_x11` / `PAPERPULP_X11=1` asks for XWayland. A file dialog (for
  keyboard-only use) would need a dependency like `rfd`; not added.

## 12. Fonts: fallbacks and colour (session 25)

- **Fallback chain** on `TextEngine`: the role's font, then each `add_fallback_*` font in order; the first face with
  a real glyph (not .notdef) draws it, scaled by its own units-per-em; line metrics stay the primary's. Shared by both
  roles. The glyph cache is per character, so a miss costs one walk of the chain, once.
- **Colour glyphs stay triangles** (`stained_glass.rs`), so there's still one pipeline and no textures. COLR layers
  tessellate like text with a colour per vertex; v1 gradients are evaluated at the tessellation's vertices (coarse on
  big flat panes); composite modes draw as "over"; nested clips use the innermost. PNG bitmap strikes become a mosaic
  after tinsel's `pulp::plaque`: capped bytes and sides before decoding, alpha-weighted box average in linear light,
  equal-coloured runs merged into one quad. Palette index 0xFFFF ("the text's colour") stays the ink colour.
- **The image line:** a mosaic is right for emoji at text sizes and for signs; photos, or emoji drawn big, want a real
  textured-quad primitive. Not built: it would be the first texture in the renderer, so it gets its own design pass.


## 11. Sleepy pieces (session 24)

A frame costs GPU on every board; on a Pi at 2560 × 1440 it is most of the budget. Rule: **a piece draws only when
something about it changes.**

- `Piece::next_frame_in` defaults to `f32::INFINITY` (still). Pieces that move say so: `0.0` while a spring settles
  (`piece::frames_while_moving`), a timed tick for clocks, cursor blinks and alarm flash edges, and
  `motion::BREATH_FRAME` for decoration, which the desk drops per piece when the window loses focus (so it can never
  mask an alarm next to it).
- **Wake on change:** `Var::set` bumps a thread-local counter only when the value really changes (`Var<T>` now needs
  `PartialEq`). `TextVar`, `PulseVar`, `ScopeVar` and `PlotVar` bump it too; the thread-safe ones also take a desk
  `Waker` for pushes from other threads. The desk redraws when the counter moved since its last frame. Setting a value
  to what it already was is free, so polling code can be naive.
- **Polling without drawing:** the desktop runs an app's `on_frame` hook on its own schedule (default 10 Hz) between
  frames and draws only if the hook changed something.
- **No async:** plain polling, a counter, and the existing thread-safe waker.
