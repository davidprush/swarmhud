#!/usr/bin/env python3
"""Stack the same chat-pane region rendered with two fonts, for the S1 font comparison.

usage: font_compare.py A.png A_CELL_W A_CELL_H B.png B_CELL_W B_CELL_H COLS ROW0 ROW1 OUT.png [LABEL_A LABEL_B]
Crops columns 0..COLS and rows ROW0..ROW1 (cells) from each render, scales each by 2 (nearest),
and stacks them vertically with a label strip.
"""
import sys
from PIL import Image, ImageDraw

a, aw, ah, b, bw, bh, cols, r0, r1, out = sys.argv[1:11]
la = sys.argv[11] if len(sys.argv) > 11 else a
lb = sys.argv[12] if len(sys.argv) > 12 else b
aw, ah, bw, bh, cols, r0, r1 = map(int, (aw, ah, bw, bh, cols, r0, r1))
A = Image.open(a).crop((0, r0 * ah, cols * aw, r1 * ah))
B = Image.open(b).crop((0, r0 * bh, cols * bw, r1 * bh))
A = A.resize((A.width * 2, A.height * 2), Image.NEAREST)
B = B.resize((B.width * 2, B.height * 2), Image.NEAREST)
W = max(A.width, B.width)
strip = 28
img = Image.new("RGB", (W, A.height + B.height + 2 * strip), (8, 14, 25))
d = ImageDraw.Draw(img)
try:
    from PIL import ImageFont
    lf = ImageFont.load_default(size=18)
except Exception:
    lf = None
d.text((8, 4), la, fill=(94, 225, 255), font=lf)
img.paste(A, (0, strip))
d.text((8, strip + A.height + 4), lb, fill=(94, 225, 255), font=lf)
img.paste(B, (0, 2 * strip + A.height))
img.save(out)
print(out, img.size)
