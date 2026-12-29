#!/usr/bin/env python3
"""Rebuild the web fonts and print their @font-face rules.
Usage: python3 subset_fonts.py <folder with the original TTFs>    (needs fonttools and brotli)

Each face is split in two by unicode-range: "latin" (with every symbol the site itself uses)
and "rest" (every other glyph in the original), which a browser fetches only when a page
shows one of those characters. Nothing is dropped, except that widths other than normal and
weights under 400, which no stylesheet asks for, are removed from the variable fonts.
IBM Plex has the Reserved Font Name "Plex" (OFL), so these changed copies are renamed."""
import glob, io, os, sys
from fontTools.subset import Options, Subsetter
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

SITE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(SITE, "static", "assets", "fonts")
# source file, output name, new family (None keeps it), axis limits, CSS family, CSS weight
FACES = [
    ("SpaceGrotesk", "SpaceGrotesk", None, {"wght": (400, 700)}, "Space Grotesk", "400 700"),
    ("IBMPlexSans", "FraglinkSans", "Fraglink Sans", {"wght": (400, 700), "wdth": 100}, "Fraglink Sans", "400 700"),
    ("IBMPlexMono-Regular", "FraglinkMono-Regular", "Fraglink Mono", None, "Fraglink Mono", "400"),
    ("IBMPlexMono-Medium", "FraglinkMono-Medium", "Fraglink Mono", None, "Fraglink Mono", "500"),
]


def latin():
    cps = set(range(0x20, 0x7F)) | set(range(0xA0, 0x100)) | set(range(0x2000, 0x2070)) | {0x131, 0x152, 0x153, 0x2C6, 0x2DA, 0x2DC, 0x20AC, 0x2122, 0x2212}
    for pattern in ("*.html", "pages/*.html", "static/assets/*.js", "static/assets/*.css"):
        for path in glob.glob(os.path.join(SITE, pattern)):
            cps |= {ord(c) for c in open(path, encoding="utf-8").read() if ord(c) > 0x7F}
    return cps


def ranges(cps):
    spans = []
    for c in sorted(cps):
        if spans and c == spans[-1][1] + 1:
            spans[-1][1] = c
        else:
            spans.append([c, c])
    return ",".join(f"U+{a:X}" if a == b else f"U+{a:X}-{b:X}" for a, b in spans)


def rename(font, family):
    for rec in font["name"].names:
        if rec.nameID in (0, 7, 8, 9, 10, 11, 12, 13, 14):  # copyright, trademark and licence stay
            continue
        text = rec.toUnicode()
        new = text.replace("IBM Plex Sans", family).replace("IBM Plex Mono", family)
        new = new.replace("IBMPlexSans", family.replace(" ", "")).replace("IBMPlexMono", family.replace(" ", ""))
        new = new.replace("IBMPlex", "Fraglink").replace("Plex", "Fraglink")
        if new != text:
            rec.string = new


def main(src):
    core = latin()
    for name, out, family, limits, css_family, weight in FACES:
        font = TTFont(os.path.join(src, name + ".ttf"), recalcTimestamp=False)
        if limits:
            font = instantiateVariableFont(font, limits)
        if family:
            rename(font, family)
        buf = io.BytesIO()
        font.save(buf)
        have = set(font.getBestCmap())
        for part, cps in (("latin", have & core), ("rest", have - core)):
            copy = TTFont(io.BytesIO(buf.getvalue()), recalcTimestamp=False)
            opts = Options()
            opts.layout_features = ["*"]
            opts.name_IDs = ["*"]
            opts.name_languages = ["*"]
            opts.notdef_outline = True
            sub = Subsetter(opts)
            sub.populate(unicodes=cps)
            sub.subset(copy)
            copy.flavor = "woff2"
            copy.save(os.path.join(OUT, f"{out}-{part}.woff2"))
            print(f'@font-face{{font-family:"{css_family}";src:url("/assets/fonts/{out}-{part}.woff2") format("woff2");'
                  f"font-weight:{weight};font-display:swap;unicode-range:{ranges(cps)}}}")


if __name__ == "__main__":
    main(sys.argv[1])
