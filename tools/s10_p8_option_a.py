#!/usr/bin/env python3
"""S10 pass 8a Option A mockup transform (B cells -> A cells) and the 54-PNG word/format check. Mockup only."""
import json, os, re, sys
IPS = {"owner": ("AirClient", "192.0.2.45", "198.51.100.3"), "doctor": ("AlphaPro", "192.0.2.105", "198.51.100.2"),
       "witness": ("AirHub", "192.0.2.28", "198.51.100.4")}
ROLE = {"owner": "OWNER", "doctor": "DOCTOR", "witness": "WITNESS"}
def row_text(cells): return "".join(c[0] for c in cells)
def put(row, x, s, style_from):
    for i, ch in enumerate(s): row[x + i] = [ch] + list(row[style_from][1:])
def transform(bj, bt, role, state, aj, at):
    d = json.load(open(bj)); st = json.load(open(state))
    link = st.get("link", "")
    _, lan, tb = IPS[role]; ip = tb if link == "TB" else lan
    rows = d["cells"]
    # 1. header role word (existing role words only)
    h = row_text(rows[0]); i = h.find("SWARM #1 DOCTOR")
    if i < 0: raise SystemExit("no header in " + bj)
    new = "SWARM #1 " + ROLE[role]; old_len = len("SWARM #1 DOCTOR")
    blank = i + old_len if i + old_len < len(rows[0]) else i
    for k in range(max(len(new), old_len)):
        if k < len(new): rows[0][i + k] = [new[k]] + list(rows[0][i][1:])
        else: rows[0][i + k] = list(rows[0][blank + 1])
    # 2. status-line endpoint -> the real S3 engine endpoint (same width)
    for r in rows:
        t = row_text(r); j = t.find("10.77.0.11:8080")
        if j >= 0: put(r, j, "127.0.0.1:18430", j)
    # 3. NET line: demo IP -> real fleet IP, dash run shortened by the extra width
    for r in rows:
        t = row_text(r); j = t.find("NET: ")
        if j < 0: continue
        k = t.find("10.77.0.11", j)
        if k < 0: continue
        delta = len(ip) - len("10.77.0.11")
        end = t.find("│", k)  # the panel's right border
        m = re.search(r"-{%d,}" % (delta + 1), t[k:end])
        if not m: m = re.search(r" {%d,}$" % (delta + 1), t[k:end])  # no dash run: take the panel's trailing spaces
        seg_style = list(r[k][1:])
        if delta > 0:
            if not m: raise SystemExit("no room on the NET line in " + bj)
            ds = k + m.start()
            del r[ds:ds + delta]
            for q in range(delta): r.insert(k + 10, [" "] + seg_style)
        for q, ch in enumerate(ip): r[k + q] = [ch] + seg_style
    d["source"] = "MOCKUP option A (from %s; not shipped)" % os.path.basename(bj)
    json.dump(d, open(aj, "w"))
    open(at, "w").write("\n".join(row_text(r).rstrip() for r in rows) + "\n")
def check(out):
    pngs = sorted(f for f in os.listdir(out) if f.endswith(".png"))
    pat = re.compile(r"^[ABC]-(owner|doctor|witness)-(steady|hold)-(huddy|matrix|fault)\.png$")
    bad = [f for f in pngs if not pat.match(f)]
    ok = len(pngs) == 54 and not bad
    for f in pngs:
        b = open(os.path.join(out, f), "rb").read()
        if len(b) < 1000 or b[:8] != b"\x89PNG\r\n\x1a\n": print("BADPNG", f); ok = False
    allowed = set("HEALTHY HEALED PATCHING FAULT TB ETH WIFI LIVE HOLD: NO WITNESS DOCTOR OWNER OR LOCAL SELF-HEAL UNAVAILABLE".split())
    newwords = {}
    for th in ("huddy", "matrix", "fault"):
        base = set()
        for b in ("C-base-%s.txt" % th, "B-base-%s.txt" % th): base |= set(re.split(r"[\s|│]+", open(os.path.join(out, "raw", b)).read()))
        for f in pngs:
            if not f.endswith(th + ".png"): continue
            txt = open(os.path.join(out, "raw", f[:-4] + ".txt")).read()
            for w in set(re.split(r"[\s|│]+", txt)) - base:
                if w in allowed or re.fullmatch(r"-+", w) or re.search(r"[0-9─┌┐└┘█▁▂▃▄▅▆▇■]", w) or not w.strip(): continue
                newwords.setdefault(w, []).append(f)
    for w, fs in sorted(newwords.items()): print("NEWWORD", repr(w), fs[:3]); ok = False
    print("CHECK pngs=%d badnames=%d newwords=%d -> %s" % (len(pngs), len(bad), len(newwords), "PASS" if ok else "FAIL"))
    return ok
if __name__ == "__main__":
    if sys.argv[1] == "--check": sys.exit(0 if check(sys.argv[2]) else 1)
    transform(*sys.argv[1:7])
