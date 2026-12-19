#!/usr/bin/env python3
"""S9 PROPOSAL MOCKUP ONLY (not applied to the HUD; needs David's OK via Brainstorm): the RING-0 RUNTIME panel's NET line
when self-heal cannot run. Rewrites the real --dump-json of the locked default screen; every rewritten cell keeps its
background; label colour = the existing 'NET:' cell, value colour = the existing 'TB' cell, hold text = theme amber.
usage: s9_proposal.py BEFORE.json OUT.json local|nodoctor|nowitness|noboth AMBERHEX
S9-NET-LINE approved by David 2026-12-17 07:49 ET; missing-both is drawn with the S9-HOLD-IP-DROP fallback (pending OK)."""
import json, sys
src, out, case, amber = sys.argv[1:5]
D = json.load(open(src)); C = D["cells"]
def rt(r): return "".join(c[0] for c in r)
hits = [(y, rt(r).index("NET: TB ")) for y, r in enumerate(C) if "NET: TB " in rt(r)]
assert len(hits) == 1, hits
y, x = hits[0]
old = rt(C[y])[x:]
end = x + old.index("\u2502") if "\u2502" in old else len(C[y])
width = end - x
lab, val = C[y][x][1], C[y][x + 5][1]
ip = "10.77.0.11"
segs = {
  "local":     [("NET: ", lab, 1), ("LOCAL", val, 1), ("  SELF-HEAL UNAVAILABLE", amber, 1)],
  "nodoctor":  [("NET: ", lab, 1), ("TB " + ip, val, 1), (" HOLD: NO DOCTOR", amber, 1)],
  "nowitness": [("NET: ", lab, 1), ("TB " + ip, val, 1), (" HOLD: NO WITNESS", amber, 1)],
  "noboth":    [("NET: ", lab, 1), ("TB", val, 1), (" HOLD: NO DOCTOR OR WITNESS", amber, 1)],
}[case]
txt = "".join(t for t, _, _ in segs)
assert len(txt) <= width - 1, (txt, width)
i = x
for t, fg, b in segs:
    for ch in t:
        c = C[y][i]; c[0] = ch; c[1] = fg; c[3] = b; i += 1
while i < end - 1:
    C[y][i][0] = " "; i += 1
json.dump(D, open(out, "w"))
print(case, repr(txt))
