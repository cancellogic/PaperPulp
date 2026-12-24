# Changelog

## 0.1.0 (first release)

PaperPulp is a GUI library of paper and triangles: pieces that fold to fit their window, instruments that do what
the real ones do, and interfaces that can be as unusual as the job needs.

- **paperpulp:** the front door, one dependency: everything in `paperpulp-core` plus the desktop host
  (`use paperpulp::prelude::*;`, `paperpulp::show(...)`).
- **paperpulp-core:** the headless core. The desk and its folding layout (accordions, pockets, shelves), the pieces
  (gauges, dials, switches, books, notebooks, the teleprinter, charts, glyph keyboards, the paper stage), speech and
  thought bubbles, star menus, OKLCH colour, vector text, Read aloud and screen-reader descriptions, and a CPU
  rasterizer for tests.
- **paperpulp-wgpu:** a thin single-pipeline wgpu renderer.
- **paperpulp-desktop:** the batteries-included winit + wgpu host (clipboard, AccessKit, system voice), and nine
  examples, from `hello_triangles` to `vaudeville`.

Before 0.1.0 the API changed freely inside the author's own apps; from here on, breaking changes will be listed in
this file.
