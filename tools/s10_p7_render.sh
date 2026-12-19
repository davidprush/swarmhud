#!/bin/bash
# S10 Pass 7: renders of the REAL installed HUD screen (normal launch, exactly what ~/.local/bin/swarmhud runs: no args
# except --theme), in a real PTY (tmux, private socket), for each captured live state, all 3 themes.
# States: unprovisioned (no snapshot), steady per role (Owner airclient, Doctor alphapro, Witness airhub),
# engine_cmd unset (Owner, locked S9 "NET: LOCAL  SELF-HEAL UNAVAILABLE"), healing, healed, HOLD: NO WITNESS.
set -u
cd "$(dirname "$0")/.."
ROOTD=$(pwd); BIN=$ROOTD/target/release/swarmhud; PY=tools/venv/bin/python3
FONT=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
ST6=golden/verify/s10/p6_states; ST7=golden/verify/s10/p7_states
OUT=golden/verify/s10/p7_renders; rm -rf "$OUT"; mkdir -p "$OUT/raw"
TH=$(mktemp -d /tmp/s10p7r.XXXXXX); SOCK=$TH/tmux.sock; T="tmux -f /dev/null -S $SOCK"
cleanup() { $T kill-server 2>/dev/null; rm -rf "$TH"; }
trap cleanup EXIT
canvas() { $BIN --dump-json $1 128x40 --fixture golden/fixtures/botmachine_telemetry.txt | $PY -c 'import json,sys; print(json.load(sys.stdin)["canvas"])'; }
C_huddy=$(canvas huddy); C_matrix=$(canvas matrix); C_fault=$(canvas fault)
ALLOWED=" HEALTHY HEALED PATCHING FAULT TB ETH WIFI LIVE HOLD: NO WITNESS DOCTOR OR LOCAL SELF-HEAL UNAVAILABLE "
STATES="unprovisioned owner-steady doctor-steady witness-steady owner-unavailable owner-healing owner-healed owner-hold-nowitness"
sf() { case $1 in owner-steady) echo $ST6/steady-airclient.json;; doctor-steady) echo $ST6/steady-alphapro.json;; witness-steady) echo $ST6/steady-airhub.json;;
  owner-unavailable) echo $ST7/unavailable-airclient.json;; owner-healing) echo $ST6/healing-airclient.json;; owner-healed) echo $ST6/healed-airclient.json;;
  owner-hold-nowitness) echo $ST6/hold-nowitness-airclient.json;; *) echo "";; esac; }
n=0; fail=0
for t in huddy matrix fault; do eval cv=\$C_$t
  for s in $STATES; do f=$(sf $s)
    if [ -n "$f" ]; then [ -s "$f" ] || { echo "FAIL $s: no state file $f"; fail=$((fail+1)); continue; }; LV="SWARMHUD_S10_LIVE=$ROOTD/$f"; else LV=""; fi
    $T new-session -d -s s -x 128 -y 40 "env -i HOME=$TH PATH=/usr/bin:/bin TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor $LV $BIN --theme $t"
    sleep 2.5
    $T capture-pane -p -e -t s > "$OUT/raw/$t-$s.ansi"; $T capture-pane -p -t s > "$OUT/raw/$t-$s.txt"
    $T kill-session -t s 2>/dev/null; sleep 0.3
    $PY tools/ansi_to_dump.py "$OUT/raw/$t-$s.ansi" 128 40 "$cv" "$OUT/raw/$t-$s.json" > /dev/null && $PY tools/render_png.py "$OUT/raw/$t-$s.json" $FONT 16 8 16 "$OUT/$t-$s.png" --baseline 12 > /dev/null && n=$((n+1))
    hdr=$(head -1 "$OUT/raw/$t-$s.txt" | sed 's/  */ /g'); net=$(grep -o 'NET: [^│|]*' "$OUT/raw/$t-$s.txt" | head -1 | sed 's/ *$//')
    tag=$(grep -o 'RING-0 RUNTIME[^┐]*' "$OUT/raw/$t-$s.txt" | head -1 | sed 's/[─ ]*$//')
    if [ $s != unprovisioned ]; then
      new=$(diff <(tr -s ' |│' '\n\n\n' < "$OUT/raw/$t-unprovisioned.txt" | sort -u) <(tr -s ' |│' '\n\n\n' < "$OUT/raw/$t-$s.txt" | sort -u) | sed -n 's/^> //p' | tr '\n' ' ')
      bad=""; for w in $new; do case "$ALLOWED" in *" $w "*) ;; *) case "$w" in *[0-9]*|*[─┌┐└┘█▁▂▃▄▅▆▇■]*) ;; *) bad="$bad $w";; esac;; esac; done
      [ -z "$bad" ] || { echo "WORDS $t $s: non-HUD words vs unprovisioned:$bad"; }
    fi
    echo "SHOT $t $s | header: $hdr | $tag | $net"
  done
done
echo "pngs=$n fail=$fail out=$OUT"
