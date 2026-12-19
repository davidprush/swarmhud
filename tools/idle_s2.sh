#!/bin/bash
# S2 idle test: run the live TUI (MacTelemetry + labelled simulations) in a private tmux pty at
# 128x40 for SECONDS (default 1800 = 30 min); sample %CPU and RSS every 10 s; total CPU time.
# Light (one idle process, nice 10). Not gated (not a heavy job). Usage: tools/idle_s2.sh [seconds]
set -u
cd "$(dirname "$0")/.."
SECS=${1:-1800}
SOCK=swarmhud-s2-idle
OUT=golden/verify/s2/idle_${SECS}s.txt
mkdir -p golden/verify/s2
BIN=$(pwd)/target/release/swarmhud
tmux -L $SOCK kill-server 2>/dev/null
tmux -L $SOCK new-session -d -s idle -x 128 -y 40 "env TERM=xterm-256color COLORTERM=truecolor TERM_PROGRAM=ghostty nice -n 10 $BIN"
sleep 3
PID=$(pgrep -n -f "^$BIN\$")
if [ -z "$PID" ]; then echo "swarmhud did not start" | tee $OUT; tmux -L $SOCK kill-server; exit 1; fi
tosec() { awk -F'[:.]' '{ if (NF==3) print $1*60+$2+$3/100; else print $1*3600+$2*60+$3+$4/100 }'; }
t0=$(ps -o time= -p $PID | tr -d ' ' | tosec)
rss0=$(ps -o rss= -p $PID | tr -d ' ')
start=$(date '+%Y-%m-%d %H:%M:%S %Z')
first=$(tmux -L $SOCK capture-pane -p -t idle | sed -n 2p)
cpu=(); rss=()
n=$((SECS / 10))
for i in $(seq 1 $n); do sleep 10; cpu+=("$(ps -o %cpu= -p $PID | tr -d ' ')"); rss+=("$(ps -o rss= -p $PID | tr -d ' ')"); done
t1=$(ps -o time= -p $PID | tr -d ' ' | tosec)
rss1=$(ps -o rss= -p $PID | tr -d ' ')
last=$(tmux -L $SOCK capture-pane -p -t idle | sed -n 2p)
upt=$(tmux -L $SOCK capture-pane -p -t idle | grep -o "UPTM : [0-9:]*" | head -1)
tmux -L $SOCK send-keys -t idle C-c; sleep 1
alive=$(kill -0 $PID 2>/dev/null && echo yes || echo no)
tmux -L $SOCK kill-server 2>/dev/null
{
  echo "started=$start finished=$(date '+%Y-%m-%d %H:%M:%S %Z')"
  echo "pid=$PID seconds=$SECS samples=$n"
  echo "cpu_time_start_s=$t0 cpu_time_end_s=$t1"
  awk -v a=$t0 -v b=$t1 -v s=$SECS 'BEGIN { printf "cpu_time_delta_s=%.2f avg_cpu_pct=%.3f\n", b-a, 100*(b-a)/s }'
  printf '%s\n' "${cpu[@]}" | sort -n | awk '{a[NR]=$1} END {printf "ps_pcpu_min=%s median=%s max=%s\n", a[1], a[int((NR+1)/2)], a[NR]}'
  printf '%s\n' "${rss[@]}" | sort -n | awk -v r0=$rss0 -v r1=$rss1 '{a[NR]=$1} END {printf "rss_kib_start=%s end=%s min=%s max=%s\n", r0, r1, a[1], a[NR]}'
  echo "screen_row2_start: $first"
  echo "screen_row2_end:   $last"
  echo "uptime_on_screen_at_end: $upt"
  echo "still_running_after_ctrl_c=$alive"
} | tee $OUT
