#!/bin/bash
# S10 Pass 15: [y/n] confirmation + self-management regression (real compiled swarmhud + swarmhud-s10-net,
# real HMAC-SHA256 HTTP/UDP, isolated temp keychain, real local TCP engine stub). Isolated fixture homes only.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
BIN_HUD="$ROOT/target/release/swarmhud"
BIN_NET="$ROOT/target/release/swarmhud-s10-net"
T=$(mktemp -d /tmp/s10p15-self.XXXXXX)
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16)
PIDS=()
EPORT=29630
cleanup() {
  for p in ${PIDS[@]+"${PIDS[@]}"}; do kill -TERM "$p" 2>/dev/null || true; done
  for p in ${PIDS[@]+"${PIDS[@]}"}; do wait "$p" 2>/dev/null || true; done
  ep=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null || true)
  [ -n "$ep" ] && kill -9 $ep 2>/dev/null || true
  [ -f "$T/kc.keychain-db" ] && security delete-keychain "$T/kc.keychain-db" >/dev/null 2>&1 || true
  rm -rf "$T"
}
trap cleanup EXIT

cat > "$T/stub-engine.py" <<'PY'
import signal, socket, sys
port = int(sys.argv[1])
s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port))
s.listen(8)
run = True
def stop(*_):
    global run; run = False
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

KC="$T/kc.keychain-db"
security create-keychain -p "p15" "$KC" >/dev/null
security unlock-keychain -p "p15" "$KC" >/dev/null
SWARMHUD_S10_KEYCHAIN="$KC" "$BIN_NET" key-init >/dev/null

PEERS="$T/peers.txt"
cat > "$PEERS" <<'P'
alphapro 127.0.0.1:29650 - - 127.0.0.1:29653
airhub 127.0.0.1:29660 - - 127.0.0.1:29663
airclient 127.0.0.1:29670 - - 127.0.0.1:29673
P
for spec in "AlphaPro:b08c5cb7:Doctor:airhub,airclient" "AirHub:7463f792:Witness:alphapro,airclient" "AirClient:a3c1c12a:Owner:alphapro,airhub"; do
  IFS=: read -r mac nid role prs <<< "$spec"
  h="$T/home-$mac"; mkdir -p "$h/.config/swarmhud"
  printf "mac=%s\nnode_id=%s\nroles=%s\npeers=%s\n" "$mac" "$nid" "$role" "$prs" > "$h/.config/swarmhud/node-s8.conf"
  cp "$PEERS" "$h/.config/swarmhud/fleet-s10-peers.txt"
  printf "remote_admin=manage\nlog_sharing=true\n" > "$h/.config/swarmhud/remote-admin-s10.conf"
done
printf "engine_port=%s\nengine_cmd=/usr/bin/python3 %s/stub-engine.py %s\n" "$EPORT" "$T" "$EPORT" > "$T/home-AirClient/.config/swarmhud/engine-s10.conf"

for mac in AlphaPro AirHub AirClient; do
  HOME="$T/home-$mac" SWARMHUD_S10_KEYCHAIN="$KC" SWARMHUD_S10_PEERS="$PEERS" SWARMHUD_S10_LIVE_LOG="$T/$mac.live.log" "$BIN_NET" serve > "$T/$mac.serve.log" 2>&1 &
  PIDS+=($!)
done
sleep 1.2

# fleetc <home mac> <answer> <args...>: runs swarmhud fleet from that Mac, piping <answer> to the confirmation
fleetc() { local m=$1 ans=$2; shift 2; printf '%s\n' "$ans" | HOME="$T/home-$m" SWARMHUD_S10_KEYCHAIN="$KC" SWARMHUD_S10_PEERS="$PEERS" "$BIN_HUD" fleet "$@"; }
fleetq() { local m=$1; shift; HOME="$T/home-$m" SWARMHUD_S10_KEYCHAIN="$KC" SWARMHUD_S10_PEERS="$PEERS" "$BIN_HUD" fleet "$@"; }
elist() { /usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1; }

# Static audit: no long typed confirmation prompt in any S10 source/script/doc
hits=$(grep -l "Type exactly" crates/remote-admin/src/*.rs crates/remote-admin/src/bin/*.rs tools/fleet/swarmhud-fleet-s10.zsh tools/s10_fleet_doc.py docs/S10_FLEET_PASTE_BLOCKS.md 2>/dev/null | wc -l | tr -d ' ')
ok $([ "$hits" = 0 ] && echo 0 || echo 1) "static: 'Type exactly' appears 0 times in S10 CLI sources, fleet script, doc generator, and paste blocks"
HOME="$T/home-AirClient" "$BIN_HUD" fleet --help > "$T/help.out" 2>&1
ok $(grep -q "Proceed? \[y/n\]" "$T/help.out" && ! grep -qi "typed phrase" "$T/help.out" && echo 0 || echo 1) "swarmhud fleet --help describes Proceed? [y/n] and no typed phrase"

# Baseline
fleetq AirClient status > "$T/st0.out" 2>&1
ok $(grep -q "FLEET_STATUS nodes=3 verified=3 offline=0 bad_signature=0" "$T/st0.out" && grep -q "^airclient.*peers_alive=2" "$T/st0.out" && echo 0 || echo 1) "baseline: 3/3 verified, airclient peers_alive=2"

# [y/n] refusals: n, yes, empty, N, the old long phrase -> exit 4, nothing sent, engine stays stopped
i=0
for ans in "n" "yes" "" "N" "START SWARMHUD ENGINE ON AIRCLIENT" "YES"; do
  i=$((i+1))
  fleetc AirClient "$ans" start airclient > "$T/ref$i.out" 2>&1; rc=$?
  sleep 0.3
  ok $([ $rc -eq 4 ] && grep -q "Proceed? \[y/n\]" "$T/ref$i.out" && grep -q "REFUSED HERE: not confirmed" "$T/ref$i.out" && ! grep -q "Type exactly" "$T/ref$i.out" && [ -z "$(elist)" ] && echo 0 || echo 1) "answer '$ans' to self start: refused (rc=$rc), nothing sent, engine still stopped"
done

# Self-management: AirClient -> airclient with y / Y
fleetc AirClient "y" start airclient > "$T/self-start.out" 2>&1; rc=$?
sleep 0.8
EP=$(elist)
ok $([ $rc -eq 0 ] && grep -q "Proceed? \[y/n\]" "$T/self-start.out" && grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200" "$T/self-start.out" && ! grep -q "unenrolled" "$T/self-start.out" && [ -n "$EP" ] && echo 0 || echo 1) "self: swarmhud fleet start airclient on AirClient with 'y' -> RECEIPT verified status=200, engine running (pid=$EP)"
fleetq AirClient status > "$T/st1.out" 2>&1
ok $(grep -q "^airclient.*running.*verified (HMAC-SHA256)" "$T/st1.out" && grep -q "^airclient.*peers_alive=2" "$T/st1.out" && ! grep -q "peers_alive=3" "$T/st1.out" && echo 0 || echo 1) "self start: airclient reports running and peers_alive=2 (self not counted as a remote peer)"
for m in AlphaPro AirHub; do
  fleetq $m status > "$T/st1-$m.out" 2>&1
  ok $(grep -q "^$(echo $m | tr A-Z a-z).*peers_alive=2" "$T/st1-$m.out" && echo 0 || echo 1) "self start: $m still reports peers_alive=2"
done

fleetc AirClient "Y" logs airclient 5 > "$T/self-logs.out" 2>&1; rc=$?
ok $([ $rc -eq 0 ] && grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200" "$T/self-logs.out" && ! grep -q "unenrolled" "$T/self-logs.out" && echo 0 || echo 1) "self: swarmhud fleet logs airclient on AirClient -> RECEIPT verified status=200 (log_sharing=true)"

fleetc AirClient " y " restart airclient > "$T/self-restart.out" 2>&1; rc=$?
sleep 0.8
ok $([ $rc -eq 0 ] && grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200" "$T/self-restart.out" && [ -n "$(elist)" ] && echo 0 || echo 1) "self: swarmhud fleet restart airclient with ' y ' (trimmed) -> RECEIPT verified, engine running"

fleetc AirClient "Y" stop airclient > "$T/self-stop.out" 2>&1; rc=$?
sleep 0.8
fleetq AirClient status > "$T/st2.out" 2>&1
ok $([ $rc -eq 0 ] && grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200" "$T/self-stop.out" && [ -z "$(elist)" ] && grep -q "^airclient.*stopped" "$T/st2.out" && grep -q "^airclient.*peers_alive=2" "$T/st2.out" && echo 0 || echo 1) "self: swarmhud fleet stop airclient with 'Y' -> RECEIPT verified, engine stopped, peers_alive=2"

# Remote management still works with y (AlphaPro -> airclient), and [y/n] shows instead of a typed phrase
fleetc AlphaPro "y" start airclient > "$T/rem-start.out" 2>&1; rc=$?
sleep 0.8
ok $([ $rc -eq 0 ] && grep -q "Proceed? \[y/n\]" "$T/rem-start.out" && ! grep -q "Type exactly" "$T/rem-start.out" && grep -q "RECEIPT verified (HMAC-SHA256) from airclient" "$T/rem-start.out" && [ -n "$(elist)" ] && echo 0 || echo 1) "remote: AlphaPro -> airclient start with 'y' -> RECEIPT verified, engine running"
fleetc AlphaPro "n" stop airclient > "$T/rem-n.out" 2>&1; rc=$?
sleep 0.3
ok $([ $rc -eq 4 ] && [ -n "$(elist)" ] && echo 0 || echo 1) "remote: AlphaPro -> airclient stop answered 'n' -> refused, engine still running"
fleetc AlphaPro "y" stop airclient > "$T/rem-stop.out" 2>&1; rc=$?
sleep 0.6
ok $([ $rc -eq 0 ] && [ -z "$(elist)" ] && echo 0 || echo 1) "remote: AlphaPro -> airclient stop with 'y' -> engine stopped"

# Self-management still obeys policy: remote_admin=read refuses self mutation
printf "remote_admin=read\nlog_sharing=false\n" > "$T/home-AirHub/.config/swarmhud/remote-admin-s10.conf"
sleep 0.5
fleetc AirHub "y" stop airhub > "$T/self-ro.out" 2>&1; rc=$?
ok $([ $rc -ne 0 ] && grep -q "not opted in" "$T/self-ro.out" && echo 0 || echo 1) "self: AirHub with remote_admin=read refuses its own stop (policy still enforced, rc=$rc)"
fleetc AirHub "y" logs airhub 5 > "$T/self-nolog.out" 2>&1; rc=$?
ok $([ $rc -ne 0 ] && grep -q "log sharing off" "$T/self-nolog.out" && echo 0 || echo 1) "self: AirHub with log_sharing=false refuses its own logs (policy still enforced, rc=$rc)"

[ $fail -eq 0 ] || { for f in "$T"/self-*.out "$T"/ref1.out "$T"/st1.out; do echo "--- $f"; cat "$f"; done; tail -5 "$T/AirClient.serve.log"; }
cleanup
trap - EXIT
KC1=$(security list-keychains -d user | shasum | cut -c1-16)
ok $([ "$KC0" = "$KC1" ] && echo 0 || echo 1) "hygiene: user keychain search list unchanged"
echo "S10_P15_SELF_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P15_SELF PASS"; else echo "S10_P15_SELF FAIL"; fi
exit $fail
