#!/bin/bash
# S10 Pass 6: HUD renders of the live S9 states (from the E2E's captured s10-live-state.json snapshots) in all 3 themes,
# plus a 0-new-wording check: every word that differs from the unprovisioned screen must be an existing HUD word.
set -u
cd "$(dirname "$0")/.."
BIN=target/release/swarmhud; PY=tools/venv/bin/python3
FONT=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
ST=golden/verify/s10/p6_states; OUT=golden/verify/s10/p6_renders; rm -rf "$OUT"; mkdir -p "$OUT"
ALLOWED=" HEALTHY HEALED PATCHING FAULT TB ETH WIFI LIVE HOLD: NO WITNESS DOCTOR OR LOCAL SELF-HEAL UNAVAILABLE "
fail=0; n=0
for th in huddy matrix fault; do
  env -u SWARMHUD_S10_LIVE $BIN --dump-json $th 128x40 > "$OUT/$th-unprovisioned.json"
  env -u SWARMHUD_S10_LIVE $BIN --dump-text $th 128x40 > "$OUT/$th-unprovisioned.txt"
  n=$((n+1)); if cmp -s "$OUT/$th-unprovisioned.json" golden/verify/s9/mockups/$th-before.json; then echo "PASS $th unprovisioned == locked default dump"; else echo "FAIL $th unprovisioned drift"; fail=$((fail+1)); fi
  $PY tools/render_png.py "$OUT/$th-unprovisioned.json" $FONT 16 8 16 "$OUT/$th-unprovisioned.png" --baseline 12 > /dev/null
  for s in steady healing healed hold-nowitness; do
    f=$ST/$s-airclient.json; [ -s "$f" ] || { echo "FAIL $s: no captured state"; fail=$((fail+1)); n=$((n+1)); continue; }
    SWARMHUD_S10_LIVE=$f $BIN --dump-json $th 128x40 > "$OUT/$th-$s.json"
    SWARMHUD_S10_LIVE=$f $BIN --dump-text $th 128x40 > "$OUT/$th-$s.txt"
    $PY tools/render_png.py "$OUT/$th-$s.json" $FONT 16 8 16 "$OUT/$th-$s.png" --baseline 12 > /dev/null
    new=$(diff <(tr -s ' |' '\n\n' < "$OUT/$th-unprovisioned.txt" | sort -u) <(tr -s ' |' '\n\n' < "$OUT/$th-$s.txt" | sort -u) | sed -n 's/^> //p' | tr '\n' ' ')
    bad=""; for w in $new; do case "$ALLOWED" in *" $w "*) ;; *) case "$w" in [0-9.]*|*[0-9][0-9][0-9]*) ;; *) bad="$bad $w";; esac;; esac; done
    net=$(grep -o 'NET: .*' "$OUT/$th-$s.txt" | head -1 | sed 's/ *[|│].*//')
    n=$((n+1)); if [ -z "$bad" ]; then echo "PASS $th $s: NET line '$net' (words vs unprovisioned: $new) 0 new wording"; else echo "FAIL $th $s: new words:$bad"; fail=$((fail+1)); fi
  done
done
ls "$OUT"/*.png | wc -l | sed 's/^ */pngs=/'
echo "P6_RENDER checks=$n failed=$fail"
