#!/usr/bin/env python3
"""Render a SwarmHUD cell dump (swarmhud --dump-json) to PNG with a given font file.

Pixel-exact: each cell is cell_w x cell_h pixels, glyphs drawn without anti-aliasing
(as a bitmap font looks in Ghostty at 1x). Bold is synthesised by a 1 px overdraw, like
Ghostty's synthetic bold. Glyphs missing from the font are drawn as a magenta box so
coverage gaps are visible (a real terminal would substitute a fallback font there).

usage: render_png.py DUMP.json FONT_FILE SIZE CELL_W CELL_H OUT.png [--scale N] [--baseline PX]
       render_png.py --coverage FONT_FILE [DUMP.json ...]
"""
import json
import sys

from PIL import Image, ImageDraw, ImageFont
from fontTools.ttLib import TTFont


def cmap_of(path):
    f = TTFont(path, fontNumber=0)
    cps = set()
    for t in f["cmap"].tables:
        cps.update(t.cmap.keys())
    return cps


def hexrgb(h, default):
    if len(h) == 6:
        return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))
    return default


def render(dump, font_path, size, cw, ch, out, scale=1, baseline=None):
    d = json.load(open(dump))
    cols, rows = d["cols"], d["rows"]
    canvas = hexrgb(d["canvas"], (0, 0, 0))
    img = Image.new("RGB", (cols * cw, rows * ch), canvas)
    dr = ImageDraw.Draw(img)
    dr.fontmode = "1"
    font = ImageFont.truetype(font_path, size)
    have = cmap_of(font_path)
    asc, _desc = font.getmetrics()
    yoff = 0 if baseline is None else baseline - asc
    missing = {}
    for y, row in enumerate(d["cells"]):
        for x, (sym, fg, bg, bold) in enumerate(row):
            px, py = x * cw, y * ch
            dr.rectangle([px, py, px + cw - 1, py + ch - 1], fill=hexrgb(bg, canvas))
            if sym == " " or sym == "":
                continue
            col = hexrgb(fg, (255, 255, 255))
            cp = ord(sym[0])
            if cp not in have:
                missing[sym] = missing.get(sym, 0) + 1
                dr.rectangle([px + 1, py + 2, px + cw - 2, py + ch - 3], outline=(255, 0, 255))
                continue
            dr.text((px, py + yoff), sym, font=font, fill=col)
            if bold:
                dr.text((px + 1, py + yoff), sym, font=font, fill=col)
    if scale > 1:
        img = img.resize((img.width * scale, img.height * scale), Image.NEAREST)
    img.save(out)
    return missing


def coverage(font_path, dumps):
    have = cmap_of(font_path)
    chars = set()
    for p in dumps:
        d = json.load(open(p))
        for row in d["cells"]:
            for c in row:
                if c[0].strip():
                    chars.add(c[0])
    nonascii = sorted(c for c in chars if ord(c[0]) > 126)
    miss = [c for c in nonascii if ord(c[0]) not in have]
    return nonascii, miss


if __name__ == "__main__":
    a = sys.argv[1:]
    if a and a[0] == "--coverage":
        used, miss = coverage(a[1], a[2:])
        print(json.dumps({"font": a[1], "non_ascii_used": "".join(used), "missing": "".join(miss),
                          "missing_codepoints": ["U+%04X" % ord(c) for c in miss]}, ensure_ascii=False))
        sys.exit(0)
    if len(a) < 6:
        print(__doc__)
        sys.exit(2)
    scale = int(a[a.index("--scale") + 1]) if "--scale" in a else 1
    base = int(a[a.index("--baseline") + 1]) if "--baseline" in a else None
    m = render(a[0], a[1], int(a[2]), int(a[3]), int(a[4]), a[5], scale, base)
    print(json.dumps({"out": a[5], "missing": m}, ensure_ascii=False))
