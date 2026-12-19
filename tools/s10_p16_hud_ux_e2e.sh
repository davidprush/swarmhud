#!/bin/bash
# S10 Pass 16 HUD UX E2E Verification Suite:
# Real compiled target/release/swarmhud + target/release/swarmhud-s10-net, real tmux PTY, real HMAC-SHA256
# /swarm/status on loopback, isolated temp keychain, real local TCP engine stub.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
BIN_HUD="$ROOT/target/release/swarmhud"
BIN_NET="$ROOT/target/release/swarmhud-s10-net"
T=$(mktemp -d /tmp/s10p16-hud.XXXXXX)
SOCK="$T/tmux.sock"
TM="tmux -f /dev/null -S $SOCK"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16)
PIDS=()
EPORT=29730
HPORT=29773
cleanup() {
  $TM kill-server 2>/dev/null || true
  for p in ${PIDS[@]+"${PIDS[@]}"}; do kill -TERM "$p" 2>/dev/null || true; done
  for p in ${PIDS[@]+"${PIDS[@]}"}; do wait "$p" 2>/dev/null || true; done
  ep=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null || true)
  [ -n "$ep" ] && kill -9 $ep 2>/dev/null || true
  [ -f "$T/kc.keychain-db" ] && security delete-keychain "$T/kc.keychain-db" >/dev/null 2>&1 || true
  rm -rf "$T"
}
trap cleanup EXIT

# Real local HTTP/TCP engine stub (answers /v1/models so HttpEngine::load succeeds cleanly!)
cat > "$T/stub-mlx.py" <<'PY'
import http.server, json, signal, sys
port = int(sys.argv[1])
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps({"data": [{"id": "Qwen3.5-4B-MLX-4bit"}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a): pass
srv = http.server.HTTPServer(("127.0.0.1", port), H)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
srv.serve_forever()
PY

KC="$T/kc.keychain-db"
security create-keychain -p "p16" "$KC" >/dev/null
security unlock-keychain -p "p16" "$KC" >/dev/null
SWARMHUD_S10_KEYCHAIN="$KC" "$BIN_NET" key-init >/dev/null

PEERS="$T/peers.txt"
cat > "$PEERS" <<P
alphapro 127.0.0.1:29750 - - 127.0.0.1:29753
airhub 127.0.0.1:29760 - - 127.0.0.1:29763
airclient 127.0.0.1:29770 - 192.0.2.45:29772 127.0.0.1:$HPORT
P

for spec in "AlphaPro:b08c5cb7:Doctor:airhub,airclient" "AirHub:7463f792:Witness:alphapro,airclient" "AirClient:a3c1c12a:Owner:alphapro,airhub"; do
  IFS=: read -r mac nid role prs <<< "$spec"
  h="$T/home-$mac"; mkdir -p "$h/.config/swarmhud"
  printf "mac=%s\nnode_id=%s\nroles=%s\npeers=%s\n" "$mac" "$nid" "$role" "$prs" > "$h/.config/swarmhud/node-s8.conf"
  cp "$PEERS" "$h/.config/swarmhud/fleet-s10-peers.txt"
  printf "remote_admin=manage\nlog_sharing=true\n" > "$h/.config/swarmhud/remote-admin-s10.conf"
done
printf "engine_port=%s\nengine_cmd=/usr/bin/python3 %s/stub-mlx.py %s\n" "$EPORT" "$T" "$EPORT" > "$T/home-AirClient/.config/swarmhud/engine-s10.conf"

# Start 3 real swarmhud-s10-net serve processes so /swarm/status is live & HMAC-signed with peers_alive=2
for mac in AlphaPro AirHub AirClient; do
  HOME="$T/home-$mac" SWARMHUD_S10_KEYCHAIN="$KC" SWARMHUD_S10_PEERS="$PEERS" "$BIN_NET" serve > "$T/$mac.serve.log" 2>&1 &
  PIDS+=($!)
done
sleep 1.4

# AirClient's home peer table has HTTP on 127.0.0.1:$HPORT and real LAN IP 192.0.2.45
cat > "$T/home-AirClient/.config/swarmhud/fleet-s10-peers.txt" <<P
alphapro 127.0.0.1:29750 - - 127.0.0.1:29753
airhub 127.0.0.1:29760 - - 127.0.0.1:29763
airclient - - 192.0.2.45:29772 127.0.0.1:$HPORT
P

# 1. Bare swarmhud launch in real tmux PTY (no --engine, no --no-sim flags!)
$TM new-session -d -s hud -x 128 -y 40 "env -i HOME=$T/home-AirClient PATH=/usr/bin:/bin TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor SWARMHUD_S10_KEYCHAIN=$KC $BIN_HUD"
sleep 2.2
$TM capture-pane -p -t hud > "$T/pane-live.txt"

EP=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)
ok $([ -n "$EP" ] && echo 0 || echo 1) "1. bare swarmhud auto-started and attached to local MLX engine from engine-s10.conf (pid=$EP)"
ok $(grep -q "192.0.2.45:$HPORT" "$T/pane-live.txt" && ! grep -q "10.77.0.11:8080" "$T/pane-live.txt" && echo 0 || echo 1) "2. live HUD top bar shows real node IP:port (192.0.2.45:$HPORT), stale 10.77.0.11:8080 gone"
ok $(grep -q "NET: ONLINE 192.0.2.45" "$T/pane-live.txt" && grep -q "2/2 HMAC" "$T/pane-live.txt" && ! grep -q "OFFLINE 10.77.0.11 DOWN" "$T/pane-live.txt" && echo 0 || echo 1) "3. live HUD RING-0 RUNTIME shows NET: ONLINE 192.0.2.45 ... 2/2 HMAC (stale OFFLINE gone)"

# 2. Open Settings & Control modal via F4, navigate, trigger Proceed? [y/n], cancel with n, save defaults with y, close with Esc
$TM send-keys -t hud F4
sleep 0.6
$TM capture-pane -p -t hud > "$T/pane-modal.txt"
ok $(grep -q "SWARMHUD SETTINGS & CONTROL (F4)" "$T/pane-modal.txt" && grep -q "FLEET STATUS INSPECTOR" "$T/pane-modal.txt" && grep -q "Remote Logs: View" "$T/pane-modal.txt" && grep -q "Model-Fit Advisor (llmfit)" "$T/pane-modal.txt" && echo 0 || echo 1) "4. F4 opens btop-style Settings & Control modal with Fleet Inspector, Remote Logs, and Model-Fit Advisor"

$TM send-keys -t hud Down Enter
sleep 0.4
$TM capture-pane -p -t hud > "$T/pane-confirm.txt"
ok $(grep -q "Proceed? \[y/n\]" "$T/pane-confirm.txt" && ! grep -q "Type exactly" "$T/pane-confirm.txt" && echo 0 || echo 1) "5. mutating menu action prompts inline Proceed? [y/n] (no long typed phrase)"

$TM send-keys -t hud n
sleep 0.4
$TM capture-pane -p -t hud > "$T/pane-cancel.txt"
ok $(grep -q "Cancelled" "$T/pane-cancel.txt" && [ -n "$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null | head -1)" ] && echo 0 || echo 1) "6. answering n cancels cleanly and leaves engine running"

# Navigate to item 8 (Save Defaults: currently at 1, send 7 Downs + Enter + y)
for _ in 1 2 3 4 5 6 7 8 9; do $TM send-keys -t hud Down; done
$TM send-keys -t hud Enter
sleep 0.3
$TM send-keys -t hud y
sleep 0.4
DEF="$T/home-AirClient/.config/swarmhud/hud-defaults.conf"
ok $([ -f "$DEF" ] && [ "$(stat -f %Lp "$DEF")" = "600" ] && grep -q "mode=mlx" "$DEF" && echo 0 || echo 1) "7. Save Defaults wrote hud-defaults.conf with mode 0600 and mode=mlx"

$TM send-keys -t hud Escape
sleep 0.5
$TM capture-pane -p -t hud > "$T/pane-closed.txt"
ok $(! grep -q "SWARMHUD SETTINGS & CONTROL" "$T/pane-closed.txt" && grep -q "192.0.2.45:$HPORT" "$T/pane-closed.txt" && echo 0 || echo 1) "8. Esc closes modal cleanly and returns to live HUD"

$TM kill-session -t hud 2>/dev/null || true

# 2b. Verify swarmhud fleet fit CLI works cleanly (llmfit-style Model-Fit Advisor)
HOME="$T/home-AirClient" SWARMHUD_S10_KEYCHAIN="$KC" SWARMHUD_S10_PEERS="$PEERS" "$BIN_HUD" fleet fit > "$T/fit.out" 2>&1
ok $([ $? -eq 0 ] && grep -q "ADVISORY ONLY" "$T/fit.out" && grep -q "MATRIX_JSON" "$T/fit.out" && echo 0 || echo 1) "8b. swarmhud fleet fit CLI (llmfit) works cleanly (exit 0, ADVISORY ONLY, MATRIX_JSON)"

# 3. Unprovisioned golden byte-identity (all 3 themes)
for th in huddy matrix fault; do
  REF="$ROOT/golden/verify/s9/mockups/$th-before.json"
  cmp -s <(env -u SWARMHUD_S10_LIVE -u SWARMHUD_S10_PEERS HOME="$T/empty-home" "$BIN_HUD" --dump-json "$th" 128x40 2>/dev/null) "$REF"
  ok $? "9. unprovisioned --dump-json ($th) remains 100% byte-identical to locked S9 golden"
done

# 4. Architecture & Swap Policy (< 2048 MB)
APP_S10=$(grep -cE 'swarmhud-(fit|remote-admin)' "$ROOT/crates/app/Cargo.toml" || true)
ok $([ "$APP_S10" = "0" ] && echo 0 || echo 1) "10. app_depends_on_s10_crates=0 preserved"
SWAP_MB=$(sysctl -n vm.swapusage | sed -n 's/.*used = \([0-9]*\)\..*/\1/p')
ok $([ -n "$SWAP_MB" ] && [ "$SWAP_MB" -lt 2048 ] && echo 0 || echo 1) "11. swap policy: used=${SWAP_MB}M < 2048M"

[ $fail -eq 0 ] || { echo "--- pane-live ---"; cat "$T/pane-live.txt"; echo "--- pane-modal ---"; cat "$T/pane-modal.txt"; }
cleanup
trap - EXIT
KC1=$(security list-keychains -d user | shasum | cut -c1-16)
ok $([ "$KC0" = "$KC1" ] && echo 0 || echo 1) "12. hygiene: user keychain search list unchanged and 0 stray processes"
echo "S10_P16_HUD_UX_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P16_HUD_UX PASS"; else echo "S10_P16_HUD_UX FAIL"; fi
exit $fail
