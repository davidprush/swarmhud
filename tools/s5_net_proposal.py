#!/usr/bin/env python3
"""S5 PROPOSAL MOCKUP ONLY (not applied; a locked change pending Brainstorm): at 128x40 the NET row truncates the
health word for ETH/WIFI ("HEALTH", "HEALT"). Proposal: when the full row does not fit, drop the muted "CRC " label
and keep the 8-hex CRC value. This rewrites the NET row of a dump JSON using the styles of the TB (golden) row.
usage: s5_net_proposal.py TB.json LINK.json LINKNAME OUT.json"""
import json, sys

tb, src, name, out = sys.argv[1:5]
T = json.load(open(tb)); S = json.load(open(src))
def row_text(r): return "".join(c[0] for c in r)
y = next(i for i, r in enumerate(T["cells"]) if "NET: " in row_text(r))
tr = T["cells"][y]; text = row_text(tr)
x0 = text.index("NET: ")
end = text.index("\u2502", x0)  # right border of the panel
toks = text[x0:end].split()
ip, crc, health = toks[2], toks[5], toks[6]
st = {"NET: ": tr[x0], "link": tr[x0 + 5], "ip": tr[text.index(ip, x0)], "LIVE": tr[text.index("LIVE", x0)],
      "crc": tr[text.index(crc, x0)], "health": tr[text.index(health, x0)], "sp": tr[x0 + 4]}
parts = [("NET: ", "NET: "), (name, "link"), (" ", "sp"), (ip, "ip"), (" ", "sp"), ("LIVE", "LIVE"), (" ", "sp"),
         (crc, "crc"), (" ", "sp"), (health, "health")]
cells = []
for s, k in parts:
    for i, ch in enumerate(s):
        c = list(st[k] if k != "NET: " else tr[x0 + i]); c[0] = ch; cells.append(c)
width = end - x0 - 1
assert len(cells) <= width, (len(cells), width)
while len(cells) < width:
    c = list(st["sp"]); c[0] = " "; cells.append(c)
S["cells"][y][x0:x0 + width] = cells
json.dump(S, open(out, "w"))
print("proposal row:", row_text(S["cells"][y])[x0:end].rstrip())
