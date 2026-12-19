#!/bin/bash
# S6 HUD mockups (LOCKED PROPOSAL, not applied to the production HUD): F2 APPS and F3 APP before (real PTY capture
# of the current release binary, huddy 128x40, SIM) and proposed-active (tools/s6_proposal.py rewrite), drawn with
# PxPlus IBM VGA 8x16. usage: tools/s6_mockups.sh CRC32HEX GEN BANK   (light; called by tools/s6_verify.sh)
set -u
cd "$(dirname "$0")/.."
CRC=$1; GEN=$2; BANK=$3
ROOTD=$(pwd)
export TMUX_TMPDIR="$ROOTD/tmp" TMPDIR="$ROOTD/tmp"
OUT=golden/png/s6; RAW=golden/verify/s6/mockups
mkdir -p "$OUT" "$RAW" tmp
BIN=$ROOTD/target/release/swarmhud
PY=tools/venv/bin/python3
FONT=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
SOCK="$ROOTD/tmp/tmux-s6mock.sock"; T="tmux -f /dev/null -S $SOCK"
cleanup() { $T kill-server 2>/dev/null; rm -f "$SOCK"; }
trap cleanup EXIT
CV=$($BIN --dump-json huddy 128x40 | $PY -c 'import json,sys; print(json.load(sys.stdin)["canvas"])')
$T new-session -d -s s -x 128 -y 40 "env TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor $BIN --theme huddy"
sleep 2.5
$T send-keys -t s F2; sleep 0.8; $T capture-pane -p -e -t s > "$RAW/f2_before.ansi"
$T send-keys -t s F3; sleep 0.8; $T capture-pane -p -e -t s > "$RAW/f3_before.ansi"
$T send-keys -t s C-c; sleep 0.5
rc=0
for k in f2 f3; do
  $PY tools/ansi_to_dump.py "$RAW/${k}_before.ansi" 128 40 "$CV" "$RAW/${k}_before.json" || rc=1
  $PY tools/s6_proposal.py $k "$RAW/${k}_before.json" "$RAW/${k}_proposed.json" "$CRC" "$GEN" "$BANK" || rc=1
  for v in before proposed; do
    $PY tools/render_png.py "$RAW/${k}_$v.json" $FONT 16 8 16 "$OUT/${k}_$v.png" --baseline 12 > /dev/null || rc=1
  done
done
ls -l "$OUT"
exit $rc
