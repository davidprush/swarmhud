#!/bin/bash
# S3 polish audit: capture every screen (F1 HUD, F2 APPS, F3 sysmon, /help) in a real PTY (tmux, socket in
# the project) for 3 themes x 3 sizes x 4 states (load and idle fixtures with the SIM runtime, live telemetry
# with SIM, no engine), plus --dump-json HUD renders, and draw them all to PNG.
# usage: tools/s3_polish_shots.sh before|after   (not self-gating; run it through bm-gate once)
set -u
cd "$(dirname "$0")/.."
TAG=$1
ROOTD=$(pwd)
export TMUX_TMPDIR="$ROOTD/tmp" TMPDIR="$ROOTD/tmp"
SET=${SHOTS_SET:-s3_polish}
OUT=golden/png/$SET/$TAG; RAW=golden/verify/$SET/$TAG
rm -rf "$OUT" "$RAW"; mkdir -p "$OUT" "$RAW" tmp
BIN=$ROOTD/target/release/swarmhud
PY=tools/venv/bin/python3
FONT=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
SOCK="$ROOTD/tmp/tmux-s3polish.sock"; T="tmux -f /dev/null -S $SOCK"
cleanup() { $T kill-server 2>/dev/null; rm -f "$SOCK"; }
trap cleanup EXIT
canvas() { $BIN --dump-json $1 128x40 --fixture golden/fixtures/botmachine_telemetry.txt | $PY -c 'import json,sys; print(json.load(sys.stdin)["canvas"])'; }
C_huddy=$(canvas huddy); C_matrix=$(canvas matrix); C_fault=$(canvas fault)
for t in huddy matrix fault; do for sz in 128x40 128x44 128x52; do
  $BIN --dump-json $t $sz --fixture golden/fixtures/botmachine_telemetry.txt > "$RAW/dump_load_${t}_$sz.json"
  $BIN --dump-json $t $sz --fixture golden/fixtures/botmachine_telemetry_idle.txt > "$RAW/dump_idle_${t}_$sz.json"
  $BIN --dump-json $t $sz --fixture golden/fixtures/botmachine_telemetry.txt --no-sim > "$RAW/dump_noengine_${t}_$sz.json"
done; done
state_args() {
  case $1 in
    load) echo "--fixture $ROOTD/golden/fixtures/botmachine_telemetry.txt" ;;
    idle) echo "--fixture $ROOTD/golden/fixtures/botmachine_telemetry_idle.txt" ;;
    sim) echo "" ;;
    noengine) echo "--no-sim" ;;
  esac
}
shot() { $T capture-pane -p -e -t s > "$RAW/$1.ansi"; $T capture-pane -p -t s > "$RAW/$1.txt"; }
for st in load idle sim noengine; do for t in huddy matrix fault; do for sz in 128x40 128x44 128x52; do
  C=${sz%x*}; R=${sz#*x}
  $T new-session -d -s s -x $C -y $R "env TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor $BIN --theme $t $(state_args $st)"
  sleep 2.5
  n=${st}_${t}_${sz}
  shot "${n}_f1"
  $T send-keys -t s F2; sleep 0.8; shot "${n}_f2"
  $T send-keys -t s F3; sleep 0.8; shot "${n}_f3"
  $T send-keys -t s F1; sleep 0.5
  $T send-keys -t s -l "/help"; $T send-keys -t s Enter; sleep 0.8; shot "${n}_help"
  $T kill-session -t s 2>/dev/null; sleep 0.3
done; done; done
n=0
for f in "$RAW"/*.ansi; do
  b=$(basename "$f" .ansi); t=$(echo "$b" | cut -d_ -f2); sz=$(echo "$b" | cut -d_ -f3)
  eval cv=\$C_$t
  $PY tools/ansi_to_dump.py "$f" ${sz%x*} ${sz#*x} "$cv" "$RAW/$b.json" && \
  $PY tools/render_png.py "$RAW/$b.json" $FONT 16 8 16 "$OUT/${b}_pxplus-vga8x16.png" --baseline 12 >/dev/null && n=$((n+1))
done
for f in "$RAW"/dump_*.json; do
  b=$(basename "$f" .json)
  $PY tools/render_png.py "$f" $FONT 16 8 16 "$OUT/${b}_pxplus-vga8x16.png" --baseline 12 >/dev/null && n=$((n+1))
done
cp golden/png/s3/node01_huddy_128x40_tui_*_pxplus-vga8x16.png "$OUT/" 2>/dev/null
echo "pngs=$n files=$(ls "$OUT" | wc -l | tr -d ' ') in $OUT"
pgrep -fl "target/release/swarmhud" || echo no-swarmhud-left
