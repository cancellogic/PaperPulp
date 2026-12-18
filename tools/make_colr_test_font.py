#!/usr/bin/env python3
"""Build the tiny COLR test font used by paperpulp-core's colour-glyph tests (needs fontTools).

  python3 tools/make_colr_test_font.py crates/paperpulp-core/tests/fixtures/colr_test.ttf

Glyphs (1000 units per em):
  'A' -> COLR v0: a red square layer over a blue square layer's corner, plus a foreground-colour bar.
  'B' -> COLR v1: one square filled with a linear gradient, red at the left edge to green at the right.
  'x' -> a plain outline (no colour), to check ordinary glyphs still use the text colour.
"""
import sys
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.colorLib.builder import buildCOLR, buildCPAL
from fontTools.ttLib.tables import otTables as ot


def rect(x0, y0, x1, y1):
    pen = TTGlyphPen(None)
    pen.moveTo((x0, y0)); pen.lineTo((x0, y1)); pen.lineTo((x1, y1)); pen.lineTo((x1, y0)); pen.closePath()
    return pen.glyph()


def empty():
    return TTGlyphPen(None).glyph()


names = [".notdef", "A", "B", "x", "sq_big", "sq_small", "bar", "sq_grad", "question"]
fb = FontBuilder(1000, isTTF=True)
fb.setupGlyphOrder(names)
fb.setupCharacterMap({ord("A"): "A", ord("B"): "B", ord("x"): "x", ord("?"): "question"})
glyphs = {
    ".notdef": empty(), "A": empty(), "B": empty(),
    "x": rect(100, 0, 500, 500),
    "sq_big": rect(0, 0, 800, 800),
    "sq_small": rect(400, 400, 800, 800),
    "bar": rect(0, 0, 800, 100),
    "sq_grad": rect(0, 0, 1000, 800),
    "question": rect(200, 0, 400, 700),
}
fb.setupGlyf(glyphs)
fb.setupHorizontalMetrics({n: (1000, 0) for n in names})
fb.setupHorizontalHeader(ascent=900, descent=-200)
fb.setupNameTable({"familyName": "PaperPulp COLR Test", "styleName": "Regular"})
fb.setupOS2(sTypoAscender=900, sTypoDescender=-200, usWinAscent=900, usWinDescent=200)
fb.setupPost()

# Palette 0: blue, red (sRGB, 0..1, alpha last).
fb.font["CPAL"] = buildCPAL([[(0.0, 0.0, 1.0, 1.0), (1.0, 0.0, 0.0, 1.0), (0.0, 1.0, 0.0, 1.0)]])
fb.font["COLR"] = buildCOLR(
    {
        # v0: list of (layer glyph, palette index); 0xFFFF = the text's colour.
        "A": [("sq_big", 0), ("sq_small", 1), ("bar", 0xFFFF)],
        # v1: a glyph clip filled with a linear gradient.
        "B": {
            "Format": ot.PaintFormat.PaintGlyph,
            "Glyph": "sq_grad",
            "Paint": {
                "Format": ot.PaintFormat.PaintLinearGradient,
                "ColorLine": {"ColorStop": [(0.0, 1), (1.0, 2)]},
                "x0": 0, "y0": 0, "x1": 1000, "y1": 0, "x2": 0, "y2": 1000,
            },
        },
    }
)
fb.save(sys.argv[1] if len(sys.argv) > 1 else "colr_test.ttf")
