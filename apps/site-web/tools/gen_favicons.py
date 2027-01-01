#!/usr/bin/env python3
"""Website favicons: the existing white Fraglink mark on a dark tile.
Usage: python3 apps/site-web/tools/gen_favicons.py (needs cairosvg and Pillow)."""
import io
from pathlib import Path
import cairosvg
from PIL import Image

ASSETS = Path(__file__).resolve().parents[1] / "static" / "assets"

def render(svg, width, height=None):
    kw = {"output_width": width}
    if height is not None:
        kw["output_height"] = height
    return Image.open(io.BytesIO(cairosvg.svg2png(bytestring=svg.encode(), **kw))).convert("RGBA")

def main():
    mark = (ASSETS / "media" / "fraglink-mark-white.svg").read_text(encoding="utf-8").strip()
    big = render(mark, 1280, 1080)
    left, top, right, bottom = big.getchannel("A").getbbox()
    # mark.svg and the white mark share viewBox="-4 -4 128 108"
    x0, y0 = -4 + left / 10, -4 + top / 10
    x1, y1 = -4 + right / 10, -4 + bottom / 10
    scale = 144 / (x1 - x0)
    tx = 96 - scale * (x0 + x1) / 2
    ty = 96 - scale * (y0 + y1) / 2
    inner = mark[mark.index(">") + 1:mark.rindex("</svg>")]

    def tile(radius):
        return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 192 192">'
                f'<rect width="192" height="192" rx="{radius}" fill="#0D121C"/>'
                f'<g transform="translate({tx:.3f} {ty:.3f}) scale({scale:.6f})">{inner}</g></svg>\n')

    svg = tile(30)
    (ASSETS / "favicon.svg").write_text(svg, encoding="utf-8")
    for n in (32, 48, 96, 192):
        render(svg, n, n).save(ASSETS / f"favicon-{n}.png", optimize=True)
    # iOS rounds the corners itself, so this tile fills the whole square.
    render(tile(0), 180, 180).convert("RGB").save(ASSETS / "apple-touch-icon.png", optimize=True)

if __name__ == "__main__":
    main()
