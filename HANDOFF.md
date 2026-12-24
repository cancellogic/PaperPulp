# PaperPulp handoff — Rotary Chart rework (2026-12-14)

## Where we started
`instrument_bench`'s rotary chart looked wrong: the paper and the ink seemed to turn at different
speeds. Diagnosis: they turned at the **same rate in opposite directions**. The grid spokes used
`+rot` (clockwise in y-down screen space) while the ink trail used `−age` (counter-clockwise), so the
trace slid across the paper at 2× the paper speed. Underneath that, the "clock" was a count of pushed
samples, so `set_samples` (one bump per batch) could also desync the paper from the ink.

## Decisions made together
- **Paper turns clockwise** (`SPIN = +1`). Real units often have a direction/speed switch; we don't need one.
- **Time drives the paper, not sample count.** Two clock modes:
  - `ChartVar::live(period)`: monotonic `Instant` from chart creation. No RTC or wall-clock
    dependence, so a Raspberry Pi without an RTC (or an NTP jump) can't tear the chart.
  - `ChartVar::playback(period)`: the producer owns time (`push_at`, `advance_to`, `seek`).
- **Missing data = pen up = gap.** A gap longer than `max_gap` (default period/20) lifts the pen;
  `f32::NAN` / `lift_pen()` lifts it explicitly.
- **Old ink:** fresh for one turn, then dries to a paler OKLCH shade and fades out by turn two
  (`InkLife::Fade`). Alternative `InkLife::FreshSheet` = new paper every revolution.
- **Pen:** linear solenoid on the pen radius at 3 o'clock; coil housing outside the bezel, plunger rod
  to a clear acrylic carriage. Filled nib = pen down, hollow nib = pen lifted.
- **Redraw paced by rotation speed:** a piece reports `next_frame_in()`; the chart asks for a frame per
  half-pixel of rim travel, capped at 1 s.

## What was built
- `crates/paperpulp-core/src/widgets/chart.rs` (new): `ChartVar`, `InkLife`, `RotaryChart`, plus `paper_angle()`,
  the single formula shared by ink and grid. Storage: "the paper is the buffer", 3 revolution pages
  × 1440 angular slots of `lo/hi/first/last`. Memory and draw cost are fixed whatever the sample rate or period.
- `RotaryChart` moved out of `plotter.rs`; `ScopeVar` stays as the oscilloscope's last-N buffer.
  **API break:** `RotaryChart::new` now takes a `ChartVar`. An adapter from `ScopeVar` was dropped on
  purpose, because it would have revived the count-based clock that caused the bug.
- `Piece::next_frame_in()` (default `0.0` = every frame); aggregated by `Accordion`, `Pocket`, `Desk::next_frame_in()`.
- `paperpulp-desktop`: `about_to_wait` now sleeps (`ControlFlow::WaitUntil`) until the desk is due, and
  redraws immediately on input or resize. New `DesktopApp::with_hook_interval(secs)`; without it, an `on_frame`
  hook keeps frames at full rate (old behaviour).
- `instrument_bench`: chart is `ChartVar::live(8.0)` with two turns back-filled; Power off lifts the pen.
- 8 new tests in `chart.rs` (direction, ink rides paper, gaps/NaN, draw-through, fade/fresh-sheet,
  bounded memory, seek/stragglers, redraw pacing). 34/34 core tests pass; no new clippy warnings.

## Session 2 addendum — breathing (same evening)
- **Decision:** breathing is a hint that a pocket/radial opens or closes. It runs at a gentle 6 fps
  (`motion::BREATH_FRAME`) and **freezes completely when the window loses focus** (no frames
  requested for it, phase held still, resumes on focus).
- `Desk::set_focused(bool)` → `Pocket::awake` / `RadialWheel::set_awake`; desktop host forwards
  `WindowEvent::Focused`. Open pockets now also report their visible contents' wake needs.
- Desktop dt cap raised 0.05 → 0.25 s (`MAX_FRAME_DT`): at 6 fps the old cap made accumulated clocks
  (breath, `WatchFace`, caret blink) run at ~30% speed. Safe because `Spring`/`Impulse` clamp their own steps.
- Breathing *phase* stays continuous: if something else is already redrawing at 60 fps, the breath looks
  smooth for free; 6 fps is only what it asks for on its own. (If you'd rather it always looks
  6-fps-steppy for consistency, quantize `breath_clock` in `breath_wave`.)
- Test: `breathing_paces_at_six_fps_and_freezes_without_focus` (35/35 passing).
- **Rule agreed:** live instruments (scope, chart pen/readout, gauges) keep full frame rate,
  focused or not; only *hints* (breathing) are paced/frozen. A 6 fps oscilloscope = mounting frustration.
- **Known gap this exposes:** on slow charts the 1 s redraw cap also throttles the pen carriage and
  readout, which are live. Fix is wake-on-data (next steps #2), now promoted to first priority.

## Session 3 addendum — zoom gestures (same evening)
- **Why:** a noisy sensor on a slow chart becomes an overlapping scribble. Magnifying (the `Loupe`)
  would only enlarge the scribble; *unrolling* a wedge into an XY strip separates turns and lets noise
  read as a band.
- **Gestures (agreed):** drag on the disc sweeps a wedge snapped to 1/60-turn "minute" marks (amber tint
  while dragging, header shows `n/60 · span`); release flips the card to the strip; any click flips back.
  A quick "O" near the hub sweeps a full turn → whole series (falls out of the unwrapped-angle
  accumulator); a plain hub click does the same. Chosen without asking: plain click on paper = 5/60 wedge
  around it; hovering previews that wedge.
- **Strip view:** time → x, value → y on graph paper whose minute/spoke/index lines match the disc.
  Per slot: lo..hi band + mean line (`InkBlot` gained `sum`/`count`). Wedge views overlay the previous
  turn faded underneath ("compared to last time"); whole view is one continuous timeline coloured by age.
  The live edge shows as a hairline + pen dot when the window includes now.
- Selections are in chart time (`Selection::Window{t0,t1}` / `Whole`), so a zoomed wedge is paper-fixed.
- Math: `time_at_angle` (inverse of `paper_angle`), `select_sweep`, `select_click`; tests cover the
  inverse, snapping, drag/click/hub/O gestures, flip-back, and slot means. 39/39 passing.
- **Honest limit seen in renders:** the strip can't beat slot resolution (period/1440). When each slot
  holds about one reading (8 s or 1 min demo turns at 20 Hz), the band collapses and the mean line *is*
  the raw noise. The band only pays off with many readings per slot, i.e. the real case (hour/day
  charts). Optional `with_pen_damping` would be the authentic smoother if wanted.

## Session 4 addendum — instrument philosophy (2026-12-15 morning)
- Agreed principle written into `DESIGN.md` §1.6 and new §8: instruments do what the real one does
  (function over costume); few instruments; well-placed hub menus; out-of-range must be
  impossible to miss (operating + safety bands, colour+shape+motion+text, latch until acknowledged,
  hysteresis, alarms never paused).
- Rotary chart hub-star menu discussed (speed, history, rescale, readout, whole series), not built.
  Prerequisites found: raw (unclamped) storage, time-bin storage independent of period, piece-opened
  radial menus. These are listed in DESIGN §8.6.
- Logic analyzer added to the instrument set (DESIGN §8.5): decode-first, named channels, triggers,
  cursors; data via VCD import, live feed later. User context: owns one but rarely uses it, for fear of
  frying the laptop over USB. Discussed USB isolators, grounding, and a Pi as a sacrificial capture host.
  Signal debugging isn't the user's strength, so favour decoding and plain-language readouts.
  Decided: PaperPulp is GUI only. It displays annotations; decoders (SPI, I²C; UART rarely) live outside the core.
- Trimming: the user felt the chart was overbuilt. Plan: drop ornament (FreshSheet, 8-step fade) when
  next in that file. Not done yet.

- **Reversal, same morning:** logic analyzer dropped. The boundary agreed in DESIGN §8.1a: PaperPulp presents
  values and alerts on them; the app knows where values come from. The scope trigger and the spectrum FFT
  are flagged to re-check against it.
- **Next session: DialGauge with operating/safety bands and alarms** (DESIGN §8.4), as the first user of
  the shared instrument contract.

## Session 5 — DialGauge built to DESIGN §8.4 (2026-12-15)
- **User context:** his brother-in-law makes custom industrial dials with operating and safety ranges printed on
  them. Rule: *if programmed in, it appears; if left out, it doesn't* (Rust `Option`s). The pain point from a
  soy plant: waiting at gauges to "debug" decanter problems → ghost needles give memory without waiting.
- **API (breaking):** `DialGauge::new(title, Var<f32>)`, value in engineering units (was 0..1).
  `tachometer` = kRPM with safety high 6.4; `fuel` = % with operating 22..100 (below = caution, not alarm).
  `GaugeZone`/`with_zone` removed; `GaugeState`, `TrendPer` exported.
- **Agreed behaviour:** 2 Hz flash (I flagged 3 Hz sits at the photosensitivity line; user agreed). Tap
  acknowledges, and that tap does nothing else (won't move an interactive needle). Min/max reset is a separate,
  deliberate 1 s hub hold. Status words come from the app; the gauge never guesses STARTUP/SHUTDOWN.
- **Fixed on the way:** the old `set_from_pointer` used a different centre than the drawn dial.
- 9 new gauge tests (49 total pass). Renders checked headlessly for every rim state and Compact fold.
- Bench: tach/fuel now real units; new fully dressed "Boiler #2 Pressure"; Drive=HI pushes it past 150 PSI.
- **Not yet:** gauges still poll every frame (no wake-on-data); no hub menu (acknowledge-all / reset belong
  there later); ghost spacing is per-gauge real time, not synchronized across gauges.

## Session 6 — gauge refinements from first look (2026-12-15)
- User: the rate-of-change readout is very nice. Then the corrections:
  - **Needle never changes colour** (an operator must never hunt for a line that "hides" when unsafe).
    Ghosts and the value arc follow the constant needle colour; only the value *text* turns red.
  - **Hub star → radial menu**: Acknowledge alarm (✓), Reset min/max (↺), Reset all (trash). This replaces the
    1 s hub hold. A tap elsewhere on the face still acknowledges (my call, easy to drop if you want everything
    in the menu). No right-click: PaperPulp has no such event, and plant panels are touchscreens anyway.
  - **Liveries:** White, Navy, Forest, Amber, Brown, plus Classic. Colours are linear light, so "dark" values
    must be numerically low (the first attempt rendered as mustard and medium blue).
  - **Hazard ring: half width.**
- **Framework:** `Piece::take_radial_request()` + `RadialRequest` (public). Any piece can open the radial.
- **Bug found and fixed in RadialWheel:** press-drag-release selection fired on a plain click when the wheel
  bloomed with a petal under the pointer (it would silently "Acknowledge alarm"). Release now selects only
  after a real drag (>8 px). Regression test added.
- Unit/trend line: never trims a number; drops the unit word first ("PSI +59.4/min" → "+59.4/min").
- Bench: Tach = Navy, Fuel = Brown, Boiler = White.

## Session 7 — second gauge pass (2026-12-15)
- Black livery added (Classic is the theme's grey). Navy/Forest/Amber darkened further.
- "Reset all" (= acknowledge + reset min/max, as the user guessed) replaced by **Size**: toggles a 3x digital
  readout (`with_big_digits`), drawn under the needle. User liked that the radial leaves the digital reading visible.
- **Alarm growth:** while unacknowledged, the dial springs out to fill its own card; it settles back on
  acknowledge (even if still unsafe: the point is "have you seen this?"). The title moves to a plate so the
  gauge stays identified. It grows within its card only; growing the card in the accordion layout would be a
  framework change (possible future: alarm-priority layout).
- Input uses the same live geometry as drawing (`dial_now`), so the hub star is clickable mid-growth.
- 52 tests pass. Renders checked: 7 liveries, big digits (Open + Compact), grown alarm in square and wide cards.

## Session 8 — SIZE flip-flop and alarm-priority layout (2026-12-15)
- Size petal label flip-flops: `SIZE` (press to grow) / `size` (press to shrink). The toggle already worked;
  the old "Normal digits" label didn't read as the same button.
- **Card size, as the user asked:** new `Piece::layout_weight()`. A weight >1 multiplies the piece's share of its
  accordion (both Stack columns and the 1-D concertina) *and* puts it first in the keep-unfolded order.
  Nested accordions pass the max weight up. Gauges return 1→2 on the same spring as the dial growth.
- **Why priority mattered:** unfolding used to go purely by "most recently touched", so an alarming gauge nobody had
  touched was the *first* thing folded into a spine when the window shrank.
- Gotcha for tests: pieces count as touched in the order they're added (the last added = most recent).
- 54 tests pass; render checked: the calm row vs the alarm row (the boiler card widens ~40%, neighbours stay open).

## Session 9 — gauges stack (2026-12-15)
- Complaint: in Stack layout each gauge claimed a full-height column despite square cards.
- `Piece::stack_kind()` (default `"control"`); `DialGauge` and `WatchFace` are stackable as `"dial"`.
- Column packing (`Accordion::pack_columns`, used by Stack and Bookends): same kind only, existing count cap,
  and *every piece must still fit at its Open height*, so gauges stack 2-up at bench height and stay readable.
  Plain "mark gauges stackable" was rejected: the Tach would have been wedged under the switches at switch height.
- Bench at 1380x490: switches | Tach+Fuel | Boiler+Chrono | Scope | XY | Chart. 55 tests pass.
- RotaryChart is now a stackable "dial" too (user: "the rotary recorder is a dial"). Stacking groups only
  *consecutive* same-kind pieces, preserving the author's order; in the bench the recorder comes after the scope
  and XY, so it keeps its own column. Five dials at 490 px always leave one alone (2 per column).
- Bench reordered to showcase stacking: [Tach | Fuel] [Boiler | Chart Rec] [Chrono], then Scope, XY.
- **Resizing is the headline** (the user is proud of how it handles that impossible-to-win situation, and
  rightly so). The bench header and first popup now invite it; popups stack (the last added shows first), so the
  resize tip leads and the alarm tip follows. Popup text is one clipped line, so the key phrase goes first.
- A resize gallery was rendered headlessly at 1380x490, 900x520, 520x820, 1400x180, 300x220 and 1200x40:
  no overlap at any size.

## Session 10: acknowledge is deliberate only
- Tap-anywhere acknowledge removed. On a plant touchscreen a sleeve or palm could silence a safety alarm. Only
  the hub star → "Acknowledge alarm" acknowledges. Face hint now reads "hub menu: ack".
- The user asked me to stop "meekly" pointing out problems: say plainly when something is wrong and what to do.
- Platform note: my renders use the CPU `testkit` rasterizer (no winit/wgpu/GPU), so they validate layout and
  drawing math but say nothing about the desktop host on any OS. The user will test on Mac, PC, and maybe a Pi.

## Session 11: performance (Pi 5 concern; tinsel runs 20 to 30 fps there when busy)
- New ignored benchmark: `cargo test --release -p paperpulp-core --test perf_report -- --ignored --nocapture`
  (headless, CPU only: layout + tessellation; GPU upload and present are not included). Runs on a Pi over SSH.
- x86 numbers: dressed gauge ~0.1 ms, scope ~0.1 ms, watch ~0.03 ms, **RotaryChart ~1.4 ms / 20k triangles**,
  full bench ~1.3 ms / 22k triangles. The chart is ~90% of the frame.
- Cause: the chart strokes every slot (1440 per turn x 2 turns) though the rim is ~500 px around, about 5 segments per pixel.
  **Recommended fix (not yet done):** merge slots to ~1 per screen pixel before stroking, keeping min/max so spikes survive.
- Text is fine: glyph meshes are cached by (font, version, char) in em units, so animated sizes cost nothing extra.
- **Tinsel data from the user:** ~9% CPU, ~85% GPU on a Pi 5 at ~1500x720 when pushed, so the Pi is GPU-bound.
  For PaperPulp the GPU costs that matter are full-window redraws and MSAA, not triangle count.
- **Done: configurable MSAA.** `DesktopApp::with_msaa(n)` or `PAPERPULP_MSAA=1` (no recompiling). Default 4.
  Unsupported counts step down safely (8→4, 2→1). MSAA is PaperPulp's *only* anti-aliasing, so x1 means jagged
  edges: fine for a kiosk read from a distance, ugly up close. Built and compiled here, **not run on a display**.
- **Pi-focused next steps, in order:** (1) wake-on-data, so a gauge redraws only when its value changes (the
  cheapest frame is the one not drawn); (2) idle audit of the other widgets; (3) chart slot merging (CPU, which
  matters because GPIO work competes for the CPU and can add timing jitter).
- Not measured: GPU upload of ~22k triangles (~1.5 MB of vertices) per frame, and what the Pi's driver makes of it.

## Session 12: speech and thought bubbles (2026-12-16)
- User request: "how simple can we make it to display a message? Does it eat print! for breakfast?" Findings: `Label`
  is frozen once added, `Popup` is a one-line banner, `TextVar` isn't thread-safe, and nothing captures stdout.
  Agreed not to hijack real stdout (OS-specific fd tricks); plan a `pp_println!` macro plus an optional `log` bridge.
- Agreed design (user's ideas: comic bubbles, star reveals choices, anything can talk, linked balloons):
  see DESIGN §8.1b. Built today: step 1 (say/think, timing, chains, placement) + choices via the star radial.
- New `bubble.rs`: `Voice` (Arc<Mutex> queue), `Bubble` (shared handle with the answer), `BubbleLayer` in the Desk.
  Real monotonic time from first *shown* (a bubble nobody could see never times out). Placement is scored:
  covering a piece = 1x area, covering another *speaker* = 6x (avoid "who said that?"); urgent pieces, the speaker
  and the popup are illegal. Tail tips bite 6 px into the speaker's card so the connection is unmistakable.
- Learned the hard way (render): "first legal spot" made two chains cross and read as the wrong speaker. Scoring fixed it.
- Shared `draw_star` (gauge hubs + question bubbles). `Accordion::urgent_rects()`.
- Bench: the Chrono thinks a hint; the Scope asks the Manjaro question (the answer gets a reply); Tach and Fuel comment
  when Drive flips. 8 bubble tests (64 total). `Snap` struct replaced an anonymous 7-tuple (clippy was right).
- Fixed in passing: the `with_msaa` / `with_hook_interval` doc comments, tangled by my MSAA edit yesterday.
- **Still to do (the agreed order):** `ask_text()` (text field inside a bubble); teleprinter + `pp_println!` + `log`
  bridge (and bubble overflow into it); help mode ("?" + `Piece::help()`).
- **Pockets talk** (user: "mmhhh... I'm in here... so squished..."). New `Speaker` enum (`Piece`, `Pocket`, `InPocket`)
  with `From<usize>` and `From<PocketId>`, so `desk.say(gauge, ..)` and `desk.think(pocket, ..)` both read naturally.
  **Breaking:** `add_pocket` returns `PocketId`, not `usize` (so piece and pocket ids can't be confused);
  `desk.pocket(id)` / `desk.pocket_mut(id)` added; scrunch_bench updated. A piece in a closed pocket speaks through
  the tab, and from itself once the pocket opens. Pocket tabs and bodies count as obstacles in placement. 66 tests.

## Session 13: making say/think right (it's PaperPulp's signature, per the user)
- My own review listed 9 issues; the user added #0 "land on blank space" and decided: dedupe (1), float with no
  jumps (2), wake from threads (3), and a haiku-style length rule (4). Built and tested all of them:
  - **Calm space:** a busyness grid from last frame's mesh, counting triangles touching each 16 px cell ("layers of
    drawing"). Score = mean + 0.5 x peak cell (so a lone switch can't hide inside a calm average) + a talker penalty.
    Vertex density alone rated a plain *dial face* as calm; the peak term was added after it covered the Power toggle.
  - **Dedupe:** the same live text, kind and speaker returns the existing handle. Safe to `say` every frame.
  - **Floating:** each chain keeps a pos/target and glides (slow 2.5/s to a calmer spot, fast 10/s off an illegal
    one). If the straight path crosses the speaker or forbidden ground, it *hops*: fades out, moves, fades in.
  - **Wake:** new `wake.rs` `Waker` (coalesces to one wake per frame). The desktop host connects it to a winit
    `EventLoopProxy` + `user_event`. `Voice` wakes automatically; `ChartVar::with_waker(desk.waker())` opts in.
  - **Haiku:** max 3 lines with "..."; `is_truncated()`, `was_seen()`, `is_visible()`, `set_text()`, `text()`.
- **A hollow test caught by a render:** the first glide test passed with *no bubble on screen* (empty loops). It
  now requires visibility every frame, no visible jumps (big moves only while faded to 0), and never covering the
  speaker while visible. Lesson: assert that the thing exists before asserting about it.
- 74 tests pass (the glide test now alarms whichever gauge the bubble chose, so it holds whatever the scoring prefers).
- **Length rule, final (user's design):** 4 lines, then a **yellow** circle badge with "..." at the end of the last line
  (I flagged that yellow means caution on gauges; the user chose yellow anyway: their call, now recorded). Clicking
  the badge expands to the whole message; the user leaned toward growth plus full display as clearer communication.
  Expanded: up to ~45 % x 70 % of the window, countdown paused, size changes animate (text clipped to the growing
  outline, anchored on the speaker side). The body still dismisses or opens choices; the badge is its own target.
- **Bug caught by render:** expanding in a tight window made the bubble *vanish* (the wider size had no legal spot).
  It now tries widths 100/85/70/55 % and then the collapsed size, so it unrolls taller instead. Regression test added.
- 76 tests pass.
- Remaining from my review: #7 bubbles eat clicks on controls underneath (needs `Piece::is_interactive`), #8 keyboard
  (Esc/Enter), #9 `PieceId` newtype before publishing, plus string vs. typed choice ids (user's call).

## Session 14: kinder demo, Help tour, no crossed tails
- User: "our text bubble shouldn't threaten to replace windows :(". The Manjaro question is gone. The Chrono now asks
  "Break in 12 minutes? I can nudge you." (Yes / I'm on a roll) and **follows through** 12 minutes later
  (std `Instant`; local wall-clock time would need the `chrono` crate, because std can't read the time zone).
  User: "that nudge is great."
- **Help button** (bulb glyph) in the controls column: pressing it starts a 12 s tour in which nine lines from the
  pieces themselves (speech and thought) explain PaperPulp: vector/lyon, folding, real-gauge bands and latched
  alarms, calm-space bubbles, stars = menus, time-driven chart, idle sleep, no assumed answers.
- **Render caught crossed tails** at the tour's busiest moment: the Scope's bubble sat over the Chrono's card and
  vice versa. Fix: each placed chain records its tail line; a candidate whose tail crosses one, or whose balloon
  lies across one, gets `CROSS_PENALTY`. Re-render: no crossings. Unit test for the segment math.
- **Still visible:** a tour bubble can cover the Help button (review item 7: `Piece::is_interactive` so placement
  avoids controls). That's the next bubble task, with keyboard (8) and `PieceId` (9).

## Session 15: drag, pin, straw (2026-12-16)
- User: drag with a first-button press-and-move (touch-friendly); the **tail, not the bubble**, goes see-through while
  away from the speaker ("a quick taper to a long straight thin straw at 25% opacity"); a dropped bubble stays put;
  "perhaps an alarm should or could nudge".
- Built: **everything acts on release** (fixes the old dismiss-on-press). >8 px of travel = drag. `Float` gained
  `pin` and `carried`; pinned chains skip the calm-space search and are laid out first. **Alarms > user > guess:** if the
  pin overlaps forbidden ground or leaves the window, `nearest_clear` (rings of 8 px, 24 directions) finds the closest
  clear spot; the pin is remembered and the chain returns when it clears. A held statement's clock pauses, and dropping
  it restarts the clock. Straw = opaque taper + two-tone hairline (ink edge, paper core, ~25 %); on the dark liveries a
  pure-ink hairline vanished in the render, hence two-tone. Thought chains trail faint dots.
- I pushed back on one point of the user's reasoning: we don't "let them resize so why respect their wishes". A resize is also the user's wish.
  The one thing allowed to override the user's placement is an alarm, because hiding an alarm is the failure we exist to prevent.
- Tests (+6): release-not-press, drag+pin+straw, alarm nudge keeps pin, resize-in-and-back, held clock, question
  drag vs click. 83 pass.
- Noticed, not fixed: a thought bubble's leading "..." looked clipped by ~1 px at the left in one render.
- **Next, agreed in principle:** a comic-book short-story example (the user: a cranky pressure gauge isn't the right audience for
  a talking UI). Waiting on the user's answers about the story before building it.

## Session 16: the bench tells a story (2026-12-16)
- User's story, built as a state machine (`Story`, `Beat`, `Lunch` at the bottom of instrument_bench.rs). Every beat
  waits for the reader's action; timers only pace it and add one gentle nag if someone seems stuck.
  1. Chrono reads **11:57:00** and asks "Lunch time is in 3 minutes. Need a nudge?" Nothing else happens (no popups,
     no pocket mumble) until Drive goes **HI**.
  2. Tach: "Here we go!" → Boiler #2 goes over → Boiler status word **SPILL** → popup from **Carla** (Engineering):
     reduce the drive speed. Done when Drive is LO; her notice retires itself.
  3. **Fred** (Accounting): "reset the max/min on gauge six". Boiler thinks "Accounting counts their own way. He
     means me: try the star on my hub." Done when the Boiler's min/max reset counter goes up.
  4. **Che**: spill mopped up, cancel the alarms (Tach and Boiler both latch in HI). Done when none are unacknowledged.
     If they were already acknowledged, Che says so instead.
  5. Boiler: "Back in the green. Thanks, crew." → resize-invitation popup → pocket mumble.
  - The **lunch subplot runs on the Chrono's own clock**: at noon it announces "It's NOON! LUNCH TIME!" (if you said
    yes), cheerfully, whatever is flashing (user: "I kind of like the clock happy to announce in mid disaster").
    If nobody answered, it doesn't assume a yes. Pausing the Chrono (click it) postpones lunch, which seems right.
- New API this needed (real gaps, not demo hacks):
  - `DialGauge::watch() -> GaugeWatch`: state, unacknowledged alarm, and counters of acknowledgements and min/max
    resets, still readable after the gauge is handed to the desk. Any app logging operator actions needs this.
  - `Desk::popup` now returns a `PopupHandle` (`dismiss`, `is_dismissed`): a notice can retire itself when its
    request is met. (Return type changed from `()`; callers that ignore it are unaffected.)
  - `Desk::ask` / `Voice::ask(speaker, text, &[(label, id)])`: the third verb next to say/think.
  - `WatchFace::with_time_of_day()`: readout `h:mm:ss` instead of the stopwatch `mm:ss.t`.
- I kept `say`, not `speak` as the user typed: comics say "says", it's shorter, and say/think/ask are all plain verbs
  of what a character does. One name per verb; no aliases.
- Verified: unit tests (+4, 87 pass) and a headless run of the actual `Story` code with a simulated operator
  (beats Quiet → Revving → Carla → Lull → Fred → Che → Ending → Done, notices retiring themselves). **Not** run on a
  real display: the pacing feel (2 s after HI, 3 s lulls, nags at 15/20 s) needs a human.
- The old 12-minute break nudge is gone (lunch replaces it). The Help tour is unchanged.
- **Shutdown side plot** (user: "the power button is tempting"), `Line` in the bench, independent of the main beats
  like lunch. First Power-off: Tach thinks "Zero RPM... there goes today's production target."; Chart Rec thinks
  "Pen's up. That gap stays in the record forever." (shows the pen-up gap feature); after 4 s **Fred** calls: "Isn't
  there some way to make up for lost time?" Power back on retires his note, and if the disaster hasn't started yet the
  Tach adds "HI on the Drive would make up time... just saying." That incidentally solves "how would a first-time
  viewer know to try HI". Later shutdowns get one thought (Fuel, about the quarterly report), and Fred doesn't
  call again. Checked headlessly with two shutdowns, one before and one mid-story.

## Session 17: training in scrunch_bench (the T-shirt example) (2026-12-16)
- User: "add a help button that pops up paperpulp training on 'ask say think' and how to code very simple things".
- Built `Training` (bottom of scrunch_bench.rs): **Help** (bulb) is the teacher. Seven lessons: say, think, ask,
  bubble life (`for_secs` / `until_clicked`), a shared `Var` (body turns teal everywhere), a button you add and poll
  (waits for you to press Reset), a popup. Each lesson shows one line of real code in a bubble, then *runs exactly
  that*, then the teacher **asks** "Next?" (Next / Again / Stop) on its star, so the lesson uses what it teaches.
  Ask and button lessons wait for you, with one hint if you seem stuck. The opening popup now points at Help.
- Library changes this needed:
  - **Code lines in bubbles:** a paragraph wrapped in backticks is drawn in the mono face, keeps its spaces, and lines
    up on one left edge with the other code lines. Long code lines break after a space, comma, bracket, dot or
    semicolon near the end, else by character. `wrap_lines` now returns a `Wrapped` struct with a per-line `code` flag.
  - **Bubbles avoid covering controls** (review item 7, done in a simpler form): `Accordion::control_rects()` =
    stackable pieces of kind "control"; covering one costs `CONTROL_PENALTY` (80) × sqrt(share of it hidden). The
    render showed lesson 6's bubble sitting on the Reset button it asked you to press; now it sits beside Help.
    Cards with sliders inside (N-Gon) are not "controls" by this rule; a per-piece hook can come later if needed.
  - `Desk::last_added()`: the index of the piece just added, because `add_bound`/`add_button`/`add_text` return
    values, not indices, so a button couldn't speak. A stopgap; the `PieceId` type (pre-publish item) should replace raw indices.
- Verified: all seven lesson boards fit in four lines at the bench's window size (renders checked, lessons 3 and 6
  eyeballed); a headless walk-through of the real `Training` code with a simulated operator clicking star menus
  went Showing → Running → Asking for all seven lessons and ended Idle, saw the teal Var change and the popup.
  +1 unit test (code-line wrap). 88 pass. Not run on a real display.

## Session 18: LICENSE, README, hello example, spots, web-time (2026-12-16)
- User: the Mac ran the previous build fine; Pi still not tried ("I will get there"). MIT except the fonts.
- **LICENSE** (MIT, "cancellogic and the PaperPulp contributors": the user should confirm the name to use).
  **OFL.txt** in `crates/paperpulp-core/assets/fonts/`, built from the upstream repos' own OFL.txt (identical bodies;
  both copyright lines kept), plus a fonts README. Font name tables confirm OFL 1.1, no Reserved Font Names, and our
  files are byte-identical upstream *variable* fonts. (The Mono's default instance is ExtraLight, but `TextEngine`
  already sets wght 560 on both, so nothing to fix. I checked before claiming a bug.)
- **README.md:** what it's for and not for, install Rust (rust-lang.org/tools/install), running the examples, a git
  dependency (assumes the repo will be **github.com/cancellogic/paperpulp**; change it if not), the hello code,
  a say/think/ask table, a gauge snippet, an honest WebAssembly status, crates, licenses. Both Rust snippets were
  compiled as a throwaway example before removal. Picture: `docs/images/hello_triangles.png`, a headless render (no
  anti-aliasing; replace it with a real screenshot or the lunch-story GIF).
- **examples/hello_triangles.rs:** a custom piece (five methods) with two striped triangles, Tri and Angle, on one card;
  they say, think and ask. The first render put Tri's bubbles on top of Angle (characters too big to leave room);
  fixed by composing like a comic panel (characters low, balloons above). Colours: linear light again, deep blue = 0.02, 0.10, 0.52.
- **`Speaker::Spot(piece, Spot)`:** several characters on one card, each with its own tail. `Spot` stores fractions
  in thousandths (stays Copy+Eq+Hash), `Spot::from_fractions` is `const`, and `(usize, Spot)` converts into a Speaker. Falls back
  to the whole card when folded small. Spot speakers count as talkers for the cover penalty. +1 test.
- **WebAssembly:** couldn't install the wasm target here (static.rust-lang.org blocked). By inspection, the core's only
  browser blocker was `std::time::Instant` (it panics on wasm32-unknown-unknown) in bubble/gauge/chart. **Swapped to
  `web-time`** (std on desktop). Still needed: a `paperpulp-web` host crate (winit web, async wgpu, canvas) and trunk.
- **Notebook / book / teleprinter:** designed in DESIGN.md §9, not built. The user's definitions: notebook = one page,
  spiral bound left or top; book = two-page spread. User asked whether left binding is Euro-centric: yes. Plan is
  `Binding {Left, Right, Top}` + `ReadingDirection`; the real RTL gap is bidi text and shaping, not binding.
- User: "the demo should be pretty short"; plaids would make the triangles "less twin". Rewrote the example around
  `Plaid::draw_in_convex_polygons` (the same clipper that dresses the T-shirt): Tri wears a yellow Royal tartan, Angle a
  blue gingham. 124 → 80 lines, the stripe maths gone, no timers (say/think/ask at start, react to the answer). The README
  now shows the whole program verbatim, and it was compiled straight from the README text. Picture re-rendered.
- 89 tests pass.

## Session 19: Book, Notebook, page snapshots, a layout fix, and a cheaper quiet desk (2026-12-16)
- User: book pages are text (or emoji; fonts are the app's choice), very flat paper, a fast cheap flip with one or
  two in-between frames, books shelve with the title on the spine, and pages must "stay cheap after they are rendered".
- **Canvas snapshots:** `Canvas::mark / capture_since / rollback / replay(map)` plus `canvas::capture()`. Only MeshCanvas
  records; other canvases just draw. A snapshot carries no clip. `TextVar::version()` (bumped by `set`) lets readers
  cache work on text.
- **`pages.rs`:** `Binding {Left, Right, Top}`, `ReadingDirection {Ltr, Rtl}` (→ default binding), pagination (form feed
  = new page; wraps with the canvas's own measure, so zoom counts), the `Pages` snapshot cache (key: text version,
  page size, text-measure probe; keeps 8 pages), and the cheat turn (`FLIP_SECS` 0.10, a frame every `FLIP_FRAME` 0.035 s, about
  2–3 in-between frames). `prepare` takes the text lazily, so an unchanged book never even copies its text.
- **`Book`:** spread (Open), single page (Compact), spine with the title replayed rotated (Spine), cover dot (Pip).
  Later half = forward, earlier half = back, mirrored for RTL. `page_var()`, `text_var()`/`with_text_var`, `with_cover`.
- **`Notebook`:** one ruled page (blue rules, red margin on the binding side, text sitting on the rules), coil drawn over
  the page every frame so turning pages slide under it. Away from the binding = forward. `with_binding`, `with_reading`.
- Renders caught three things: (1) a squashed leaf had no visible edge → `leaf_edge` shade; (2) a spine given a big
  rect drew as a giant cover → spines keep a spine's shape; (3) **a real layout bug (Shelf/1-D path):** pieces claimed
  room to open by checking only their compact *width*, never height, so books that couldn't open in a short window
  squeezed their neighbours to dots. Now a piece must fit across the strip to claim room, and when nothing can open,
  pieces keep spine width and pack from the start. I had told the user shelving needed "no new layout code"; that was
  wrong, and I told them so.
- **Quiet desks got cheaper:** the bubble busyness scan over every triangle ran every frame even with no bubbles. Now
  it's skipped while nobody talks, and a new bubble waits one frame for a fresh map. (The first attempt placed new
  bubbles on a stale map; three placement tests failed, and the tests were right.) A still dense book went 1.7 → 0.3 ms per frame.
- New example `paper_bench`. +7 tests (pagination, snapshot replay, turning, RTL, sleeping, notebook bindings,
  re-pagination, shelf packing). 99 pass.
- Not done: keyboard page turns (Desk only routes keys to pieces that want keyboard), notebook data entry (DESIGN §9
  recommends ink strokes first, then fill-in blanks), teleprinter (reuses `pages`), font fallback and the image
  primitive (both needed before "any font, any emoji" is true).

## Session 20: the bookshelf, and two more layout fixes (2026-12-16)
- `examples/bookshelf.rs`: six disappointing fairy tales (the user's "How Writing Began", about deer, a bear and the first
  footprint-word, plus five of mine). Shelf layout: spines stand on the left; clicking a spine takes that book down.
- Book and Notebook now return `Touch::UNFOLD` when tapped folded (the convention other pieces already followed).
- **1-D layout, two more fixes found by rendering** (both make Shelf layouts better for every piece, not just books):
  1. Spines were squeezed below spine width (into dots) because widths were scaled proportionally. Now every piece
     gets `spine_main` first and only the rest is shared.
  2. A piece promised room to open now gets at least its compact size before extras are shared (the Note card was
     drawn as a 140 px-wide "T" spine). The nested-accordion test clicked at a fixed 25 % of the column height, which
     only worked under the old split; it now clicks inside the first button's guaranteed slot.
- User asked how a book shows focus, and suggested arrows move focus, Enter confirms, Space/Backspace turn pages.
  Design proposed (not built): see the "Keyboard focus" open question in DESIGN.md §10. Waiting on the user's call.
- Bookshelf now 8 books: + "Little Red: Rap Sheet" (user's idea; I pointed out theft/squatting/vandalism are Goldilocks's
  crimes, so Red got her own petty charges) and Aesop's Fox rewritten as a 9-page, mildly tedious account of ancient Greek
  winemaking (treading vat, pitch-lined pithos buried for cool, natural ferment, topped up against vinegar, racked
  into amphorae in spring, mixed 2-3:1 with water by everyone but the fox). Revised on the user's prompt about
  grape toxicity: I checked, and the canine toxin is tartaric acid, not malic (Cornell / ASPCA / Merck); wine and juice aren't linked to
  poisoning. So the fox never eats a grape, the tartrates drop out as wine diamonds and stay in the jar, and he dies
  at four (an ordinary fox age) of cirrhosis with excellent kidneys. Moral: patience gets you the grapes; water gets you the years.
- 99 tests pass.

## Session 21: the book grows up: shelf, keys, star menu, fixed paper (2026-12-16)
- User: one book open at a time / start closed; wanted to enlarge a book and flip with the keyboard; then "a click that
  asks close book, prior page, next page, size, SIZE might be enough", with "a yellow circled star".
- **`Shelf`** (shared handle): books `.on_shelf(&shelf)` start as spines; taking one down puts the open one back.
  New `Piece::wants_room()` hook (default true): the layout (both 1-D and column paths) won't open a piece that
  says no, not even as the "at least one open" fallback.
- **Fixed paper:** books paginate at `PAPER_SIZE` (250 × 324) and draw scaled to fit, so a bigger card means bigger
  print and page numbers never change with window size. `Pages::set_scale` redraws snapshots when the scale changes
  (crisp text), without repaginating.
- **Keys** via the existing click-to-type routing (`wants_keyboard` while selected): Space/→/↓/PageDown forward,
  Backspace/←/↑/PageUp back, Home/End (End lands on the last *spread*), Escape puts the book back. An accent ring shows
  the selection; a click elsewhere or a shelf-mate coming down deselects it. New `Key::PageUp/PageDown` (desktop maps them).
- **Star menu** (yellow disc, dark star, in the title strip): Close book / Prior page / Next page / SIZE↔size. SIZE =
  `layout_weight` 2.5 through a spring, like an alarming gauge (later replaced by Text +/-, see below). Close without a shelf folds the book until it's clicked.
  I advised against yellow discs on gauges: on an instrument, yellow means caution, so gauges keep the brass hub star.
- Bookshelf example now uses a shared Shelf (all closed at start). +4 book tests, menu driven through the real radial.
- Follow-up (user): SIZE/size replaced by **Text + / Text -**, this book's own print size (large-print edition:
  re-paginates, keeps the reader at the same fraction of the text, `reflow_at`). Not wired to Ctrl+/-, on purpose: those zoom
  the whole desk (every gauge label); Ctrl+/- still work and affect books too. Fox: "He left the crystal poison behind."
  Moral now lists real waterborne illnesses (the user wrote typhus, which is louse/flea-borne, so typhoid; and Enterobacter, which
  is mostly a hospital infection, so dropped).
- Not done: Notebook doesn't have keys or the star menu yet (it shares pagination and snapshots, but turning and keys are per piece).
- 102 tests pass.

## Session 22: PieceId, keyboard focus, notebook parity, teleprinter (2026-12-16)
- User: "go ahead with the notebook and teleprinter and piece ids that let the keyboard do work".
- **`PieceId`** (desk.rs): `Desk::add` / `last_added` return it; `Speaker::Piece(PieceId)`, `Speaker::Spot(PieceId, Spot)`,
  `From<PieceId>` and `From<(PieceId, Spot)>`; `From<usize>` for Speaker removed on purpose (the compiler found every
  mix-up). `impl Index<PieceId> for Vec<Placement>` keeps `placements()[id]` working. Accordion/pocket APIs keep
  usize (positions inside a container). Examples' `Cast` structs now hold PieceId.
- **Focus** (desk.rs, piece.rs, radial.rs): `Piece::key(key, rect, fold)` (default none) for a focused, not-engaged
  piece; `Desk::focus / set_focus`; a click focuses the piece hit (`Accordion::last_hit`), bare desk clears; unconsumed
  Tab / arrows move focus (spatial: along + 2×sideways, `nearest_in_direction`), Escape clears; ring drawn outside the
  focused rect. `piece::click_center` = "a key is a click in the middle": Button, CycleButton, ToggleSwitch,
  RockerSwitch, RadialTrigger, WatchFace use it for Space/Enter; TextInput engages on Enter; DialGauge opens its hub
  menu on Space/Enter. Radial wheel: arrows/Tab walk petals, Enter/Space pick. Test: acknowledge an alarm with
  Enter, →, Enter.
- **`pages::Reader`**: the shared reading state (page, flip, engaged, print size + reflow, star menu, count, two_up)
  with `Leaf` actions applied in one place and two key maps (`focus_key`, `engaged_key`). Book refactored onto it
  (all its tests unchanged and passing); Notebook rebuilt on it: fixed paper `PAD_SIZE` scaled to fit, yellow star
  (Close notebook / Prior / Next / Text + / Text -), keys, engage ring, Close folds it until clicked/Entered.
  Book's Escape now *lets go* (stays open); Close in the star menu puts it away.
- **`Teleprinter`** + `PrinterHandle` (widgets/teleprinter.rs): Arc<Mutex> roll, `impl fmt::Write` (so `writeln!`),
  wakes the desk via `with_waker(desk.waker())`; 80 columns of fixed paper (wrap = char count), greenbar bands of 3 and
  tractor holes placed by absolute row; per-row snapshots (`KEEP_ROWS` 160); live feed slides in (`FEED_RATE` 14),
  hold on scroll back with "+n new", End/Live goes live; star menu Tear off / Live / Text + / Text -; capacity 4000
  rows. Example `plant_log` (worker thread + pump switch). +5 tests.
- 113 tests pass. Not done: Shift+Tab (host doesn't report Shift with keys), focus inside pockets and nested
  accordions, ScrubNumber keys (it'd need engage: arrows would change the value), bubbles from the keyboard.

## Session 23: first Raspberry Pi run (2026-12-16)
- User on a Pi 5, fresh Raspberry Pi OS Trixie, Wayland (labwc), mesa-vulkan-drivers. `bookshelf` panicked in
  `request_device`: `CoreLimitsExceeded(max_inter_stage_shader_variables: requested 16, allowed 15)`.
- Cause: `DeviceDescriptor::default()` asks for wgpu's desktop default limits. The Pi's V3D Vulkan driver offers 15.
- Fix (paperpulp-desktop): `required_limits = Limits::downlevel_defaults().using_resolution(adapter.limits())`, which is
  the conservative set (wgpu-types 30.0.2 source confirms downlevel = 15) plus the adapter's own texture dimensions so
  big windows still fit. The panic message now names the adapter, backend and device type.
- **Confirmed on the Pi 5 (8 GB):** `bookshelf` runs; "resize is speedy... seems to fly on the pi5". Clean release
  build (after `cargo clean`) took 2 min 59 s. Display: **2560 × 1440** (3.7 Mpx; at 4× MSAA about 15 M samples a frame). Run cargo as the normal user (Wayland socket, per-user rustup;
  `/dev/dri` via the video/render groups), never with sudo.
- **All examples open at once, 2560 × 1440: CPU ~30 %, GPU 99 %.** Two host bugs that stacked:
  1. No frame-rate cap: mailbox presentation doesn't wait for vsync, so anything animating (`next_frame_in` 0) drew as
     fast as the GPU could, frames the display then dropped.
  2. `hook_interval` defaulted to 0, so any app with an `on_frame` hook drew continuously even when nothing moved
     (instrument_bench, plant_log, scrunch_bench, hello_triangles; only bookshelf, with no hook, slept).
  Fix (paperpulp-desktop): frames never closer than one monitor refresh (`refresh_rate_millihertz`, 60 Hz fallback)
  or `with_max_fps` / `PAPERPULP_MAX_FPS`; input waits for the next slot only while animating (instant after idle);
  hook default 0.1 s. Not verifiable here (no display); `tools/pi_check.sh` now also runs a 30 fps cap. Re-measured by the user:
  all examples open, GPU 99 → 80 %, CPU 30 → 17 %, Pi 52 °C and falling; compile peaks 58 °C. Then the teleprinter
  feed slide was paced at `FLIP_FRAME` (~28 fps) instead of 0 (it ran near-continuously at 2 lines/s).
- README now has an "On a Raspberry Pi" section (user: "the pi install is pretty easy really"): Trixie, raspi-config
  Advanced → Wayland → W2, mesa-vulkan-drivers + vulkan-tools, rustup as the normal user. The user couldn't get it going on
  the release before Trixie; recorded as "didn't work for us", no guessed cause.
- Still to measure on the Pi: `instrument_bench` frame rate and CPU (htop) at MSAA 4 versus `PAPERPULP_MSAA=1`; `plant_log`
  idle CPU while lines arrive.

## Session 24: sleepy pieces and wake-on-change (2026-12-17)
- Found while listing what's left: `Piece::next_frame_in` defaulted to 0.0, and only Book/Notebook/Teleprinter/
  RotaryChart/RadialTrigger overrode it, so any window with a button, switch, gauge, label or custom piece redrew at the
  frame cap forever. That was most of the Pi's remaining 80 % GPU. User: "go ahead with sleepy pieces and wake & change
  gauges. We should avoid async await as best we can". (None used.)
- **Default flipped to INFINITY** (doc comment explains 0 / timed / `BREATH_FRAME` / INFINITY). Per piece:
  Button flash; CycleButton smooth+flash, plus `BREATH_FRAME` while an "on" glyph wiggles; Toggle throw, Rocker tilt,
  Led glow; Dial detent (`Detent::is_settled` added); KeyDeck caps; Loom sett_flash; Polygon springs; Slider visual;
  TShirt / TextInput cursor-blink edges (0.5 − blink % 0.5) + flashes (`Impulse::is_settled` added); WatchFace 0.1 s
  while running (ticks with `Var::set_quiet` so its own clock doesn't count as a change); DialGauge: springs, else
  alarm flash edges, ghost-trail ticks until the trail matches the needle, trend ticks until "steady". Label, Lanes,
  Wheel, ScrubNumber, Oscilloscope, XyPlotter: still (data wakes them).
- **Wake on change** (var.rs): thread-local `changes()` counter; `Var::set`/`update` bump only on a real change
  (**`Var<T>` now requires `T: PartialEq`**, as does `BoundPiece::Value`); `TextVar::set` (on change), `PulseVar::trigger`,
  `ScopeVar::push/set_samples`, `PlotVar::push/set` bump; Scope/Plot gained `with_waker` for other threads. Desk keeps
  `seen_changes` (set at the end of `frame`) and returns 0 from `next_frame_in` when the counter moved.
- **Breathing per leaf:** `Accordion::awake` / `set_awake` (Desk::set_focused sets main and pocket contents); a leaf's
  `BREATH_FRAME` is dropped when unfocused, before taking the minimum, so a breathing glyph can't hide a gauge's flash edge.
- **Desktop:** the hook runs between frames when due (`last_hook`), without drawing; a frame follows only if the
  desk now wants one. In frames, the hook's dt is time since its last run. WaitUntil also covers the next hook poll.
- +7 tests (`sleep_tests` in desk.rs). 120 pass. **Desktop loop not runnable here**: the Pi re-measure is the real test.
  Expect: still windows (bookshelf, paper_bench, hello_triangles, plant_log between lines) ≈ 0 GPU; instrument_bench
  unchanged (animated by design).

## Session 25: the keyboard reaches everything; fonts fall back and come in colour (2026-12-17)
- User: "lets do the keyboard gaps and ?any font? support". Mid-session: "we do have a bitmap to triangle function in
  tinsel, for the custom sign or plaque that can be planted" (`tinsel::pulp::plaque`), which became the bitmap-emoji
  path instead of the "needs an image primitive" line I had planned to draw.
- **Focus targets** (desk.rs `FocusAt`): Main(path) / PocketTab / InPocket(path) / Bubble. Built on
  `Accordion::focusables / key_at / hit_path`, `Piece::as_accordion(_mut)` (Accordion returns itself),
  `BubbleLayer::focusables / activate`, `Bubble::same`. The ring is now drawn after pockets and bubbles, from the
  same `focusables()` list Tab walks, so ring and navigation can't disagree. Clicks set the focus on pocket tabs and
  inside pockets too. Radial requests are collected from main, bubbles and pocket contents after a focus key.
- **Shift+Tab:** `Key::BackTab` (desktop maps Tab + Shift; radial walks backwards with it).
- **Value keys:** `piece::ValueKeys` + `Nudge`, used by ScrubNumber (step_val, snapped to the grid), Slider (0.01,
  page 0.1) and Dial (one detent). Engaged ring drawn by `ValueKeys::draw`. Engaged pieces inside an open pocket now
  get keys (desk asked only `main` before), and a press out on the desk lets go of them.
- **Fonts:** `TextEngine::add_fallback_bytes / add_fallback_file / clear_fallbacks`; `GlyphMesh.colors`;
  `layout_run` returns `PlacedGlyph`; MeshCanvas uses per-vertex colours (text alpha still fades them).
  New `stained_glass.rs`: COLR painter (`Glazier`) with transforms, linear / radial / sweep ramps (math in roadmaps),
  and the PNG mosaic (`MOSAIC_CELLS` 32). New default feature `bitmap-emoji` (makes `png` a normal dependency;
  `--no-default-features` builds without it). Desktop: `SYSTEM_FALLBACK_FONTS`, `add_system_fallback_fonts`,
  `DesktopApp::with_system_fonts()` (opt-in; ~30 MB read here). Atkinson has no arrows (nor ✓ ★ ● ■):
  scrunch_bench's "Radial spoke → Weave" popup showed "?"; now it says "->". User: emoji supported, but the demos
  don't showcase them and stay in Atkinson, so no demo calls `with_system_fonts`. Keep demo text inside Atkinson.
- Open thought (user, unresolved): should the *end user* be able to pick a font, or is that the developer's job?
- Test font: `tools/make_colr_test_font.py` → `crates/paperpulp-core/tests/fixtures/colr_test.ttf` (1 KB; v0 layers
  with an ink layer, a v1 linear gradient, a plain glyph). Renders checked by eye: `PAPERPULP_SAVE_RENDERS=1 cargo test
  text::tests` writes `paperpulp_colr_text.png` and `paperpulp_emoji_text.png` to the temp dir.
- My mistakes this session: a Python patch assumed a doc comment that an earlier edit had split (fixed the comment
  order); a test counted a nested column as a Tab stop (it isn't: a column is a way in); a bubble test used a lone
  piece that filled the desk, leaving the bubble nowhere legal to stand (rules working; the test was wrong).
- +11 tests (6 focus/keys, 3 stained_glass, 5 text, 1 desktop, minus overlap), **135 pass**.

## Session 25b: an in-tray for lecturner (2026-12-17)
- User's real use: lecturner (github.com/cancellogic/lecturner: PDF → narrated MP3 via Crane/Qwen3-TTS, a blocking
  CLI) "just less precision path typing". Asked for "a drop file path here box".
- Core: `Piece::accepts_files / drop_files / files_hovering`; `Accordion::accepts_files_at / drop_files_at /
  files_hovering` (a folded column holding a tray takes the drop and opens); `Desk::drop_files(paths, at) -> bool`
  (pointer → focus → first, by `focusables`; the taker gets the focus) and `Desk::files_hovering`. `ListVar<T>` in
  var.rs (exported). `widgets/in_tray.rs`: `InTray` with `accept`, `multiple`, `folders`, `with_hint`, `files()`;
  slips with middle-cut names and ×; Delete/Backspace removes newest; glow spring during a drag; refusal shake + note.
- Desktop: HoveredFile / HoveredFileCancelled / DroppedFile handled; `at` only if the cursor moved during the drag;
  `with_x11()` / `PAPERPULP_X11=1` (winit 0.30.13's Wayland backend has no DnD: checked in its source).
- Example `read_aloud`: tray + "Rip only" switch + button + teleprinter; spawns `$LECTURNER` (default `lecturner`)
  in `$LECTURNER_DIR`, three plain threads (stdout, stderr, wait), a busy flag. Uses `with_system_fonts` because
  lecturner prints ✓ ✗ ✎ (not an emoji showcase; the user wants demos in Atkinson otherwise).
- +5 tests (in_tray), 140 pass. **Not run with real drags or a real lecturner** (no display, no GPU here).

## Session 25c: cargo_cult (2026-12-17)
- User: "for the hell of it, lets make a interface for cargo... everyone that can compile the demos actually has
  cargo. --release. less typing. prepend with text for profiling options." (lecturner has few users; cargo has all.)
- `examples/cargo_cult.rs`: project InTray (folders / Cargo.toml; default = current dir), Check / Build / Test /
  Clippy / Run / Doc / Stop, Release toggle, Run-target CycleButton filled from `cargo metadata` (JSON scanned, not
  parsed: no serde), busy LED, Prefix (`NAME=value` words → env, rest wraps cargo: `perf stat`, `/usr/bin/time -v`;
  split on spaces, no shell), Program arguments (after `--` for run/test). Threads: stdout, stderr, a watcher polling
  `try_wait` every 100 ms so Stop can `kill`; prints wall time. Uses `$CARGO` (set by `cargo run`).
- Core: `CycleButton::with_labels(ListVar<String>)`: states follow a list that changes at run time.
- Layout lesson: `LayoutStyle::Stack` with six items lays them in one squeezed row; a vertical `Accordion` of
  controls beside the printer (Shelf) reads well. Checked by headless render. Atkinson draws `--` so tight it reads as
  a dash: labels say "Release build" / "Program arguments" instead.
- 3 example tests (`cargo test -p paperpulp-desktop --examples`; one runs real `cargo metadata` here).

## Session 25d: copy the last run (2026-12-17)
- User: "copy last output is potentially a huge time saver... you find out you should have piped after you ran a
  compile, not before." The printer had no copy and PaperPulp no clipboard at all.
- Core `clipboard.rs`: `copy(text) -> CopyTicket`, a per-thread outbox; `Desk::set_clipboard(sink)`; the desk
  delivers at the end of `frame()` (after recording `seen_changes`, so the outcome earns a frame); no sink or a
  refusal → temp file (`Copied::File`). `ticket.outcome()`.
- Teleprinter: rows are `Row { text, kind: Start | More | Mark }` so copies rejoin wrapped lines; `handle.mark()`,
  `copy_last_run()`, `copy_all()` (any thread); star menu Copy run / Copy all (`glyph::copy`, 2 or 4 lines);
  title-strip stamp ("Copied 4 lines", "Saved to a file" + the path printed on the paper) that times out and lets
  the printer sleep again. Marks: dashed carbon-blue tear-line with the label set in.
- Desktop: `arboard` 3.7, optional, default feature `clipboard`, `default-features = false` (no `image`) plus
  `wayland-data-control`. Opened lazily, kept for the app's life.
- cargo_cult: each job is a mark; a failure (not a Stop) asks "That one failed. Copy its output?" from the printer; a
  new job dismisses an unanswered ask. read_aloud marks its runs too.
- **Unverified:** a real clipboard (no display here), particularly Wayland/labwc's data-control support on the Pi.
  If it fails there, `PAPERPULP_X11=1` gives the X11 clipboard; failing both, the temp-file path still works.
- +5 tests (2 clipboard, 3 teleprinter): 144 core.

## Session 25e: Save txt (2026-12-17)
- User: "lets add 'save txt' to the line printer... useful generally". Star menu "Save txt" (glyph::save), handle
  `save_txt()` (any thread; Roll's request is now `Ask::{Copy(what), Save}`), `with_save_dir`. Saves Copy-all text
  as `<file-safe title>-YYYY-MM-DD-HHMMSS.txt`, UTC from a hand-rolled civil-date (Hinnant) since there's no chrono;
  `-2`, `-3`... instead of overwriting; prints "(saved N lines to PATH)" on the paper.
- My mistakes: two wrong test expectations (mental-math timestamp; `-2.txt` sorts before `.txt`). Code was right.
- 146 core tests.

## Session 25f: a designer's pass on cargo_cult (2026-12-17)
- User: "turn a graphic designer eye to the cargo example... a little rough in terms of colors... quite like the
  actual output of cargo". Rendered first (example now builds its desk in `panel()`; `render_for_a_look` test, needs
  `PAPERPULP_SAVE_RENDERS=1`; desktop dev-dependency enables core's `testkit-png`).
- Critique: hierarchy upside down (optional plaid text fields loudest, output half-width, empty tray a fifth of the
  height); seven hues with no meaning; seven identical buttons (Stop = Run); "LIVE" meaning two things.
- Result: a two-row control band over a full-width printer (110 columns). One accent: amber Run. Stop grey when idle,
  red while a job runs (replaces the Busy LED). Fields without plaid or mode tags. Run targets by bare name, binaries
  "(bin)". Tray hint names the current folder.
- Library, all general: `Accordion::set_share` / `add_with_share` / `Desk::set_share` (an app's say in spare room,
  separate from `layout_weight` urgency; 0.1..10); `TextInput::with_mode_tag(false)`; a compact TextInput keeps its
  title above a typing well, with caret and scroll (it showed only the placeholder before); a coloured Button's glyph
  takes its colour (themed copy with `ink` = colour).
- Lesson: the layout has no maximum size, so a fixed-height column must give its spare room to *something*; for
  wide output, controls-over-output beats controls-beside-output.
- 147 core tests (+1 share).

## Session 25g: first push to GitHub (2026-12-17)
- github.com/cancellogic/paperpulp exists with one commit (LICENSE "Dustan D", 2-line README, .gitattributes).
- Fixed before pushing: `.gitignore` had `*.png` (would have dropped docs/images/hello_triangles.png, the README's
  picture) and `Cargo.lock` (apps and examples should commit it: reproducible Pi builds); now just `/target`. LICENSE
  holder aligned to the repo's. `repository` in Cargo.toml.
- Not done (user's call): `cargo fmt` reports ~900 diffs at default width (~370 with max_width 120 + "Max").

## Session 26: accessibility, Read aloud, reader preferences (2026-12-19)
- Built on GitHub HEAD fc429bb ("cleanup"). User design talk first: what VoiceOver should *say* ("Gauge three
  thinks…", "Gauge two says…"), numbered star menus, Read aloud as a user preference, a prefs panel by glyph and
  shortcut. No bundled voice (SAM is legally murky, espeak-ng is GPL; every OS ships a voice). Prefs per *person*
  (my lean; user didn't object).
- **Star menus:** `radial::key_for_petal / petal_for_key`; 1..9, 0 pick petals; numeral tabs drawn;
  `RadialWheel::spoken_items`.
- **Descriptions:** `describe.rs` (`Role`, `Description`, `spoken`, `read_out`); `Piece::describe` default is the
  title; implemented for Button, CycleButton, Label, ToggleSwitch, RockerSwitch, LedLight, ScrubNumber, Slider, Dial,
  DialGauge (alarm words), WatchFace, TextInput, InTray, Teleprinter (last run as text), Book / Notebook (open pages),
  BarMeter, CabinProgress, DigitalReadout, Wafer / Guard / Lockout switches, charts, WhatButton, Accordion (group).
  Not yet: KeyDeck, ColorWheel, Loom, Polygon, TShirtPalette, LightnessLanes (title only).
- **Prefs:** `user_prefs.rs` (`UserPrefs`, `ReadAloud`, load/save/apply; `PrefsPanel` pocket: Read aloud + 2×2 kinds,
  Speech rate, Hear a sample, Text size, Bubbles stay, Reduce motion). `Desk::load_user_prefs / set_user_prefs /
  add_prefs_panel / toggle_prefs / prefs_open`; Ctrl+/- now saved. `motion::reduce_motion` (springs snap, no breathing,
  gauge alarms steady) and `bubble::Linger` (stretches timed bubbles, overrides app timing) are thread-local.
  `Pocket::tab_glyph / with_tab_glyph / tab_hidden`. `prefs::private_config_root` now pub(crate).
- **Speech:** `speech.rs` outbox (`say`, `SpeechKind`, `Utterance`, `spoken_entry`); `DialogueEntry.choices` added
  (questions read with numbered answers); DialGauge announces entering alarm. `Desk::set_narrator`,
  `set_screen_reader_active`, `take_screen_reader_lines`, `describe_focus`, `read_focused`. No voice + a requested
  reading → a popup saying how to get one.
- **Access tree:** `access.rs` (`AccessTree`, `AccessNode`, `AccessAction`, ROOT_ID / LIVE_ID); `Desk::access_tree`,
  `access_action` (injects Space / + / -). `Rect::union`.
- **Desktop:** `voice.rs` (Engine::find, command building, one thread, interrupt / newest-wins); `access_host.rs`
  (AccessKit 0.25 TreeUpdate, live region); `HostEvent` user events (Wake / Access); window created hidden, adapter,
  then shown; default features now `clipboard` + `accessibility` (accesskit_winit 0.34, matches winit 0.30.13).
  `DesktopApp::new` loads prefs, adds the ⚙ tab, installs the system voice; `without_prefs_tab()`. Keys:
  Cmd/Ctrl+, → Preferences; Cmd/Ctrl+Shift+R → ReadAloud.
- Library polish found by rendering the panel: compact ScrubNumber puts its title inline in the well when short;
  glyph-less CycleButton shows its title (above, or inline when short).
- My mistakes: a test assumed "fourth" was speaking when it was still waiting (the code was right); four switches in a
  row folded two to dots (2×2 now); filled the disk with copies of build folders (deleted my own scratch copies).
- **Unverified (no display, no screen reader here):** VoiceOver on the M5 (Cmd+F5), `say` actually speaking, the
  AccessKit bounds scale on Retina, Linux D-Bus / Orca. Compile time on the Pi will grow a little (zbus for AT-SPI).
- Tests: 192 core (+17), desktop 4 lib + 4 example.

## Session 26b: star menus redrawn, books read on (2026-12-20)
- User tested session 26 on the M5: "VoiceOver mostly seems to work"; books read only the first page; radials too tight,
  "picofont"; merge Text + / Text − into a Size petal. Then designed the petal: "white small text on a dark gray
  background with a circle-sized … black number". Liked the mockup: "the dark text is nearly perfect"; labels 20 %
  bigger; yes to a dark scrim; gauge's SIZE/size competes with Size, so DIGITAL / digital instead.
- Not pushed to GitHub yet (user tested the zip locally, no changes); this builds on my session-26 copy.
- **Petals** (radial.rs): one numeral, `pr * 1.55`, black at 30 % (42 % hovered), behind a white label (Ui,
  `pr * 0.36` clamped 12.5..16.5, shrunk only if a word would spill past 1.74 pr), up to two lines
  (`wrap_petal_label`), glyph above when present. Gone: the number badge, the two-letter initials, the external label
  pills. Bigger: petals 54 / 46 / 44 px for ≤4 / ≤6 / more petals (was 31), menu out to 210 px (was 148), ring ≥ 120.
  Scrim 0.62 (was 0.42). Not yet: menus don't grow with text size (user didn't say; ask).
- **Size petal:** books, notebooks (pages.rs `menu_star`) and the teleprinter: Size → Larger / Smaller (no Normal; the
  user's words were "larger smaller"). Gauge: `DIGITAL` / `digital` (was SIZE / size).
- **Books read on:** `Description.more_text` (Book / Notebook: open page to the end); `read_out` prefers it.
  `Actions.pages` (`pageable()`): Book, Notebook, Teleprinter. `AccessAction::NextPage / PreviousPage`; AccessKit
  ScrollDown / ScrollUp map to them, and Increment / Decrement on pageable pieces turn pages (Page Down / Up).
- Tests: 193 core (+1: book reads on and turns pages for a screen reader); book / notebook / gauge tests follow the
  new menus (notebook test now picks Size → Larger with the number keys 4, 1).

## Session 26c: no console window on Windows (2026-12-21)
- User: double-clicking `bookshelf.exe` on Windows opened a black window as well as the app. That's the console every
  Rust program gets by default. Every example now starts with
  `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]` (release builds only, so debug
  builds keep panics visible); README "Shipping on Windows" tells app authors to do the same. Untested on Windows
  here (no Windows machine); the attribute is ignored on macOS / Linux.
- Still open from 26b: the type-scale sweep (one body / note / title scale, a readable floor, star menus growing
  with Cmd+). Waiting on the user: full sweep or menus only, and body ≈ 12.5?

## Session 26d: one type scale, sized by the reader (2026-12-21)
- User agreed: one scale, readable floor, Cmd+ scales everything (menus too), instruments exempt, star labels body
  size, body 12. Their ladder: first 0.6 / 0.8 / 1 / 1.5 / 2, then (asking whether a style guide knew better)
  0.66 / 0.8 / 1 / 1.2 / 1.5. Took the second: it is the standard 1.2-step ladder, and Large 1.2 fits titles in
  headers. Also: "keen eyes might find 12 childishly large; a low-res screen might want 6": range now 0.5..2.5.
- **Confession:** I'd told the user today's 10.5 "reads small"; the canvas secretly multiplied by 1.15, so it was
  12.1 px. Removed the multiplier; body 12 = roughly today's labels.
- **Built:** `text_size.rs` (TEXT_TINY..TEXT_HUGE, BODY_PX, SCALE_MIN/MAX, `clamp_scale`, `instrument`);
  `Canvas::text_scale()`; every widget's literal sizes moved onto the scale (script: < 10 → Small, 10..13.5 →
  Normal; titles `&self.title` → Large; Button words → Large; compact inline title+value rows stay Normal).
  Hand-done: gauge face (instrument), book spine (fits spine), shirt stripe (fits stripe), page text (Normal),
  teleprinter FONT (Normal), text inputs / filename boxes (Normal), InTray names. Bubbles: dropped their own 1.15.
  Prefs panel shows Text size in px (6..30). Star menus: `set_text_scale` every frame; petals 50 / 44 / 42 × scale;
  numeral divides the scale back out; title pill measured.
- `PAPERPULP_SNAPSHOT=path` (+ `PAPERPULP_TEXT_SCALE`) in `DesktopApp::run`: headless PNG, no window. Used it for
  before / after / 0.5× / 2× renders of every example.
- **Found at 2× (not fixed, ask the user):** header bars and piece sizes don't grow, so titles overflow headers and
  collide with readouts ("Chart Rec59 PSI"), "Redline" spills, the Freq stepper overlaps. Pre-existing (Cmd+ always
  scaled text), now visible. Needs layout to respond to text size: shared header height, piece minimums.
  Teleprinter ignores Cmd+ (its paper fits columns to its width; its own Size petal works). Ask whether intended.
- Test changes: bubble "calm space" test's sine now fills its plot (a ±0.9 wave left a calm strip the smaller bubble
  fitted, correctly by the busyness measure). New: scale ratios, instrument text, star menu growth, Cmd− to 0.5.
  196 core tests.

## Session 26e: Chart Rec header, rocker LEDs (2026-12-21)
- User: "much cleaner", except Chart Rec's "59 PSI" colliding with its title at 2×; suggested wrapping 59 / PSI.
  Built `RotaryChart::draw_header`: one line if it fits, else number over unit (the round platter leaves that
  corner free), and only then the title is cut with "…" (`text_size::fit_width`, new, for the other headers next).
- User: toggles need "a flat green led underline … 1/10 the height of the LO button and match the length".
  `controls::led_bar` (unlit dark-green glass ↔ lit green with a two-step glow), drawn under both halves of
  `RockerSwitch`, following its tilt spring. Removed the old little amber dot on HI (the LED says it now).
  Only the rocker so far: ask whether ToggleSwitch (Power) and other two-state pieces should get one.

## Decided, not built: layout that makes room for the reader's text (2026-12-21)
- User asked whether `with_marks` takes any words: yes, any text; at 1× a half fits 5 mono letters (41 px), at 2× two.
  User floated `.shrinky()` and saw the trap themselves ("blooming subtle design horror": .bold(), .decidelayout()).
  Agreed rule: builder methods say *what* a piece is, never *how* to lay it out.
- Agreed plan:
  1. Pieces size themselves from their words at the reader's text size. Rocker first: halves equal, both as wide as
     the longer mark (mono, so width = chars × advance × size; no measuring pass). Needs `size_hint` to know the
     reader's text scale: the same plumbing the general 2× fix needs (header heights, piece minimums).
     User: "rubber band stacked boxes toward same sizes": a column of stacked pieces should pull toward one width
     (springy), not go ragged when one piece asks for more. Confirm that reading with the user.
  2. When the window can't give the room, fold (Open → Compact → Spine → Pip), never shrink text. One desk rule.
  3. Docs: marks are switch legends, 1–5 characters. Debug builds warn once on a longer mark (user: "a warn emit
     makes fixes easy for the coder").
- No condensed font (undoes Hyperlegible's wide letters). Both marks always the same size.
- User confirmed: column width cohesion (stacked pieces spring toward one column width). Keep the amber border on
  HI ("isn't distracting"). LEDs stay green on both sides: no per-side or programmable LED colours (same what/how
  reasoning). If ever wanted, the acceptable form is meaning, not colour: e.g. marking the true side as a caution.
- Still open: Power slide switch and other two-way switches get the LED bar?
- **Teleprinter, agreed design** (found: it squeezed 80 columns into the card, ~7 px text on a 400 px card):
  print at the reader's Normal mono, never scaled to fit; 80 columns is the width it *asks* for. Store logical lines,
  wrap/clip at draw time (cached per width and size); copy/save return exactly what was printed.
  User: "I kind of hate wrap": default is no wrap, lines that don't fit **fade out at the right edge**. Wrap is a
  star-menu toggle (menu has 6 petals, so it becomes the 7th; case-as-state like DIGITAL/digital?). When it wants
  room, neighbours fold to give it ("fold other UI elements if available"); focus vs engage still to settle.
  "This is no win": a window too small for the output is allowed; we do our best.
  Spine (folded flat): the newest printed text streams along it like ticker tape, printed like the bookshelf's
  book spines, so you can tell it's printing at a glance. Reduce motion: no streaming, newest text shown still.

## Session 26f: layout makes room for the reader's text; teleprinter reworked (2026-12-21)
- User: "go" on the plan, plus: menu Copy (= all) / Save .txt / Reset (clears the buffer, replaces Tear off) / Live /
  Size / wrap; buffer 1 MiB ("enough for War and Pieces?": no, a third; they joked "War in 3 pieces", now in the
  ROLL_BYTES comment). Click = engage = "alarmed" in behaviour only (bubbles dodge, grows to 80 columns) for 3
  minutes or until a click elsewhere. No wrap by default: fade at the right edge. Spine: ticker tape like the
  bookshelf spines. Keep the amber border on HI; LEDs stay green both sides, no programmable colours.
- **Built:** `text_size::{reader_scale, set_reader_scale, hint_factor, MONO_ADVANCE, fit_width}`;
  `Piece::wordiness()` (gauges / watch / chart / plotters / wheel / polygon 0.2–0.25, dial / sparkline 0.4, meters
  0.3–0.5, shirt / loom / lanes 0.3, wafer 0.6); desk `hint_of` scales Open / Compact hints; lone piece rule;
  `pages::header_row` used by chart, plotter, scope, bar meter, sparkline, book, notebook, watch face.
  RockerSwitch: `width_for_marks(air)` (8 open, 4 compact), debug eprintln for marks > 5 chars.
  Teleprinter: `Row.len`, `bytes` cap, `wrap`, `attention`, `room_weight` (rubber band), `full_w`, `advance`,
  `draw_paper(top)`, `draw_row`, `draw_ticker`, `fade_edge`, header grows with its title.
- **Mistakes caught on the way:** first pass scaled every hint by the text size, gauges included: at 2× the Tach
  and Fuel folded away for nothing (fixed with `wordiness`). Rocker compact padding too generous: at 2× it folded to
  a big "LO" box in a 167 px column (snugger compact). A lone printer at 2× folded to its spine because it was
  "packed" before the fold rule ran (lone piece now takes the whole desk first).
- **Not done:** shared header *height* for every piece (only the teleprinter's grows; others' titles sit tight at
  2×). The command-button row in cargo_cult folds to initials at 2× (C, B, T, C): Check and Clippy both "C".
- Tests: 202 core (+6: rocker marks, wordiness, lone piece, attention grows and gives back, 1 MiB + Reset, menu).

## Session 26g: fold direction check (2026-12-21)
- User: collapse direction should follow the window's aspect (tall phone → horizontal strips; computer → vertical
  spines), and plant_log only ever folded the printer to horizontal strips. Checked: the desk already picks its axis
  by aspect (`bounds.w >= bounds.h`; `forced_horizontal` overrides), and the ticker follows its strip's shape.
  Real cause: the printer's Compact hint demanded 180 px of height, so in short wide windows it only folded (to a
  vertical spine) below ~200 px tall, and at 900×120 it went flat while the Pump switch took 834 px. Compact is now
  title + 3 lines (~96 px). Within a stacked column a folding piece becomes a strip whatever the window: explained to
  the user (the window decides how columns fold, the column how its pieces fold); awaiting their view.
- User: "give back to the folded neighbor, a group of segmented void on a desk is a weird way to display
  information". Built `AccordionNode::share_with_folded` (classic layout path): only when a folded neighbour wants
  room, open pieces are shaved to 1.5× their open size along the strip and the surplus goes to the folded ones
  (∝ what they'd like, ≥ 2 spines' worth each or nothing changes); recipients draw Compact, cramped. 160×500: Pump
  434 → 111 px, printer strip → 140×361 card. The column-slot (Stack) path doesn't shave yet.
  Teleprinter tractor margins narrow on cramped paper (≤ 9 % of its width, ≥ 1 char). Test added (203 core).

## Session 26h: the printer turns sideways on narrow cards (2026-12-21)
- User: "if 80 characters are available vert and 3 horz, perhaps the line printer should start printing 90 degree
  rotated text in columns." Agreed with limits (I flagged: sideways reads slower, so cramped fallback only, automatic,
  no menu item). User: "clockwise", and that I'd read too much into their loose up/down wording (I'd gone on about
  newest-line placement; keep it lighter).
- Built: `Sheet { screen, turned }` maps paper coordinates (x along a line, y down the paper) to screen, an offset
  upright or a quarter turn clockwise; rectangles stay rectangles, so clips still work and rows are recorded at the
  paper origin and replayed turned. Trigger: upright fits < 16 columns && sideways fits ≥ 3× && the card is ≥ 2
  lines wide. Canvases that can't record draw rows upright. `turned` Cell for tests. 204 core tests.

## Session 26i: Live petal → header ▶ / ⏸ (2026-12-21)
- User unsure what the Live petal did (it jumps back to the newest line after scrolling back, i.e. leaves HOLD).
  Redundant with End / scrolling down; kept only for distance (1 MiB back), discoverability and screen readers.
  User's design: a PAUSE/PLAY glyph at the header's right, "⏸ 1220" = 1220 new lines since paused. Built as a state
  lamp that is also the button (I noted players usually show the action, ▶ while paused; user's way kept, one line
  to flip in `draw_status`). Live ▶ click = pause where you are (new); paused ⏸ + count click = play on.
  Space toggles (a screen reader's press arrives as Space, so VoiceOver gets it free); describe says "paused, N new
  lines". `unseen` now counts printed lines, not paper rows. Live petal and CMD_LIVE removed: menu is Copy /
  Save .txt / Reset / Size / wrap. Test added (205 core).

## Noted, not done: Windows resize feels "frozen glacier" (2026-12-21) — CLOSED 2026-12-23: a Windows setting, see below
- User: dragging the window edge is clunky on Windows, fluid on macOS / Linux; explicitly not a request to recode.
- Likely cause: Windows runs a modal size/move loop during the drag; winit's `about_to_wait` (where we call
  `request_redraw`) is starved there, and our `WindowEvent::Resized` only sets `needs_redraw`. Try first (on the PC):
  call `window.request_redraw()` inside the Resized arm. Next suspect: DX12 swapchain resize cost; compare with the
  Vulkan backend. Layout springs add a little float on every platform (intended).

## GitHub check (2026-12-21)
- User pushed `d38ea8a` "font size sanity": identical to paperpulp-pause-play.zip (0 differing files); builds,
  205 + 4 tests pass, release examples build, no junk tracked (.gitignore: /target, .DS_Store); LICENSE (MIT) and
  fonts' OFL.txt present.
- Found: README's `docs/images/hello_triangles.png` never existed (broken since the initial push); made it with
  `PAPERPULP_SNAPSHOT` (matches its caption). DESIGN had two stale lines (SIZE/size, tear-off); fixed.
  `instrument_bench.png` is the user's screenshot from 12-18: accurate apart from the Drive LED and the type
  scale; a fresh Mac screenshot would beat a CPU snapshot (the moment it shows is mid-story).

## Session 27: glyph keyboards (2026-12-21)
- User: tinsel's wordless keyboard settings screen (and before it, pumpkin patch's: unpublished, Windows-only) is a
  generic reusable piece we barely copied. Pumpkin patch: 1..0 toggled cultivars, Q-A-Z leaves, W-S-X flowers,
  E-D-C fruit rate, R-F-V aspect ratio; keys for planting mode, time speed, wind and weather; only Esc / Delete /
  Enter matched tinsel. User on direction: tinsel's grew organically ("top steps down"); a tall-on-top aspect key
  "might not translate"; seeing the pumpkin on the key would have settled it; "going forward we should be more
  clear about those kinds of things" → the "show the ends" rule (DESIGN §16).
- User asked whether `.glyph(pumpkin)` takes an animated jack-o'-lantern: yes; designed the glyph contract (value in,
  `Option<f32>` frames out; Reduce motion freezes the clock).
- **Built:** `KeyPos` + `Event::KeyAt` (piece.rs); desktop `key_pos` from winit `KeyCode`, sent before the `Key`,
  never with Cmd / Ctrl / Alt; desk `key_at` + `swallow_key`; `Keyboard` (widgets/keyboard.rs, replaces keydeck.rs:
  ansi / grid layouts, toggle / knob(top, bottom, home, steps) / cap / standard_exits / opens_with / glyph,
  `KeyboardHandle` messages, name bubbles, dull pulse, keep key blinks while changed, Escape restores the snapshot);
  desk overlay (`set_keyboard`, `open_keyboard`, `close_keyboard`, `keyboard_open`; modal, dimmed, faded);
  `glyph::poly_path` now pub(crate); example `glyph_keys` (a pumpkin patch); `PAPERPULP_SNAPSHOT_KEYS` (and the
  snapshot now runs the app's hook).
- Tests: 212 core (+7: knob ends / home / refusal, Escape restores / Enter keeps, commands + waiting keys + Delete
  alias, spoken names, animated vs still glyph frames, overlay opener and no double typing (the same Q types into
  an engaged note when the board is closed), engaged pad takes keys and lets go on Escape).
- Follow-up (user asked if column meters exist; they were dots filling up on the home key): now tinsel's meter:
  ticks in a METER_GAP (0.4 key) above each knob's top key, home tick taller, only the current step lit;
  `meter_ticks` (+ test that they sit in the gap, point at now, mark home). 213 core tests.
- Not yet: ISO layout. Pumpkin patch's own key choices weren't needed (the grammar is what transferred).

## Session 27b: cycle keys, lanes, pairs, looks per step, effort meter (2026-12-23)
- User: keycaps whose outline is a glowing gauge for a cycled value (0, .25, .5, .75, 1; 0.5 = right half lit);
  knob keys and ticker should look linked; a two-key horizontal adjuster with a bar at the keys' feet ({R T}, {H J});
  a simple way to change glyphs with state ("tinsel's frame rate across F1-F4 is wasteful"); tinsel's space-bar
  "drawing framework effort" bar should become a diagnostic a programmer can pop up anywhere. Shift + key steps
  back ("unless each shift is mapped to a key": in our layout Shift keys are never bindable).
- **Built:** `Event::KeyAt { pos, shift }` (desktop sends Shift; snapshot capitals = Shift); `Keyboard::cycle`,
  `pair`/`left`/`right`, `glyphs([…])`; `Role::Cycle`, `KnobKind::{Column, Pair}`, `Knob.pulse`, `place_in`,
  `ring_points` (clockwise from top centre), `Fx.ring` (toggles too), `channels`, `pair_bars`, `bind_value`,
  snapshots per bind and per knob (Escape restores cycles and pairs). Desk: `show_frame_meter`, `frame_meter_shown`,
  `frame_load`, `note_frame_work`, `draw_frame_meter`. Desktop: timing around desk.frame..submit (not the waits),
  `with_frame_meter`, `PAPERPULP_FRAME_METER`. Example glyph_keys: Wind cycle (G), Rain pair (H J), Moon cycle with
  a look per phase (M), wind streaks / rain / moon in the patch.
- Tests: 219 core (+7: cycle steps / Shift / wraps / Escape, ring geometry, pair stepping + bar + lane, pair must be
  neighbours, column lane + per-step looks, load easing). Checked renders: rings at 0, ¼, ½, ¾, 1 match the spec.
- One mistake of mine: a test that counted presses wrong (0.25 needs four to wrap, not three); the code was right.

## Session 27c: necks instead of lanes (2026-12-23)

- User's idea: linked keys open into each other "like a pore between two splitting bacteria". `channels()` (lane) is
  gone; `joins()` finds keys of one figure meeting across one gap (column top-home-bottom, pair left-right, meter tab
  to top key); `Join` carries axis, waist, fillet; `neck()` fills and strokes the fillet sides; `open_rim()` strokes
  a key's rim with gaps where its necks open (outline walked in 1.5 px steps). `meter_tabs()`: ANSI column meters
  live in a tab above the top key. Pair glyphs sit above the bar. No wiggle for joined keys; `C_FIGURE` glow.
- First render showed rims crossing the necks (translucent face can't hide them) → open rims. Second showed stray
  hooks under A→Z: staggered rows share only 0.4 key of edge, so the opening hit the corners → waist capped by
  overlap. Render after: clean (/tmp/necks.png on Q-J pressed).
- Tests: still 219 (the two lane assertions became neck/tab assertions: tab just above Q holding the ticks,
  three joins tab-Q-A-Z, pair one sideways join, grid has no tab).
- User's nudge: the pair's neck moved down to the floor (`Join::floored`: corners opened and squared, straight floor
  line, upper fillet only) so the bead slides through. Looks like one wide key notched from the top.
- Caps Lock indicator: skipped (winit doesn't report lock state; guessing from typed text is OS-particular).

## Session 28: loose ends (2026-12-23)

- User: go ahead with neighbour sharing in columns, folded labels, LED bars, keyboard layouts. Header height: user
  unsure what it means (explained in chat; not built).
- **Columns (Stack path).** Probing first showed worse than "doesn't shave": the slot path scaled all widths
  together, so at 600×300 a printer column was a 26 px pip beside a 461 px one, at 700 both switches 18 px pips.
  Now both paths call free fns `split_room` + `share_room` over `Claim`s (the old `share_with_folded` method is
  gone); a column claims with its widest piece's sizes. Test: no column below spine width, none a Pip, room used.
- **Marks.** `Piece::set_mark` (default no-op), `piece::marks_for`, `piece::spine_letters`; Accordion sets marks in
  `notify_children`. A `mark: String` field on Button, BarMeter, DialGauge, XyPlotter, Sparkline, Accordion.
  cargo_cult at 2×: Ch B T Cl. CycleButton still shows its state label's first letter (it changes with state).
  3-letter marks at 2× text could overflow a 30 px spine (not seen yet).
- **LEDs.** ToggleSwitch (both forms) and LockoutSwitch (pilot under the well); GuardSwitch deliberately not.
- **ISO.** `Layout::Iso`, `Keyboard::iso`, `KeyPos::IntlBackslash` (desktop maps it), `Slot.foot`, `foot_rect`,
  `ell_outline`, `rounded_corners`, `full_board()` replaces `== Layout::Ansi`. Test: L Enter, hash key, extra key,
  clicks on the foot, binds by place.
- Seen in passing, not fixed: cargo_cult at 2× clips "Release build" and Run target shows only "_".
- Tests: 222 core (+3) + 4 desktop.

## Session 28b: cargo_cult's Release switch and help book (2026-12-23)

- User: fix "Release build" clipping at 2× "with a nudge towards wider"; add a help book (own approximation of cargo
  help for the GUI, in a closed book). Licence note given: cargo is MIT/Apache-2.0 (no EULA); we wrote our own anyway.
- **Diagnosis, after a wrong first lever:** I first raised the switch's share (1.5, then 3): almost no change. At 2×
  the row is short, everything is Compact, and shares only split what's left after compact bases. The switch's
  compact hint (76) never covered its title (110 at 1×). Fix in the library: ToggleSwitch Open/Compact hints are
  at least title length × `text_size::UI_ADVANCE` (0.54 em, measured: titles run 0.48–0.56) × TEXT_LARGE + 20, and
  its title draws through `fit_width` ("…" instead of clipping) when squeezed anyway. Share in cargo_cult removed.
  Test checks hints against measured titles.
- **Trade at 2× in a 980 px window:** the top row is ~30 px short for all five, so the least-touched (Project tray
  at startup) folds to a spine; Run/Stop then take the spare and look big. 1× unchanged. Not "fixed": asked user.
- **Help book:** `examples/cargo_cult_help.txt` (12 sections; `---` lines are page breaks, split by line for CRLF
  checkouts), shown by a `Book` on a one-book `Shelf` in a horizontal "Output" accordion with the printer (share 3),
  so it stands closed at the printer's right edge and opens beside the output. `printer_id` became `output_id` (the
  failure question anchors there). Example test: 11 page breaks, a page per button. Facts checked against the
  example's code: --release applies to every verb (book says so), Run with no target = cargo's default.
- Run target's "_" in snapshots is the "—" placeholder before `cargo metadata` answers (snapshot = first frames).

## Note: Windows resizing (2026-12-23)

- User tried it: Windows showed only an outline while dragging, and the layout updated on release. User is fine with
  that. My note to them: live contents while dragging is a Windows setting ("Show window contents while dragging",
  under Performance Options > Visual effects; on by default, but off in Remote Desktop sessions and some VMs or
  tuned installs). If it's turned on and the window contents freeze or smear during a drag, that one is ours: try
  `window.request_redraw()` in the Resized arm. Not changed; nothing to fix unless that shows up.
- **Closed:** user ticked the setting on the PC: the layout flows during the drag, no freeze. README's Windows
  section now explains both behaviours (best appearance = live re-layout, best performance = outline, then one
  layout on release). Removed from the open list.

## Note: README screenshot (2026-12-23)

- User took a fresh instrument_bench shot on the Mac (16", small text, big screen) but prefers the current README
  image for the web; letting its age slide. It predates the LED bars and the type scale (Freq reads "2.0 Hz"
  squeezed). It's a mid-story moment (alarm latched, Carla's note, lunch bubble), which snapshot mode can't stage
  from the first frames. Refresh before a crates.io release, not before.

## Session 28c: ready for crates.io (dry run clean) (2026-12-23)

- User ran `cargo publish --dry-run` on the Mac: "dependency `paperpulp-core` does not specify a version".
- Fixed: `[workspace.dependencies]` has `paperpulp-core` / `paperpulp-wgpu` with path + version "0.1.0"; the crates
  use `.workspace = true` (desktop's dev-dependency adds `testkit-png` on top). Workspace-inherited `readme`,
  `keywords` (gui, widgets, wgpu, instruments, accessibility), `categories` (gui, graphics, rendering, visualization,
  accessibility). LICENSE copied into each crate folder (MIT's notice must travel with the code; files outside a
  crate can't be packaged). Keep the four LICENSE copies identical if it ever changes.
- `cargo publish --workspace --dry-run` here: all three verify and package (core 469 KiB compressed with fonts +
  OFL.txt, wgpu 27 KiB, desktop 53 KiB). Remaining warnings: the eight examples are left out (outside the crate
  folder). Asked the user: move them to crates/paperpulp-desktop/examples/ (shipped, docs.rs shows them) or leave.
- `cargo search`: paperpulp, paperpulp-core, paperpulp-wgpu, paperpulp-desktop all free (search itself verified).
- On the Mac, cargo refuses uncommitted changes: commit first (or `--allow-dirty` for dry runs only).

## Session 28d: examples moved into the desktop crate (2026-12-23)

- User: "i dont love moving the examples... but we might as well reorg the repo". Moved `examples/*` (8 .rs +
  cargo_cult_help.txt) to `crates/paperpulp-desktop/examples/`; removed the eight `[[example]]` entries (cargo
  discovers them). `cargo run --example X` still works from the root. DESIGN's tree and README updated.
- Dry run: no warnings at all; desktop now 18 files, 82 KiB compressed, examples included. Ready to publish
  0.1.0 once committed.

## Planned, not started: paper vaudeville (design talk, 2026-12-24)

- User's picture: a plaid, stringed paper puppet dancing a 20 s sequence on a three-layer paper vaudeville stage
  (backdrop; chair + dancer; front curtain that opens/closes); chair moves. Poseable feet, hands, head, eyes,
  mouth (upper/lower lip). z/x step keyframes back/forward; a/s change the step; q/e or the wheel move the selected
  object in depth. Pendulum physics between keys, rubber bands pulling toward the next key. Unbound keys invisible.
- Agreed so far:
  - Key times are integer frames at 60 fps (0..1200 for 20 s), never float seconds. Step ladder for a/s, in
    frames: 1, 2, 3, 4, 5, 6, 10, 12, 15, 20, 30, 60, 120, 180, 240, 300 (divisors of 60 to 30, then 1–5 s).
    Shown as "15 f · 0.25 s". Physics substeps divide a frame (e.g. 4 × 1/240 s).
  - It's a PaperPulp demo: no exporting the dance (video or otherwise), no 24 fps. Plain 60 fps frames, no 120 Hz
    tick base.
  - Saving: one dance, one slot. Enter opens a load/save menu (Enter already means "keep" on glyph keyboards,
    so it reads the same). A text file in our settings format; reuse save_sheet.rs where it fits.
  - "It's a demo: good, not commercial grade." Stage code in PaperPulp should be easy to edit, little boilerplate.
  - Face: an adjustable line-of-sight point; expressions surprise, scared, mad, happy, suave, normal; eyes closed.
    (Proposed: expression and eyes-closed as separate channels, so happy-with-eyes-closed exists; the head turns
    part way toward the gaze point, lagging the eyes.)
  - Physics lean human (gravity, momentum, elbows/knees bend one way, feet stay on the stage floor), with a nod
    to a stringed paper puppet (the strings carry the weight, so no balance simulation). So keys are targets the
    body is pulled toward, arriving with natural lag/overshoot ("loose", answered).
  - The dance can be saved and replayed. No sound.
  - (29) Big eyes (appeal, and gaze must read at the back of the stage at 0.55 scale). Proposed brows: they carry
    mad vs scared vs surprised. A dance partner: a second puppet (own channels, own plaid); holding hands as a
    target the hand is pulled toward, not a rigid link (a linked pair is the chained-pendulum tuning trap again);
    gaze can be keyed to "look at partner". Chair liked as is.
  - The partner: "a pinker plaid-er princess". Same rig as the dancer; costume differs: a pink tartan dress
    (Sett::Candy) whose skirt is one rigid part pinned at the hips (a single pendulum, so a twirl swings it), a
    paper crown, long hair as one rigid part pinned at the head. Rig + costume kept separate in code.
  - Depth: smooth. Five stops that q/e snap to for the demo; underneath a continuous depth (user floated ~20 layers
    for smoother movement; proposed: just a float, draw order sorted by depth each frame, size and height on stage
    following depth).
  - Collisions are fudged: an impact wobble (an Impulse spring) and a twist about the piece's vertical axis
    (horizontal squash by cos θ plus a slight skew, reading as the paper turning away). No real collision solve.
  - No segmented paper droop (user's call: chained pendulums are chaotic and a tuning nightmare; not needed for a
    demo). Limbs stay rigid paper parts pinned at joints: two segments per arm/leg, as planned.
  - Default step 15 frames, easy to change (a/s, and one constant).
  - A dialogue track: the actor says or thinks things on the timeline (speech/thought bubbles keyed like any other
    channel, text + kind + how long). Reuse bubble.rs; lines land in the desk's dialogue log (What button).
    Proposed: on the stage, a secondary click on the actor adds a say/think at the current frame.
- Proposed (not yet confirmed): per-channel keys (each joint angle, position, depth, curtain, chair has its own
  sorted keys) rather than whole-pose keyframes; deterministic sim recomputed from the start or from 1 s
  checkpoints when scrubbing; key pose shown as a ghost beside the simulated puppet; two-bone IK for dragging
  hands/feet; face parts on glyph-keyboard knobs; selection by capture triangles (hit test + silhouette glow).
  Milestones: stage → puppet → timeline → physics → save/play.
- Open questions to the user: what a secondary click means off the stage (menu vs thought bubble). Decided: an example inside PaperPulp; Stage + timeline become library pieces,
  the puppet rig and its physics start in the example's file.

## Session 29: the stage, milestone 1 of the vaudeville (2026-12-24)

- User: "go" on milestone 1 (stage, props, depth, selection, curtain, bumps; no puppet/timeline/physics yet).
- New `widgets/stage.rs` (`Stage`, `Prop`, `PropCtx`, `DEPTH_STOPS`), `Canvas::fill_polygon`, example
  `vaudeville` (chair + plaid stand-in figure). See DESIGN §19.
- Mistakes on the way: (1) the first desk render "couldn't select": my scripted click landed in the sliver between
  torso and arm, and shape hit-testing rightly said no; (2) the first halo swelled the silhouette about its middle,
  so glow drifted off the head and feet; replaced by 8 compass-point nudges.
- Stage's spine fold draws the title's first letter (doesn't take a mark yet). The stage takes keys only while
  engaged (click, or focus + Enter/Space); Escape lets go.
- Tests: 230 core (+7 stage), 4 desktop, 1 vaudeville + 5 cargo_cult example tests.
- Next (milestone 2): the puppet rig (rigid paper parts pinned at joints, two-bone IK for drag, face with gaze
  point, expressions, eyes-closed channel).

## Session 29b: the puppets, milestone 2 (2026-12-24)

- User: "go ahead". `Look` trait in stage.rs (see DESIGN §19); puppets in the vaudeville example: dancer and
  princess, rig + face + costumes, poses held still (no keys/physics yet). Keys on a selected puppet: 1–6
  expressions, B eyes. User on the faces: "instantly more love-able ... The expressions are great."
- Mistakes on the way: `Rect::union` ignores zero-size rects, so folding points into a drawn extent did nothing
  (min/max by hand); out-of-reach IK aimed the forearm at the far target (kinked arm; test caught it); neck strip
  drawn over the collar; suave's half-lid didn't read (lid line added); surprised mouth was a D (corners sink
  with openness).
- User's requests for milestone 3 (timeline), arrived mid-build: a draggable bead-on-a-line time slider under the
  pelmet; closing then opening the curtain plays at normal speed until anything else is clicked or touched.
  Question asked: does that play start from the beginning or from where the bead is?
- Tests: 232 core (+2 stage Look tests), 4 desktop, 6 vaudeville, 5 cargo_cult.

## Session 29c: the timeline, milestone 3 (2026-12-24)

- User: "go ahead" with the bead line and keyframe playback, plus (mid-build) "1234567 numbers above our puppets
  when the heads are selected". My call, told to the user: reopening the curtain plays from the top (not from the
  bead); one line to change if they'd rather.
- New `widgets/timeline.rs`; Stage gains tracks per prop, auto-keying (`edit`, `key_changes`), `set_frame`,
  `play_from_top`, `stop`, the bead line; `Look` gains `pose` / `set_pose` / `stepped`. Puppets expose 14
  channels and the number row (chips clickable; 7 = eyes; B still works). See DESIGN §19.
- Mistakes on the way: a borrow clash in the key fallthrough; the gaze ring sits on the face when looking out, so
  a click on the face grabbed the gaze, not the head, and the row never showed (now any click on the head shows
  it); the bead line first ran through the pelmet's scallops.
- Tests: 239 core (+5 stage timeline, +3 timeline), 4 desktop, 9 vaudeville (incl. key-then-play end to end), 5
  cargo_cult.
- Next (milestone 4): physics between keys (pendulum swing and momentum, rubber bands toward the next key,
  deterministic fixed steps, recomputed from the start or 1 s checkpoints when scrubbing). Then milestone 5:
  Enter opens load/save, one dance in one slot.

## Session 29d: the line in the curtain, the Stagehand's Book (2026-12-24)

- User: raise the line and bead into the red pelmet under the title, make them glow as an obvious control; the
  folded side bar should fold out further with instructions. I started reading the Preferences pocket (the "side
  bar" is the shared reader-preferences pocket), user said "stop", then: "just add a closed stage hand help book
  to the right side... rather than repipe our accessibility menu". Done that way: nothing in prefs changed.
- `vaudeville_help.txt` (9 pages, `---` breaks, CRLF-safe loader as in cargo_cult) shown by a `Book` on a
  one-book `Shelf`, closed at the right. Window 900 × 580. Example test: 8 breaks, the main topics present.
- User: "a great one showcasing what paperpulp and a triangle interface does really well ... much better than
  hello triangle in many ways." Worth considering it for the README's lead picture someday.

## Session 29e: a "Close book" button on every book's last page (2026-12-24)

- User: "a concession to first time users that don't know what the star menu even is". `Book::paint_page` draws a
  "Close book" pill where the last page's number would be; `Book::input` checks `on_close_pill` (any showing slot
  that is the last page) before turning pages, and does `Leaf::Close` (shelf: back on it; no shelf: folds).
  Lettering in page ink, outline in folio ink. Test: a two-book shelf, take one down, click the pill, back on.
- Notebook doesn't have it (a notebook is written in, its "last page" moves); ask if wanted.
- False alarm on the way: my scripted spine click "didn't open" the book because I clicked 5 frames in, while the
  layout was still folding the book shut (it was Compact for those frames); a click after it settles works.

## Session 29f: the Stagehand's Book sells PaperPulp (2026-12-24)

- User: the book should sell PaperPulp more: triangles make selecting easy, menus on objects make stage direction
  easy, interfaces can be non-standard. Replaced the last page with three: "Made of triangles" (shape picking,
  the glow from the same triangles, letters too), "Controls where the action is" (number row, gaze ring, bead,
  curtain; unusual when the work calls for it, plain when not, readable aloud either way), "Behind the scenes"
  (pins, faces as numbers, whole frames). Claims kept to what the demo really does. 11 pages; test updated.

## Session 29g: star menus on props (2026-12-24)

- User: "do we/should we write star menu code for objects? I guess we should" then "go ahead. Most of this should
  land in paperpulp and only a few lines in our vaudeville demo." Library: `Look::menu` / `Look::menu_pick`, the
  stage's own petals, the star drawn and hit-tested, `take_radial_request`, picks applied in `step` (DESIGN §19).
  Demo: ~25 lines (Face branch, Look at audience, Stand up straight) plus a test. Book's Faces page mentions the
  star. Right-click to open it waits for a secondary-click event (none exists yet).
- Tests: 241 core (+1), vaudeville 11 (+1).

## Session 29h: back to publishing (2026-12-24)

- User: "I love this demo ... likely a good GUI stopping point for us. And we return to publishing to crates.io".
  Vaudeville milestones 4 (physics) and 5 (Enter: load/save) stay planned in the notes above.
- Pre-publish fixes: two broken rustdoc links to `Book` (desk.rs, bubble.rs): `cargo doc --workspace --no-deps`
  now has no warnings (docs.rs builds these). README pictures now absolute
  (`https://github.com/cancellogic/paperpulp/raw/HEAD/docs/images/...`): crates.io shows the README from inside each
  crate's folder, where relative `docs/images/...` paths would likely break. CHANGELOG.md added (0.1.0 = first
  release). Asked the user about the bare `paperpulp` name (a small facade crate).

## Session 29i: the `paperpulp` front-door crate (2026-12-24)

- User: "yes please" to a facade under the free bare name. `crates/paperpulp`: re-exports `paperpulp_core::*` at the
  root plus `DesktopApp`, `show`, `voice`, `HostEvent`, the fallback-font helpers; its `prelude` is the desktop
  prelude. Features `clipboard` / `accessibility` (default) pass through to paperpulp-desktop.
- Caught: cargo IGNORES a member's `default-features = false` when the workspace dependency doesn't say it (warned
  "could become a hard error"); so `workspace.dependencies.paperpulp-desktop` has `default-features = false` and
  the facade picks features. Verified with `cargo tree -f "{p} [{f}]"`: on = [accessibility, clipboard], off = [].
- README: `cargo add paperpulp`; snippets use `paperpulp::`; workspace table row; 9 examples; DESIGN, HANDOFF,
  LICENSE and OFL links absolute (`blob/HEAD`), as relative ones break on crates.io. CHANGELOG mentions it.
- Dry run: four crates, uploaded core → wgpu → desktop → paperpulp.

## Pre-publish checklist (before GitHub / crates.io)
- [x] (user ran instrument_bench on the Mac, Windows and the Pi, sessions 25–28) **Run the bench on a real display.** The desktop event-loop changes (sleep until due, focus handling) and all
      the gauge/chart visuals were only checked headlessly. Check responsiveness, focus loss, the 2 Hz flash, and resizing.
- [x] **LICENSE file** (MIT), holder "Dustan D" to match the GitHub repo's own LICENSE.
- [x] **Bundled fonts:** OFL.txt added (verified from upstream). Was: `AtkinsonHyperlegibleNext.ttf` / `AtkinsonHyperlegibleMono.ttf`. I believe these are under the
      SIL Open Font License, which requires shipping the OFL text with them. Verify, and add `assets/fonts/OFL.txt`.
- [x] **README.md** written; `repository` set. Still to add: `readme`, `keywords`, `categories` in Cargo.toml.
- [x] **Path dependencies need versions to publish** (28c, via workspace.dependencies): `paperpulp-core = { path = "../paperpulp-core", version = "0.1.0" }`
      (same for `paperpulp-wgpu`). Publish order: core → wgpu → desktop.
- [x] (28d: moved into crates/paperpulp-desktop/examples) **Examples live outside the crate directory** (`../../examples/*.rs` in paperpulp-desktop). `cargo package` only
      includes files under the crate root. Check with `cargo publish --dry-run -p paperpulp-desktop`.
- [x] `cargo search paperpulp` to confirm the names are free (28c: all four free).
- [x] (29h: CHANGELOG.md written for 0.1.0 as a first release; this internal list kept for the author's own apps)
      **Breaking changes this session, for a CHANGELOG:** `Desk::focus()` is `None` while the focus is on a pocket or
      a bubble (it's a place now); `TextEngine::layout_run` returns `PlacedGlyph` (crate-private); new default feature
      `bitmap-emoji` pulls in `png`. Earlier: `Piece::next_frame_in` now defaults to still (INFINITY); `Var<T>` and `BoundPiece::Value` require `PartialEq`; `Desk::add` returns `PieceId`; `Desk::popup` returns `PopupHandle`; `DialGauge` takes engineering units; `GaugeZone`/`with_zone`
      removed; `RotaryChart::new` takes `ChartVar` (not `ScopeVar`); the radial launch moved from private mailboxes to
      `Piece::take_radial_request`; `Desk::add_pocket` returns `PocketId`. New trait hooks: `next_frame_in`,
      `take_radial_request`, `layout_weight`, `stack_kind`. New: bubbles (`say`/`think`/`voice`, `Speaker`, `Answer`).

## Confessions / not verified
- **Nothing from sessions 24–25 has been run on a real display.** Headless tests and renders only. On the Pi please
  check: still windows idle near 0 % GPU; Tab / Shift+Tab around scrunch_bench (pockets, bubbles in the Help tour);
  in instrument_bench, Enter on the "Freq" number then arrows; and whether Raspberry Pi OS ships
  `fonts-noto-color-emoji` (if not: `sudo apt install fonts-noto-color-emoji`).
- Sweep gradients ignore a transform's rotation; radial gradients under a skew are approximate. No COLRv1 font was
  tested beyond the fixture (Noto Color Emoji here is the CBDT build).
- The mosaic is fixed at 32 cells whatever the drawn size: a 200 px emoji will look tiled.

## Next steps (suggested order)
0. On the Pi: `PAPERPULP_X11=1 LECTURNER=... LECTURNER_DIR=... cargo run --release --example read_aloud`, drag a
   PDF from the file manager. Check the glow, the drop, and that lecturner's output streams.
1. Pi re-measure after sessions 24–25 (idle GPU, keyboard walk, fallback fonts' startup time and memory).
2. A textured-quad primitive, designed on purpose (photos, big emoji, the plant sign) — or decide the mosaic is enough.
3. Chart `.with_range(lo, hi)`; hour labels on chart paper (wall-clock offset, RTC-less Pis).
4. Pre-publish checklist above.

## Orientation
- The chart's math lives in the roadmap comment at the top of `chart.rs`; `paper_angle()` is the invariant.
  If anything about the chart ever looks wrong again, check whether both ink and grid still call it.
- `PEN_ANGLE` is a constant; the solenoid layout assumes 3 o'clock.
- Larger context: `paperpulp-core` is already the standalone GUI extracted from tinsel's `pulp`
  (deps: lyon, ttf-parser, bytemuck). Still open: auditing whether any tinsel assumptions leak into core.
