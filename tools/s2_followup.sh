#!/bin/bash
# S2 follow-ups: write the new 128x44 golden (only that test), run the full S2 verification, render the
# 128x44 HUDdy PNG, and smoke-test --dump-telemetry. Not self-gating; run once through bm-gate.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s2; P=golden/png/s2; PY=tools/venv/bin/python3
FONT_PX=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
mkdir -p "$V"
UPDATE_GOLDEN=1 cargo test --release -p swarmhud --test golden golden_128x44 2>&1 | tail -3 > "$V/update_golden_128x44.log"
tools/s2_verify.sh
rr=0
for g in full basic; do
  n=node01_huddy_128x44_$g
  target/release/swarmhud --dump-json huddy 128x44 --glyphs $g > "$P/$n.json" || rr=1
  $PY tools/render_png.py "$P/$n.json" $FONT_PX 16 8 16 "$P/$n""_pxplus-vga8x16.png" --baseline 12 || rr=1
done
target/release/swarmhud --dump-json huddy 128x52 > "$P/node01_huddy_128x52_full.json" || rr=1
$PY tools/render_png.py "$P/node01_huddy_128x52_full.json" $FONT_PX 16 8 16 "$P/node01_huddy_128x52_full_pxplus-vga8x16.png" --baseline 12 || rr=1
echo -n "128x44 full coverage "; $PY tools/render_png.py --coverage $FONT_PX "$P/node01_huddy_128x44_full.json"
echo -n "128x44 basic coverage "; $PY tools/render_png.py --coverage $FONT_PX "$P/node01_huddy_128x44_basic.json"
echo "renders_44=$rr" >> "$V/summary.env"
target/release/swarmhud --dump-telemetry 3 > "$V/dump_telemetry_smoke.jsonl"; echo "dump_telemetry=$?" >> "$V/summary.env"
cat "$V/dump_telemetry_smoke.jsonl"
cat "$V/summary.env"
