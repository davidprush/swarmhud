#!/bin/bash
# Measure idle CPU of the running TUI in a private tmux pty (128x40, truecolor).
# Light (one idle process); run after tools/s1_verify.sh. Usage: tools/idle_cpu.sh [seconds]
set -u
cd "$(dirname "$0")/.."
SECS=${1:-30}
SOCK=swarmhud-s1-idle
OUT=golden/verify/idle_cpu.txt
BIN=$(pwd)/target/release/swarmhud
tmux -L $SOCK kill-server 2>/dev/null
tmux -L $SOCK new-session -d -s idle -x 128 -y 40 "env TERM=xterm-256color COLORTERM=truecolor TERM_PROGRAM=ghostty $BIN"
sleep 3
PID=$(pgrep -n -f "^$BIN\$")
if [ -z "$PID" ]; then echo "swarmhud did not start" | tee $OUT; tmux -L $SOCK kill-server; exit 1; fi
tosec() { awk -F'[:.]' '{ if (NF==3) print $1*60+$2+$3/100; else print $1*3600+$2*60+$3+$4/100 }'; }
t0=$(ps -o time= -p $PID | tr -d ' ' | tosec)
samples=()
for i in $(seq 1 $SECS); do sleep 1; samples+=("$(ps -o %cpu= -p $PID | tr -d ' ')"); done
t1=$(ps -o time= -p $PID | tr -d ' ' | tosec)
rss=$(ps -o rss= -p $PID | tr -d ' ')
# Theme switch keypress still works after idling (Ctrl+T), then quit with Ctrl+C.
tmux -L $SOCK send-keys -t idle C-t; sleep 1
screen=$(tmux -L $SOCK capture-pane -p -t idle | head -3)
tmux -L $SOCK send-keys -t idle C-c; sleep 1
alive=$(kill -0 $PID 2>/dev/null && echo yes || echo no)
tmux -L $SOCK kill-server 2>/dev/null
{
  echo "pid=$PID seconds=$SECS"
  echo "cpu_time_start_s=$t0 cpu_time_end_s=$t1"
  awk -v a=$t0 -v b=$t1 -v s=$SECS 'BEGIN { printf "cpu_time_delta_s=%.2f avg_cpu_pct=%.3f\n", b-a, 100*(b-a)/s }'
  echo "ps_pcpu_samples=${samples[*]}"
  echo "rss_kib=$rss"
  echo "still_running_after_ctrl_c=$alive"
  echo "top_rows_after_ctrl_t:"; echo "$screen"
} | tee $OUT
