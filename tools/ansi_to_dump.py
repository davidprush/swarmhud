#!/usr/bin/env python3
"""Convert a tmux 'capture-pane -p -e' dump (SGR escapes) of a real PTY into SwarmHUD's cell-dump JSON,
so tools/render_png.py can draw it. Handles 24-bit, 256-colour and 16-colour SGR plus bold.
usage: ansi_to_dump.py CAPTURE.ansi COLS ROWS CANVAS_HEX OUT.json"""
import json, re, sys
src, cols, rows, canvas, out = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4].lstrip('#'), sys.argv[5]
BASE16 = ["000000","800000","008000","808000","000080","800080","008080","c0c0c0","808080","ff0000","00ff00","ffff00","0000ff","ff00ff","00ffff","ffffff"]
def c256(n):
    if n < 16: return BASE16[n]
    if n < 232:
        n -= 16; v = [0, 95, 135, 175, 215, 255]
        return "%02x%02x%02x" % (v[n // 36], v[(n // 6) % 6], v[n % 6])
    g = 8 + (n - 232) * 10; return "%02x%02x%02x" % (g, g, g)
DEF_FG = "ffffff"
lines = open(src, encoding="utf-8", errors="replace").read().split("\n")
cells = []
fg, bg, bold = DEF_FG, canvas, 0
for y in range(rows):
    line = lines[y] if y < len(lines) else ""
    row = []
    i = 0
    while i < len(line) and len(row) < cols:
        m = re.match(r"\x1b\[([0-9;:]*)m", line[i:])
        if m:
            ps = [int(x) if x else 0 for x in re.split("[;:]", m.group(1))] if m.group(1) else [0]
            k = 0
            while k < len(ps):
                p = ps[k]
                if p == 0: fg, bg, bold = DEF_FG, canvas, 0
                elif p == 1: bold = 1
                elif p == 22: bold = 0
                elif p == 39: fg = DEF_FG
                elif p == 49: bg = canvas
                elif 30 <= p <= 37: fg = BASE16[p - 30]
                elif 90 <= p <= 97: fg = BASE16[p - 90 + 8]
                elif 40 <= p <= 47: bg = BASE16[p - 40]
                elif 100 <= p <= 107: bg = BASE16[p - 100 + 8]
                elif p in (38, 48) and k + 1 < len(ps):
                    if ps[k + 1] == 2 and k + 4 < len(ps):
                        h = "%02x%02x%02x" % tuple(ps[k + 2:k + 5]); k += 4
                    elif ps[k + 1] == 5 and k + 2 < len(ps):
                        h = c256(ps[k + 2]); k += 2
                    else: h = None
                    if h:
                        if p == 38: fg = h
                        else: bg = h
                k += 1
            i += m.end(); continue
        if line[i] == "\x1b":  # other escape: skip it
            m2 = re.match(r"\x1b\[[0-9;?]*[A-Za-z]", line[i:]); i += m2.end() if m2 else 1; continue
        row.append([line[i], fg, bg, bold]); i += 1
    while len(row) < cols: row.append([" ", fg if row else DEF_FG, bg, 0])
    cells.append(row)
json.dump({"theme": "huddy", "cols": cols, "rows": rows, "canvas": canvas, "cells": cells, "source": "tmux capture-pane -e"}, open(out, "w"))
