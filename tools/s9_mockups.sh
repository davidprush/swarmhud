#!/bin/bash
# S9 HUD wording mockups (PROPOSAL ONLY; the production HUD is unchanged): before = --dump-json of the locked default
# screen (128x40, SIM), after = tools/s9_proposal.py rewrite of the NET line, for HUDdy, Matrix and Fault.
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=${SWARMHUD_BIN:-target/release/swarmhud}; PY=tools/venv/bin/python3
FONT=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
OUT=golden/png/s9; RAW=golden/verify/s9/mockups; mkdir -p "$OUT" "$RAW"
amber() { case $1 in huddy) echo ffb547;; *) grep -A6 "^pub const $(echo $1 | tr a-z A-Z): Tokens" crates/tui/src/theme.rs | tr -d ' \n' | sed 's/.*t(\[//' | tr ',' '\n' | sed -n 14p | sed 's/^0x//; s/\/\/.*//' ;; esac; }
for th in huddy matrix fault; do
  A=$(amber $th); echo "$th amber=$A"
  $BIN --dump-json $th 128x40 > "$RAW/$th-before.json"
  $PY tools/render_png.py "$RAW/$th-before.json" $FONT 16 8 16 "$OUT/s9-$th-before.png" --baseline 12 > /dev/null
  for c in local nodoctor nowitness noboth; do
    $PY tools/s9_proposal.py "$RAW/$th-before.json" "$RAW/$th-$c.json" $c "$A"
    $PY tools/render_png.py "$RAW/$th-$c.json" $FONT 16 8 16 "$OUT/s9-$th-after-$c.png" --baseline 12 > /dev/null
  done
done
shasum -a 256 "$OUT"/*.png
