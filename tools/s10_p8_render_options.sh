#!/bin/bash
# S10 Pass 8a: HUD OPTION MOCKUPS for David (A, B, C) x roles (owner AirClient, doctor AlphaPro, witness AirHub) x states
# (steady, hold) x themes (huddy, matrix, fault) = 54 PNGs named <option>-<role>-<state>-<theme>.png.
# Nothing here changes the shipped HUD. B and C are REAL launches of the shipped binary in a PTY (tmux, private socket):
#   B = swarmhud --no-sim --theme T with the captured live S9 snapshot (SWARMHUD_S10_LIVE);
#   C = swarmhud --theme T with no snapshot (the shipped unprovisioned S2/S9 screen; live state only in 'swarmhud fleet status').
# A is a MOCKUP made from B's captured cells (A is not built): header role word from node-s8.conf (OWNER/DOCTOR/WITNESS),
#   the demo IP 10.77.0.11 replaced by the Mac's real fleet IP on the NET line (TB ip for TB, LAN ip for ETH/WIFI; the
#   NET line's dash run shortened by the extra digits so the panel width is unchanged) and the status-line endpoint
#   10.77.0.11:8080 replaced by the real S3 engine endpoint 127.0.0.1:18430. No new words.
# Word check: every A/B/C screen vs the unprovisioned default and --no-sim screens; only locked S9 / role words may be new.
# States: steady = steady-<mac>.json; hold = Owner HOLD: NO WITNESS (hold-nowitness-airclient), Doctor during that hold
#   (hold-nowitness-alphapro), Witness during the HOLD: NO DOCTOR hold (hold-nodoctor-airhub), all from the pass 8 E2E.
set -u
cd "$(dirname "$0")/.."
ROOTD=$(pwd); BIN=$ROOTD/target/release/swarmhud; PY=tools/venv/bin/python3
FONT=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
ST=golden/verify/s10/p6_states
OUT=golden/verify/s10/p8_hud_options; rm -rf "$OUT"; mkdir -p "$OUT/raw"
TH=$(mktemp -d /tmp/s10p8r.XXXXXX); SOCK=$TH/tmux.sock; T="tmux -f /dev/null -S $SOCK"
cleanup() { $T kill-server 2>/dev/null; rm -rf "$TH"; }
trap cleanup EXIT
canvas() { $BIN --dump-json $1 128x40 --fixture golden/fixtures/botmachine_telemetry.txt | $PY -c 'import json,sys; print(json.load(sys.stdin)["canvas"])'; }
sf() { case $1 in owner-steady) echo $ST/steady-airclient.json;; doctor-steady) echo $ST/steady-alphapro.json;; witness-steady) echo $ST/steady-airhub.json;;
  owner-hold) echo $ST/hold-nowitness-airclient.json;; doctor-hold) echo $ST/hold-nowitness-alphapro.json;; witness-hold) echo $ST/hold-nodoctor-airhub.json;; esac; }
shot() { # name env args
  local name=$1 lv=$2; shift 2
  $T new-session -d -s s -x 128 -y 40 "env -i HOME=$TH PATH=/usr/bin:/bin TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor $lv $BIN $*"
  sleep 2.5
  $T capture-pane -p -e -t s > "$OUT/raw/$name.ansi"; $T capture-pane -p -t s > "$OUT/raw/$name.txt"
  $T kill-session -t s 2>/dev/null; sleep 0.3
  $PY tools/ansi_to_dump.py "$OUT/raw/$name.ansi" 128 40 "$cv" "$OUT/raw/$name.json" > /dev/null
}
png() { $PY tools/render_png.py "$OUT/raw/$1.json" $FONT 16 8 16 "$OUT/$1.png" --baseline 12 > /dev/null; }
fail=0
for t in huddy matrix fault; do cv=$(canvas $t)
  shot "C-base-$t" "" --theme $t
  shot "B-base-$t" "" --theme $t --no-sim
  for r in owner doctor witness; do for s in steady hold; do
    f=$(sf $r-$s); [ -s "$f" ] || { echo "FAIL no state file $f"; fail=$((fail+1)); continue; }
    cp "$OUT/raw/C-base-$t.json" "$OUT/raw/C-$r-$s-$t.json"; cp "$OUT/raw/C-base-$t.txt" "$OUT/raw/C-$r-$s-$t.txt"; png "C-$r-$s-$t"
    shot "B-$r-$s-$t" "SWARMHUD_S10_LIVE=$ROOTD/$f" --theme $t --no-sim; png "B-$r-$s-$t"
    $PY tools/s10_p8_option_a.py "$OUT/raw/B-$r-$s-$t.json" "$OUT/raw/B-$r-$s-$t.txt" $r "$f" "$OUT/raw/A-$r-$s-$t.json" "$OUT/raw/A-$r-$s-$t.txt" && png "A-$r-$s-$t" || fail=$((fail+1))
  done; done
done
$PY tools/s10_p8_option_a.py --check "$OUT" || fail=$((fail+1))
echo "pngs=$(ls "$OUT"/*.png | wc -l | tr -d ' ') fail=$fail out=$OUT"
