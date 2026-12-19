#!/usr/bin/env python3
"""S6 PROPOSAL MOCKUP ONLY (not applied; locked pending David's approval via Brainstorm): what F2 APPS and F3 APP would
show once the sandboxed repair slot is active. Rewrites a real-PTY capture (tools/ansi_to_dump.py JSON) of the
current locked screen; the production HUD is not changed. Colours are the S1 HUDdy tokens (green #3dffa8, text
#c2cfdc, muted #7d93ad); every rewritten cell keeps the background of the cell it replaces.
usage: s6_proposal.py f2|f3 BEFORE.json OUT.json CRC32HEX GEN BANK"""
import json, sys

which, src, out, crc, gen, bank = sys.argv[1:7]
GREEN, TEXT, MUTED = "3dffa8", "c2cfdc", "7d93ad"
D = json.load(open(src))
C = D["cells"]
def row_text(r): return "".join(c[0] for c in r)
def find(s):
    hits = [(y, row_text(r).index(s)) for y, r in enumerate(C) if s in row_text(r)]
    assert len(hits) == 1, (s, hits)
    return hits[0]
def write(y, x, segs, clear=0):
    """Write (text, fg, bold) segments at (y, x). Cells beyond the old text (clear) must be blank."""
    n = sum(len(t) for t, _, _ in segs)
    for i in range(max(n, clear)):
        c = C[y][x + i]
        if i >= clear: assert c[0] == " ", ("overlap", y, x + i, row_text(C[y]))
        if i >= n: c[0] = " "
    i = 0
    for t, fg, bold in segs:
        for ch in t:
            c = C[y][x + i]; c[0] = ch; c[1] = fg; c[3] = bold; i += 1
    return x + n

if which == "f2":
    y, xs = find("[C] sysmon")
    x = row_text(C[y]).index("OFF", xs)
    write(y, x, [("READY", GREEN, 0)], clear=3)
else:
    y, x = find("[OFF]")
    write(y, x, [("[LIVE]", GREEN, 0)], clear=5)
    old = "sandboxed app slot: not active yet (S6)"
    y, x = find(old)
    # The F3 card is 45 cells wide inside its borders at 128x40, so the proposal is two lines of at most 41.
    write(y, x, [("sandboxed app slot: ", MUTED, 0), ("ACTIVE", GREEN, 1), (f"  bank {bank}  gen {gen}", MUTED, 0)], clear=len(old))
    write(y + 1, x, [("CRC32 ", MUTED, 0), (crc, TEXT, 0), ("  self-test 2501+2501 ", MUTED, 0), ("PASS", GREEN, 1)])
D["source"] = D.get("source", "") + " + S6 proposal mockup (not applied)"
json.dump(D, open(out, "w"))
print(which, "proposal rows:"); [print("  " + row_text(C[r]).rstrip()) for r in range(len(C)) if any(k in row_text(C[r]) for k in ("sysmon", "self-test", "slot:"))]
