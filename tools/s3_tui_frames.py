#!/usr/bin/env python3
"""Summarise TUI frames captured by s3_tui_drive.sh: per frame the badge (INFERRING/IDLE), the INFERENCE
tok/s and the reply length; pick a mid-stream frame and the final frame and render both to PNG."""
import glob, json, os, re, subprocess, sys
V, kind, P = sys.argv[1], sys.argv[2], sys.argv[3]
label = {"mlx": "MLX", "llamacpp": "LLAMA.CPP"}[kind]
rows = []
for f in sorted(glob.glob(os.path.join(V, "frame_*.txt"))):
    t = open(f).read()
    badge = "INFERRING" if "INFERRING" in t else ("IDLE" if "IDLE" in t else "?")
    m = re.search(r"(\d+\.\d) tok/s", t)
    tps = float(m.group(1)) if m else None
    rep = ""
    pre = label + "> "
    chat = [l[2:78] for l in t.split("\n")]  # chat pane interior (cols 2-77) only
    for i, l in enumerate(chat):
        if l.startswith(pre):
            rep = l[len(pre):].rstrip()
            for k in chat[i + 1:]:
                if not k.startswith(" " * len(pre)) or not k.strip(): break
                rep += " " + k.strip()
            break
    rows.append({"frame": os.path.basename(f)[:-4], "badge": badge, "tps": tps, "reply_chars": len(rep), "reply": rep})
mid = [r for r in rows if r["badge"] == "INFERRING" and (r["tps"] or 0) > 0 and r["reply_chars"] > 5]
mid = mid[len(mid) // 2] if mid else None
final = rows[-1]
canvas = "0b1020"
try:
    canvas = json.load(open(sorted(glob.glob("golden/png/s3/*.json"))[0]))["canvas"]
except Exception: pass
font = "third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf"
out = {}
for tag, r in (("midstream", mid), ("after", final)):
    if not r: out[tag] = None; continue
    dump = os.path.join(V, f"{r['frame']}.json")
    subprocess.run([sys.executable, "tools/ansi_to_dump.py", os.path.join(V, r["frame"] + ".ansi"), "128", "40", canvas, dump], check=True)
    png = os.path.join(P, f"node01_huddy_128x40_tui_{kind}_{tag}_pxplus-vga8x16.png")
    subprocess.run([sys.executable, "tools/render_png.py", dump, font, "16", "8", "16", png, "--baseline", "12"], check=True)
    out[tag] = {"frame": r["frame"], "png": png, "badge": r["badge"], "tps": r["tps"], "reply_chars": r["reply_chars"]}
busy = [r for r in rows if r["badge"] == "INFERRING"]
tps_live = sorted({r["tps"] for r in busy if r["tps"]})
summary = {"engine": label, "frames": len(rows), "inferring_frames": len(busy), "distinct_live_tps": tps_live,
           "reply_growth": [r["reply_chars"] for r in rows], "final_badge": final["badge"], "final_tps": final["tps"],
           "final_reply": final["reply"], "renders": out}
json.dump({"summary": summary, "frames": rows}, open(os.path.join(V, "summary.json"), "w"), indent=1)
print(json.dumps(summary, indent=1))
