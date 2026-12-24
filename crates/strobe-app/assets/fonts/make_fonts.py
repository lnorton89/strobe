"""Cuts the two static UI faces from Google Sans Flex (D1250).

Source: google/fonts, ofl/googlesansflex, the variable
GoogleSansFlex[ROND,opsz,slnt,wdth,wght].ttf (release v5.000), SIL OFL 1.1
with no Reserved Font Name (OFL.txt beside this file). Run with fonttools
4.x:

    python make_fonts.py <path to the variable font> <this folder>

For each weight it (1) pins opsz=17, wdth=92, ROND=0, slnt=0 (width 92 sets
text as wide as Roboto, which the layout was built around); (2) points
the digits' cmap entries at their tabular glyphs, because egui cannot ask
for `tnum`; (3) gives the font Roboto's line box, so rows keep their
heights; (4) subsets to the Latin, punctuation and symbol ranges below.
"""

import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

UNICODES = (
    "U+0000-024F,U+0259,U+02B0-036F,U+1E00-1EFF,U+2000-209F,U+20A0-20CF,"
    "U+2100-22FF,U+25A0-25FF,U+FEFF,U+FFFD"
)
FACES = {"Regular": 400, "Medium": 500}
OPTICAL_SIZE = 17
WIDTH = 92


def tabular_digits(font):
    """Maps 0-9 to the glyphs `tnum` would substitute."""
    gsub = font["GSUB"].table
    swap = {}
    for record in gsub.FeatureList.FeatureRecord:
        if record.FeatureTag == "tnum":
            for index in record.Feature.LookupListIndex:
                for sub in gsub.LookupList.Lookup[index].SubTable:
                    swap.update(getattr(sub, "ExtSubTable", sub).mapping)
    for table in font["cmap"].tables:
        if table.isUnicode():
            for digit in map(ord, "0123456789"):
                if digit in table.cmap:
                    glyph = table.cmap[digit]
                    table.cmap[digit] = swap.get(glyph, glyph)
    # Instancing rounds each glyph's advance on its own; make them one.
    digits = [font.getBestCmap()[digit] for digit in map(ord, "0123456789")]
    metrics = font["hmtx"].metrics
    widest = max(metrics[glyph][0] for glyph in digits)
    for glyph in digits:
        metrics[glyph] = (widest, metrics[glyph][1])


def roboto_line_box(font):
    """Sets ascender and descender to Roboto's 1900 and 500 of 2048."""
    upm = font["head"].unitsPerEm
    ascent, descent = round(upm * 1900 / 2048), round(upm * 500 / 2048)
    hhea, os2 = font["hhea"], font["OS/2"]
    hhea.ascent, hhea.descent, hhea.lineGap = ascent, -descent, 0
    os2.sTypoAscender, os2.sTypoDescender, os2.sTypoLineGap = ascent, -descent, 0
    os2.usWinAscent, os2.usWinDescent = ascent, descent


def make(source, folder, name, weight):
    font = instancer.instantiateVariableFont(
        TTFont(source),
        {"wght": weight, "opsz": OPTICAL_SIZE, "wdth": WIDTH, "ROND": 0, "slnt": 0},
        updateFontNames=False,
    )
    tabular_digits(font)
    roboto_line_box(font)
    options = subset.Options()
    options.layout_features = ["ccmp", "locl", "kern", "mark", "mkmk", "liga", "calt"]
    # Keep the copyright and licence records (name IDs 0, 13, 14).
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.notdef_outline = True
    cut = subset.Subsetter(options)
    cut.populate(unicodes=subset.parse_unicodes(UNICODES))
    cut.subset(font)
    font.recalcTimestamp = False
    font.save(Path(folder) / f"GoogleSansFlex-{name}.ttf")


if __name__ == "__main__":
    for face, wght in FACES.items():
        make(sys.argv[1], sys.argv[2], face, wght)
