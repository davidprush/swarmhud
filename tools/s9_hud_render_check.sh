#!/bin/bash
# S9: the real HUD binary (--s9-net) must render the S9 proposal PNGs byte-identically to the mockups, and the default
# (no --s9-net) must stay byte-identical to the locked default screen. PROPOSAL ONLY: no golden is locked.
set -u
cd "$(dirname "$0")/.."
BIN=target/release/swarmhud; PY=tools/venv/bin/python3
FONT=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
RAW=golden/verify/s9/mockups; OUT=golden/verify/s9/real; mkdir -p "$OUT"
fail=0; n=0
for th in huddy matrix fault; do
  $BIN --dump-json $th 128x40 > "$OUT/$th-default.json"
  n=$((n+1)); if cmp -s "$OUT/$th-default.json" "$RAW/$th-before.json"; then echo "PASS $th default (no --s9-net) == locked default dump"; else echo "FAIL $th default changed"; fail=$((fail+1)); fi
  for c in local nodoctor nowitness noboth; do
    case $c in local) v=local;; nodoctor) v=hold:doctor;; nowitness) v=hold:witness;; noboth) v=hold:both;; esac
    $BIN --dump-json $th 128x40 --s9-net $v > "$OUT/$th-$c.json"
    $PY tools/render_png.py "$OUT/$th-$c.json" $FONT 16 8 16 "$OUT/$th-$c.png" --baseline 12 > /dev/null
    n=$((n+1)); if cmp -s "$OUT/$th-$c.png" "golden/png/s9/s9-$th-after-$c.png"; then echo "PASS $th --s9-net $v PNG == mockup s9-$th-after-$c.png"; else echo "FAIL $th $c differs from mockup"; fail=$((fail+1)); fi
  done
done
echo "S9_HUD_RENDER checks=$n failed=$fail"
exit $fail
