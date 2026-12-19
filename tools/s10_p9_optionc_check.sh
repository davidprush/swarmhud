#!/bin/bash
# S10 Pass 9 (Option C, David): the HUD never shows live self-heal state. Proves, on the release binary:
#  A. --dump-json / --dump-text of the HUD are byte-identical to the locked unprovisioned default (S9 mockups *-before)
#     for every captured live state (steady per role, PATCHING, HEALED, HOLD: NO DOCTOR, HOLD: NO WITNESS, HOLD both,
#     FAULT rollback x2, engine_cmd unset), with the state given both as SWARMHUD_S10_LIVE and as a fresh
#     ~/.config/swarmhud/s10-live-state.json, for all 3 themes;
#  B. the real interactive HUD (tmux PTY, deterministic --no-sim --fixture) draws a byte-identical pane with and without
#     each live state present;
#  C. no HUD crate source reads s10-live-state.json / SWARMHUD_S10_LIVE any more; the HUD still spawns serve as a child;
#  D. swarmhud fleet status maps every live state (unit test fleet_status_reports_every_live_state).
set -u
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH
R=$(pwd); BIN=$R/target/release/swarmhud; ST6=golden/verify/s10/p6_states; ST7=golden/verify/s10/p7_states
n=0; fail=0
ck() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
TD=$(mktemp -d /tmp/s10p9c.XXXXXX); SOCK=$TD/tmux.sock; T="tmux -f /dev/null -S $SOCK"
cleanup() { $T kill-server 2>/dev/null; rm -rf "$TD"; }
trap cleanup EXIT
sed 's/"self_heal": "ready"/"self_heal": "held"/; s/"missing_roles": \[\]/"missing_roles": ["Doctor", "Witness"]/' $ST6/steady-airclient.json > $TD/hold-both-airclient.json
STATES="$(ls $ST6/*.json) $ST7/unavailable-airclient.json $TD/hold-both-airclient.json"
NS=$(echo $STATES | wc -w | tr -d ' '); echo "states=$NS"
for th in huddy matrix fault; do
  REF=golden/verify/s9/mockups/$th-before.json
  env -u SWARMHUD_S10_LIVE HOME=$TD/none $BIN --dump-text $th 128x40 > $TD/$th-ref.txt 2>/dev/null
  cmp -s <(env -u SWARMHUD_S10_LIVE HOME=$TD/none $BIN --dump-json $th 128x40 2>/dev/null) $REF; ck $? "$th unprovisioned dump == locked default ($REF)"
  for f in $STATES; do b=$(basename $f .json)
    a=0; cmp -s <(SWARMHUD_S10_LIVE=$f $BIN --dump-json $th 128x40 2>/dev/null) $REF || a=1
    cmp -s <(SWARMHUD_S10_LIVE=$f $BIN --dump-text $th 128x40 2>/dev/null) $TD/$th-ref.txt || a=1
    ck $a "$th $b via SWARMHUD_S10_LIVE: dump-json + dump-text byte-identical to locked default"
    H=$TD/h-$th-$b; mkdir -p $H/.config/swarmhud; cp $f $H/.config/swarmhud/s10-live-state.json
    a=0; cmp -s <(env -u SWARMHUD_S10_LIVE HOME=$H $BIN --dump-json $th 128x40 2>/dev/null) $REF || a=1
    ck $a "$th $b via fresh ~/.config/swarmhud/s10-live-state.json: dump-json byte-identical to locked default"
  done
done
! cmp -s <($BIN --dump-json huddy 128x40 --s9-net hold:doctor 2>/dev/null) golden/verify/s9/mockups/huddy-before.json; ck $? "negative control: a dump that does draw HOLD: NO DOCTOR (--s9-net hold:doctor) differs from the locked default, so the cmp above is sensitive"
FX=golden/fixtures/botmachine_telemetry.txt
shot() { # $1 theme $2 state file or "" -> pane text
  local H=$TD/pty-home; rm -rf $H; mkdir -p $H/.config/swarmhud; local LV=""
  if [ -n "$2" ]; then cp "$2" $H/.config/swarmhud/s10-live-state.json; LV="SWARMHUD_S10_LIVE=$2"; fi
  $T new-session -d -s s -x 128 -y 40 "env -i HOME=$H PATH=/usr/bin:/bin TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor $LV $BIN --theme $1 --no-sim --fixture $R/$FX"
  [ -n "$2" ] && touch $H/.config/swarmhud/s10-live-state.json
  sleep 1.6; $T capture-pane -p -e -t s; $T kill-session -t s 2>/dev/null; sleep 0.2
}
PTYS="$ST6/steady-airclient.json $ST6/healing-airclient.json $ST6/healed-airclient.json $ST6/hold-nodoctor-airclient.json $ST6/hold-nowitness-airclient.json $ST6/rollback-disagree-airclient.json $ST7/unavailable-airclient.json $TD/hold-both-airclient.json"
for th in huddy matrix fault; do
  shot $th "" > $TD/pty-$th-ref.ansi; shot $th "" > $TD/pty-$th-ref2.ansi
  cmp -s $TD/pty-$th-ref.ansi $TD/pty-$th-ref2.ansi; ck $? "$th PTY capture is deterministic (--no-sim --fixture, unprovisioned twice)"
  for f in $PTYS; do b=$(basename $f .json)
    shot $th $f > $TD/pty-$th-$b.ansi
    cmp -s $TD/pty-$th-ref.ansi $TD/pty-$th-$b.ansi; ck $? "$th $b: real interactive HUD pane (ANSI) byte-identical to the unprovisioned pane"
  done
done
H=$(grep -rln 's10-live-state\|SWARMHUD_S10_LIVE\|s10_live_body\|apply_s10_live' crates/app/src crates/tui/src | grep -v '^crates/app/src/fleet.rs$' | wc -l | tr -d ' ')
R2=$(grep -rn 's10-live-state\|SWARMHUD_S10_LIVE' crates/app/src/lib.rs crates/app/src/main.rs crates/tui/src | grep -v '^\S*:[0-9]*:\s*//' | wc -l | tr -d ' ')
ck $([ "$R2" = 0 ] && echo 0 || echo 1) "HUD source (crates/app main.rs/lib.rs, crates/tui) has 0 code reads of s10-live-state.json / SWARMHUD_S10_LIVE (fleet.rs only deletes the file on exit)"
grep -q 'let _s10_node = fleet::spawn_node();' crates/app/src/main.rs; ck $? "the HUD still spawns swarmhud-s10-net serve as its child (fleet::spawn_node)"
o=$(nice -n 10 cargo test -p swarmhud-remote-admin --offline --lib p9_live 2>&1 | grep 'test result'); echo "$o" | grep -q 'ok. 1 passed; 0 failed'; ck $? "unit: swarmhud fleet status maps STEADY/PATCHING/HEALED/FAULT/HOLD: NO DOCTOR/HOLD: NO WITNESS/HOLD both/self_heal=unavailable ($o)"
echo "S10_P9_OPTIONC_CHECKS=$n FAILED=$fail"
exit $fail
