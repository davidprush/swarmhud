#!/bin/bash
# S3 polish: PTY click-through of the interactive TUI in tmux (socket inside the project). Every key, every slash
# command, theme switch and back (F5/F6/F7 and Ctrl+T), F2 app launch keys, resize 128x40 -> 44 -> 52 -> 40,
# Ctrl+L redraw and Ctrl+C quit. Each step is checked on the captured screen; PASS/FAIL per step.
# usage: tools/s3_pty_clickthrough.sh   (not self-gating; run through bm-gate)
set -u
cd "$(dirname "$0")/.."
ROOTD=$(pwd)
export TMUX_TMPDIR="$ROOTD/tmp" TMPDIR="$ROOTD/tmp"
V=golden/verify/s3_polish/clickthrough; rm -rf $V; mkdir -p $V tmp
BIN=$ROOTD/target/release/swarmhud; PY=tools/venv/bin/python3
SOCK="$ROOTD/tmp/tmux-s3click.sock"; T="tmux -f /dev/null -S $SOCK"
cleanup() { $T kill-server 2>/dev/null; rm -f "$SOCK"; }
trap cleanup EXIT
domref() { $BIN --dump-json $1 128x40 --fixture golden/fixtures/botmachine_telemetry.txt | $PY -c 'import json,sys,collections; d=json.load(sys.stdin); print(collections.Counter(c[2] for r in d["cells"] for c in r).most_common(1)[0][0])'; }
R_huddy=$(domref huddy); R_matrix=$(domref matrix); R_fault=$(domref fault)
echo "dominant bg per theme: huddy=$R_huddy matrix=$R_matrix fault=$R_fault"
pass=0; fail=0; n=0
cap() { n=$((n+1)); f=$(printf "%02d" $n)_$1; $T capture-pane -p -e -t c > "$V/$f.ansi"; $T capture-pane -p -t c > "$V/$f.txt"; LAST="$V/$f"; }
ok() { echo "PASS $1"; pass=$((pass+1)); }
bad() { echo "FAIL $1"; fail=$((fail+1)); }
has() { grep -qF -- "$2" "$LAST.txt" && ok "$1: '$2'" || bad "$1: '$2' not on screen"; }
hasnt() { grep -qF -- "$2" "$LAST.txt" && bad "$1: '$2' still on screen" || ok "$1: no '$2'"; }
theme_is() { # dominant background colour of the capture = the theme canvas
  $PY tools/ansi_to_dump.py "$LAST.ansi" 128 40 000000 "$LAST.json" >/dev/null
  got=$($PY -c 'import json,sys,collections; d=json.load(open(sys.argv[1])); print(collections.Counter(c[2] for r in d["cells"] for c in r).most_common(1)[0][0])' "$LAST.json")
  eval want=\$R_$2
  [ "$got" = "$want" ] && ok "$1: theme $2 (bg $got)" || bad "$1: theme $2 (bg $got, expected $want)"
}
key() { $T send-keys -t c "$@"; sleep 0.7; }
typ() { $T send-keys -t c -l "$1"; $T send-keys -t c Enter; sleep 0.7; }

$T new-session -d -s c -x 128 -y 40 "env TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor $BIN --fixture $ROOTD/golden/fixtures/botmachine_telemetry.txt"
sleep 2.5
cap f1; has F1 "GPU HUD :: nvtop"; has F1 "FOCUS:CHAT"; has F1 "Ghostty 128x40 + TTY"
theme_is start huddy
key F2; cap f2; has F2 "INSTALLED APPS (RAM-FS)"; has F2 "TAB:Focus  1/Enter:Run  ESC:Chat"
key Tab; cap tab; has TAB "FOCUS:APP"
key 1; cap launch1; has "F2 key 1" "APP :: sysmon"
key F2; key Enter; cap launchEnter; has "F2 Enter" "APP :: sysmon"
key Escape; cap esc; has ESC "FOCUS:CHAT"
key C-w; cap ctrlw; has "Ctrl+W" "FOCUS:APP"; key Escape
key F3; cap f3; has F3 "sandboxed app slot: not active yet (S6)"
key F1; cap f1b; has "F1 back" "GPU HUD :: nvtop"
key F6; cap f6; theme_is F6 matrix
key F7; cap f7; theme_is F7 fault
key F5; cap f5; theme_is "F5 (back)" huddy
key C-t; cap ct1; theme_is "Ctrl+T #1" matrix
key C-t; cap ct2; theme_is "Ctrl+T #2" fault
key C-t; cap ct3; theme_is "Ctrl+T #3 (back)" huddy
typ "/help"; cap help; has /help "Commands: /help /clear /reset /effort /tools /apps /net"; has /help "Themes: Ctrl+T"
typ "/effort"; cap effort; has /effort "effort LOW"; has /effort "EFF:LOW"
typ "/tools"; cap tools; has /tools "tools ON"; has /tools "TOOLS:ON"
typ "/tools"; cap tools2; has "/tools again" "TOOLS:OFF"
typ "/net"; cap net; has /net "NET TB 10.77.0.11 LIVE (SIM)"
typ "/bogus"; cap bogus; has "/bogus" "Unknown command: /bogus (try /help)"
typ "hello"; cap chat; has "chat without engine" "chat needs a local engine: start swarmhud with --engine"
typ "/clear"; cap clear; hasnt /clear "roll call"; hasnt /clear "Commands:"
typ "/reset"; cap reset; has /reset "session reset"
typ "/apps"; cap apps; has /apps "INSTALLED APPS (RAM-FS)"
key F1; key C-l; cap redraw; has "Ctrl+L" "GPU HUD :: nvtop"
for sz in 44 52 40; do
  $T resize-window -t c -x 128 -y $sz; sleep 1.0; cap resize$sz; has "resize 128x$sz" "Ghostty 128x$sz + TTY"
  rows=$(wc -l < "$LAST.txt" | tr -d ' '); [ "$rows" -ge "$sz" ] && ok "resize 128x$sz rows=$rows" || bad "resize 128x$sz rows=$rows"
  grep -q "└──.*┘└──.*┘" "$LAST.txt" && ok "resize 128x$sz: both panels closed" || bad "resize 128x$sz: panel bottoms missing"
done
key C-c; sleep 1
if $T has-session -t c 2>/dev/null && $T list-panes -t c -F '#{pane_dead}' | grep -q 0; then bad "Ctrl+C quit"; else ok "Ctrl+C quit (process exited)"; fi
pgrep -fl "target/release/swarmhud" && bad "stray swarmhud" || ok "no swarmhud process left"
echo "clickthrough pass=$pass fail=$fail steps=$n"
[ $fail = 0 ]
