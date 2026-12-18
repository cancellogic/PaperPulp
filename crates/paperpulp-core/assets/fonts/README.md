# Bundled fonts

PaperPulp embeds two fonts by default (cargo features `font-ui` and `font-mono`):

| File | Font | Source |
|---|---|---|
| `AtkinsonHyperlegibleNext.ttf` | Atkinson Hyperlegible Next, variable weight | https://github.com/googlefonts/atkinson-hyperlegible-next |
| `AtkinsonHyperlegibleMono.ttf` | Atkinson Hyperlegible Mono, variable weight | https://github.com/googlefonts/atkinson-hyperlegible-next-mono |

Both were designed for the Braille Institute for maximum legibility, and both are licensed under the
**SIL Open Font License 1.1**, not under PaperPulp's MIT license. The full license text, with both copyright notices,
is in [`OFL.txt`](OFL.txt). The files are unmodified upstream releases.

Turn the features off to ship your own fonts instead (`TextEngine::set_font_bytes`).
