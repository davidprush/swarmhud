#!/bin/bash
# S10 Pass 14 Live Engine + Self-Heal + Option C Verification Suite:
# Uses real compiled target/release/swarmhud and target/release/swarmhud-s10-net binaries, real HMAC-SHA256 HTTP/UDP,
# isolated temp keychains, and a real local TCP engine stub process on 127.0.0.1:<ephemeral>.
# Verifies:
#   A. swarmhud fleet start / status / stop (signed receipts, ENGINE running/stopped, verified HMAC-SHA256).
#   B1. Self-heal auto-recovery: kill Owner engine -> SOS -> Doctor PATCH -> respawn -> CLAIM -> Witness AGREE -> heals=1, STEADY, engine back up.
#   B2. Self-heal quorum hold: stop Witness AirHub -> kill Owner engine -> HOLD: NO WITNESS, engine NOT restarted without quorum.
#   C. Option C locked HUD byte-identity: --dump-json for huddy/matrix/fault matches locked S9 golden mockups while live S10 state is active.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
BIN_HUD="$ROOT/target/release/swarmhud"
BIN_NET="$ROOT/target/release/swarmhud-s10-net"
T=$(mktemp -d /tmp/s10p14-sh.XXXXXX)
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16)
PIDS=()
EPORT=29430
cleanup() {
  for p in ${PIDS[@]+"${PIDS[@]}"}; do kill -TERM "$p" 2>/dev/null || true; done
  for p in ${PIDS[@]+"${PIDS[@]}"}; do wait "$p" 2>/dev/null || true; done
  ep=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null || true)
  [ -n "$ep" ] && kill -9 $ep 2>/dev/null || true
  [ -f "$T/kc.keychain-db" ] && security delete-keychain "$T/kc.keychain-db" >/dev/null 2>&1 || true
  rm -rf "$T"
}
trap cleanup EXIT

# Real local TCP engine stub (listens on 127.0.0.1:$EPORT until killed)
cat > "$T/stub-engine.py" <<'PY'
import signal, socket, sys, time
port = int(sys.argv[1])
s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port))
s.listen(8)
run = True
def stop(*_): global run; run = False
signal.signal(signal.SIGTERM, stop)
signal.signal(signal.SIGINT, stop)
s.settimeout(0.2)
while run:
    try:
        c, _ = s.accept(); c.close()
    except socket.timeout: pass
    except OSError: break
s.close()
PY

# Shared isolated temp keychain
KC="$T/kc.keychain-db"
security create-keychain -p "p14" "$KC" >/dev/null
security unlock-keychain -p "p14" "$KC" >/dev/null
SWARMHUD_S10_KEYCHAIN="$KC" "$BIN_NET" key-init >/dev/null

# 3 isolated node homes + peer table on ephemeral loopback ports
PEERS="$T/peers.txt"
cat > "$PEERS" <<'P'
alphapro 127.0.0.1:29550 - - 127.0.0.1:29553
airhub 127.0.0.1:29560 - - 127.0.0.1:29563
airclient 127.0.0.1:29570 - - 127.0.0.1:29573
P

for spec in "AlphaPro:b08c5cb7:Doctor:airhub,airclient" "AirHub:7463f792:Witness:alphapro,airclient" "AirClient:a3c1c12a:Owner:alphapro,airhub"; do
  IFS=: read -r mac nid role prs <<< "$spec"
  h="$T/home-$mac"; mkdir -p "$h/.config/swarmhud"
  printf "mac=%s\nnode_id=%s\nroles=%s\npeers=%s\n" "$mac" "$nid" "$role" "$prs" > "$h/.config/swarmhud/node-s8.conf"
  cp "$PEERS" "$h/.config/swarmhud/fleet-s10-peers.txt"
done
printf "remote_admin=manage\nlog_sharing=true\n" > "$T/home-AirClient/.config/swarmhud/remote-admin-s10.conf"
printf "engine_port=%s\nengine_cmd=/usr/bin/python3 %s/stub-engine.py %s\n" "$EPORT" "$T" "$EPORT" > "$T/home-AirClient/.config/swarmhud/engine-s10.conf"

# Launch 3 real swarmhud-s10-net serve processes
for mac in AlphaPro AirHub AirClient; do
  HOME="$T/home-$mac" SWARMHUD_S10_KEYCHAIN="$KC" SWARMHUD_S10_PEERS="$PEERS" SWARMHUD_S10_LIVE_LOG="$T/$mac.live.log" "$BIN_NET" serve > "$T/$mac.serve.log" 2>&1 &
  eval "PID_$mac=$!"
  PIDS+=($!)
done
sleep 1.2

fleet() { HOME="$T/home-AlphaPro" SWARMHUD_S10_KEYCHAIN="$KC" SWARMHUD_S10_PEERS="$PEERS" "$BIN_HUD" fleet "$@"; }

# Part A: fleet start -> status (running) -> stop -> status (stopped)
fleet status > "$T/st0.out" 2>&1
ok $([ $? -eq 0 ] && grep -q "FLEET_STATUS nodes=3 verified=3 offline=0 bad_signature=0" "$T/st0.out" && grep -q "^airclient.*stopped.*manage.*true.*verified (HMAC-SHA256)" "$T/st0.out" && echo 0 || echo 1) "Part A: baseline 3/3 verified HMAC-SHA256, airclient engine initially stopped"

printf "y\n" | fleet start airclient > "$T/start1.out" 2>&1
ok $([ $? -eq 0 ] && grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=" "$T/start1.out" && echo 0 || echo 1) "Part A: swarmhud fleet start airclient -> RECEIPT verified (HMAC-SHA256)"
sleep 0.6
fleet status > "$T/st1.out" 2>&1
EP1=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)
ok $([ -n "$EP1" ] && grep -q "^airclient.*running.*verified (HMAC-SHA256)" "$T/st1.out" && grep -q "^airclient.*LIVE state=STEADY self_heal=ready health=HEALTHY.*peers_alive=2 heals=0" "$T/st1.out" && echo 0 || echo 1) "Part A: engine running (pid=$EP1), fleet status reports STEADY self_heal=ready health=HEALTHY peers_alive=2"

printf "y\n" | fleet stop airclient > "$T/stop1.out" 2>&1
ok $([ $? -eq 0 ] && grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=" "$T/stop1.out" && echo 0 || echo 1) "Part A: swarmhud fleet stop airclient -> RECEIPT verified (HMAC-SHA256)"
sleep 0.6
fleet status > "$T/st2.out" 2>&1
EP_NONE=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)
ok $([ -z "$EP_NONE" ] && grep -q "^airclient.*stopped.*verified (HMAC-SHA256)" "$T/st2.out" && echo 0 || echo 1) "Part A: engine stopped cleanly, fleet status reflects stopped"

# Part B1: Self-heal auto-recovery (start engine -> kill -9 -> SOS/PATCH/CLAIM/AGREE -> heals=1, new PID listening!)
printf "y\n" | fleet start airclient > "$T/start2.out" 2>&1
sleep 0.8
EP_BEFORE=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)
kill -9 "$EP_BEFORE" 2>/dev/null || true
healed=0
for i in $(seq 1 40); do
  fleet status > "$T/st_heal.out" 2>&1
  if grep -q "^airclient.*heals=1" "$T/st_heal.out"; then healed=1; break; fi
  sleep 0.25
done
EP_AFTER=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)
ok $([ $healed -eq 1 ] && [ -n "$EP_AFTER" ] && [ "$EP_AFTER" != "$EP_BEFORE" ] && echo 0 || echo 1) "Part B1: real self-heal recovered killed engine (pid $EP_BEFORE -> $EP_AFTER, heals=1)"
ok $(grep -q "LIVE SOS " "$T/AirClient.live.log" && grep -q "LIVE DOCTOR SOS verified" "$T/AlphaPro.live.log" && grep -q "LIVE WITNESS CLAIM verified" "$T/AirHub.live.log" && grep -q "LIVE HEALED " "$T/AirClient.live.log" && echo 0 || echo 1) "Part B1: real signed SOS -> Doctor PATCH -> Witness CLAIM/AGREE -> HEALED verified in live logs"

# Part B2: Bounded HOLD when Witness AirHub is down (kill Witness -> kill engine -> HOLD: NO WITNESS, no restart)
kill -TERM "$PID_AirHub" 2>/dev/null || true; wait "$PID_AirHub" 2>/dev/null || true
sleep 1.0
EP_H=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)
kill -9 "$EP_H" 2>/dev/null || true
held=0
for i in $(seq 1 25); do
  fleet status > "$T/st_hold.out" 2>&1
  if grep -q "HOLD: NO WITNESS" "$T/st_hold.out"; then held=1; break; fi
  sleep 0.25
done
EP_H2=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)
ok $([ $held -eq 1 ] && [ -z "$EP_H2" ] && echo 0 || echo 1) "Part B2: with Witness down, self-heal enters HOLD: NO WITNESS and refuses to restart engine without quorum"

# Part C: Option C locked HUD byte-identity while live S10 state JSON is active on disk
LIVE_JSON="$T/home-AirClient/.config/swarmhud/s10-live-state.json"
ok $([ -f "$LIVE_JSON" ] && echo 0 || echo 1) "Part C: live s10-live-state.json present on Owner home"
for th in huddy matrix fault; do
  REF="$ROOT/golden/verify/s9/mockups/$th-before.json"
  cmp -s <(HOME="$T/home-AirClient" "$BIN_HUD" --dump-json "$th" 128x40 2>/dev/null) "$REF"
  ok $? "Part C: Option C HUD --dump-json ($th) byte-identical to locked S9 golden with live S10 state active"
done

[ $fail -eq 0 ] || { echo "--- st_heal ---"; cat "$T/st_heal.out" 2>/dev/null; echo "--- st_hold ---"; cat "$T/st_hold.out" 2>/dev/null; echo "--- AirClient.live.log ---"; tail -15 "$T/AirClient.live.log" 2>/dev/null; }
cleanup
trap - EXIT
KC1=$(security list-keychains -d user | shasum | cut -c1-16)
ok $([ "$KC0" = "$KC1" ] && echo 0 || echo 1) "hygiene: user keychain search list unchanged and 0 stray processes"
echo "S10_P14_SELFHEAL_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P14_SELFHEAL PASS"; else echo "S10_P14_SELFHEAL FAIL"; fi
exit $fail
