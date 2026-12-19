#!/bin/bash
# S10 Pass 18 E2E: guided first-run onboarding (swarmhud init) + HMAC-SHA256 collaborative
# swarm chat routing (TB -> ETH -> WIFI failover, explicit peer, 401/403 auth rejection).
# Uses an isolated TempKeychain (never touches login.keychain-db) and cleans up all temp files/procs.
set -euo pipefail
cd "$(dirname "$0")/.."

HUD=target/release/swarmhud
NET=target/release/swarmhud-s10-net
[ -x "$HUD" ] || { echo "FAIL: missing $HUD"; exit 1; }
[ -x "$NET" ] || { echo "FAIL: missing $NET"; exit 1; }

W=$(mktemp -d /tmp/s10p18.XXXXXX)
PIDS=()
cleanup() {
  for p in "${PIDS[@]:-}"; do
    kill -TERM "$p" 2>/dev/null || true
  done
  wait 2>/dev/null || true
  rm -rf "$W"
}
trap cleanup EXIT

PASS=0
FAIL=0
chk() {
  local desc="$1"; shift
  if "$@"; then
    echo "PASS: $desc"
    PASS=$((PASS + 1))
  else
    echo "FAIL: $desc"
    FAIL=$((FAIL + 1))
  fi
}

# 1. swarmhud --help documents swarmhud init
chk "swarmhud --help lists swarmhud init" bash -c '"$1" --help | grep -q "swarmhud init"' _ "$HUD"

# 2. swarmhud init cancel writes nothing
C_CANCEL="$W/cfg-cancel"
printf "1\n1\n1\n18430\n\nnode-cancel\nn\n" | "$HUD" init --config-dir "$C_CANCEL" >/dev/null
chk "swarmhud init cancel writes no files" test ! -f "$C_CANCEL/engine-s10.conf"

# 3. swarmhud init standalone writes 0600 configs with zero hardcoded hosts/IPs/paths
C_SA="$W/cfg-sa"
printf "1\n3\n1\n18430\n\nnode-standalone\ny\n" | "$HUD" init --config-dir "$C_SA" >/dev/null
chk "standalone init creates hud-defaults.conf (0600)" test "$(stat -f "%Lp" "$C_SA/hud-defaults.conf")" = "600"
chk "standalone init creates engine-s10.conf (0600)" test "$(stat -f "%Lp" "$C_SA/engine-s10.conf")" = "600"
chk "standalone init creates node-s8.conf with Owner role" grep -q "roles=Owner" "$C_SA/node-s8.conf"
chk "standalone init sets chat_route=auto" grep -q "chat_route=auto" "$C_SA/hud-defaults.conf"
chk "standalone init has zero hardcoded hosts/IPs/paths" bash -c '! grep -Eq "AlphaPro|AirHub|AirClient|192\.168\.86\.|/Users/david" "$1"/*' _ "$C_SA"

# 4. swarmhud init swarm writes 0600 fleet-s10-peers.txt
C_SW="$W/cfg-sw"
printf "2\n2\n2\n18430\n\nnode-a\n192.0.2.10\nnode-b 192.0.2.11 18453\n\nY\n" | "$HUD" init --config-dir "$C_SW" >/dev/null
chk "swarm init creates fleet-s10-peers.txt (0600)" test "$(stat -f "%Lp" "$C_SW/fleet-s10-peers.txt")" = "600"
chk "swarm init peer table contains node-b" grep -q "node-b - 192.0.2.11:18451 - 192.0.2.11:18453" "$C_SW/fleet-s10-peers.txt"
chk "swarm init remote-admin.conf has manage" grep -q "remote_admin=manage" "$C_SW/remote-admin.conf"

# 5. Live HMAC-SHA256 collaborative routing E2E (isolated TempKeychain, 2 mock MLX peers: peer-b on TB, peer-c on WIFI)
read -r MLX_B MLX_C UDP_B HTTP_B UDP_C HTTP_C < <(python3 - <<"PY"
import socket
socks = []
ports = []
for _ in range(6):
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    ports.append(s.getsockname()[1])
    socks.append(s)
for s in socks:
    s.close()
print(*ports)
PY
)

mkfifo "$W/kc.fifo"
exec 3<>"$W/kc.fifo"
"$NET" kc-hold "$W/kc" 1 < "$W/kc.fifo" > "$W/kc.path" &
PIDS+=($!)
for _ in $(seq 1 40); do
  [ -s "$W/kc.path" ] && break
  sleep 0.1
done
KC_PATH=$(cat "$W/kc.path")
chk "isolated TempKeychain created" test -f "$KC_PATH"

python3 - "$MLX_B" "reply-from-peer-b-tb" <<"PY" &
import http.server, json, sys
port, msg = int(sys.argv[1]), sys.argv[2]
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        raw = self.rfile.read(n)
        req_j = json.loads(raw.decode("utf-8"))
        if req_j.get("chat_template_kwargs", {}).get("enable_thinking") is not False:
            self.send_response(400); self.end_headers(); return
        model = "Qwen3.5-4B-MLX-4bit"
        content = msg
        # Pass 20: mimic mlx_lm.server's "default_model" placeholder and a multi-line reply.
        if "p20" in str(req_j.get("messages", [{}])[0].get("content", "")):
            model = "default_model"
            content = "Here are the options:\n\n1. First item\n2. Second item\n\n#### Linux\nDone"
        body = json.dumps({"model": model, "choices": [{"message": {"role": "assistant", "content": content}}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args): pass
http.server.HTTPServer(("127.0.0.1", port), H).serve_forever()
PY
PIDS+=($!)

python3 - "$MLX_C" "reply-from-peer-c-wifi" <<"PY" &
import http.server, json, sys
port, msg = int(sys.argv[1]), sys.argv[2]
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        raw = self.rfile.read(n)
        req_j = json.loads(raw.decode("utf-8"))
        if req_j.get("chat_template_kwargs", {}).get("enable_thinking") is not False:
            self.send_response(400); self.end_headers(); return
        body = json.dumps({"model": "Qwen3.5-4B-MLX-4bit", "choices": [{"message": {"role": "assistant", "content": None, "reasoning": msg}}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args): pass
http.server.HTTPServer(("127.0.0.1", port), H).serve_forever()
PY
PIDS+=($!)

PEERS_FILE="$W/fleet-s10-peers.txt"
cat > "$PEERS_FILE" <<EOF
peer-a 127.0.0.1:19991 - - 127.0.0.1:19992
peer-b 127.0.0.1:$UDP_B - - 127.0.0.1:$HTTP_B
peer-c - - 127.0.0.1:$UDP_C 127.0.0.1:$HTTP_C
EOF

for spec in "peer-b:$MLX_B:Doctor" "peer-c:$MLX_C:Witness"; do
  IFS=: read -r ph pm pr <<< "$spec"
  mkdir -p "$W/home-$ph/.config/swarmhud"
  printf "mac=%s\nroles=%s\n" "$ph" "$pr" > "$W/home-$ph/.config/swarmhud/node-s8.conf"
  printf "engine_port=%s\n" "$pm" > "$W/home-$ph/.config/swarmhud/engine-s10.conf"
  printf "remote_admin=read\n" > "$W/home-$ph/.config/swarmhud/remote-admin.conf"
  cp "$PEERS_FILE" "$W/home-$ph/.config/swarmhud/fleet-s10-peers.txt"
done

HOME="$W/home-peer-b" SWARMHUD_S10_KEYCHAIN="$KC_PATH" SWARMHUD_S10_PEERS="$PEERS_FILE" "$NET" serve >/dev/null 2>&1 &
PIDS+=($!)
HOME="$W/home-peer-c" SWARMHUD_S10_KEYCHAIN="$KC_PATH" SWARMHUD_S10_PEERS="$PEERS_FILE" "$NET" serve >/dev/null 2>&1 &
PIDS+=($!)

for p in "$MLX_B" "$MLX_C"; do
  for _ in $(seq 1 50); do
    if nc -z 127.0.0.1 "$p" 2>/dev/null; then break; fi
    sleep 0.1
  done
done
for p in "$HTTP_B" "$HTTP_C"; do
  for _ in $(seq 1 80); do
    if curl -s "http://127.0.0.1:$p/swarm/status" 2>/dev/null | grep -q '"engine":"running"'; then break; fi
    sleep 0.1
  done
done


# 6. Auto route prefers TB (peer-b) over WIFI (peer-c) with HMAC-SHA256
AUTO_OUT=$("$NET" route-chat --keychain "$KC_PATH" --peers "$PEERS_FILE" --as peer-a --prompt "hello swarm" 2>&1 || true)
chk "auto route selects TB peer-b over WIFI peer-c" bash -c 'grep -q "\"peer\":\"peer-b\"" <<< "$1" && grep -q "\"link\":\"TB\"" <<< "$1" && grep -q "reply-from-peer-b-tb" <<< "$1"' _ "$AUTO_OUT"

# 7. Explicit --peer peer-c routes to peer-c over WIFI
EXPL_OUT=$("$NET" route-chat --keychain "$KC_PATH" --peers "$PEERS_FILE" --as peer-a --peer peer-c --prompt "hello c" 2>&1 || true)
chk "explicit --peer peer-c routes over WIFI" bash -c 'grep -q "\"peer\":\"peer-c\"" <<< "$1" && grep -q "\"link\":\"WIFI\"" <<< "$1" && grep -q "reply-from-peer-c-wifi" <<< "$1"' _ "$EXPL_OUT"

# 8. Unsigned POST /v1/chat rejected with 401
UNAUTH_CODE=$(curl -s -o /dev/null -w "%{http_code}" -X POST "http://127.0.0.1:$HTTP_B/v1/chat" -H "Content-Type: application/json" -d '{"prompt":"evil"}')
chk "unsigned POST /v1/chat rejected with 401" test "$UNAUTH_CODE" = "401"

# 9. Tampered HMAC POST /v1/chat rejected with 403
NOW_MS=$(python3 -c "import time; print(int(time.time()*1000))")
BADSIG_CODE=$(curl -s -o /dev/null -w "%{http_code}" -X POST "http://127.0.0.1:$HTTP_B/v1/chat" \
  -H "Content-Type: application/json" \
  -H "X-SwarmHUD-From: peer-a" \
  -H "X-SwarmHUD-Ts: $NOW_MS" \
  -H "X-SwarmHUD-Sig: 0000000000000000000000000000000000000000000000000000000000000000" \
  -d '{"prompt":"tampered"}')
chk "tampered HMAC POST /v1/chat rejected with 403" test "$BADSIG_CODE" = "403"

# 10. Pass 20: "default_model" from mlx_lm.server is replaced by the serving node's model, and multi-line
#     replies keep their \n line breaks across HMAC-SHA256 route-chat -> POST /v1/chat -> route-chat stdout.
P20_OUT=$("$NET" route-chat --keychain "$KC_PATH" --peers "$PEERS_FILE" --as peer-a --peer peer-b --prompt "p20 multiline" 2>&1 || true)
chk "p20 default_model replaced by serving node model (not default_model)" python3 -c 'import json,sys; d=json.loads(sys.argv[1]); m=d.get("model",""); sys.exit(0 if d.get("peer")=="peer-b" and m and m.lower()!="default_model" and "Qwen3.5-4B-MLX-4bit" in m else 1)' "$P20_OUT"
chk "p20 multi-line remote reply stays one JSON stdout line with escaped newlines" python3 -c 'import sys; s=sys.argv[1]; bs=chr(92)+"n"; sys.exit(0 if len([l for l in s.splitlines() if l.strip()])==1 and ("options:"+bs+bs+"1. First item"+bs+"2. Second item") in s else 1)' "$P20_OUT"
chk "p20 route-chat JSON decodes to the exact multi-line reply (6 newlines)" python3 -c 'import json,sys; d=json.loads(sys.argv[1]); r=d["reply"]; sys.exit(0 if r=="Here are the options:\n\n1. First item\n2. Second item\n\n#### Linux\nDone" and r.count("\n")==6 else 1)' "$P20_OUT"

# 11. Pass 21: signed /swarm/status includes GPU/load telemetry + active_flow after routed chat,
#     and swarmhud-s10-net fleet-telemetry returns verified JSON for Multi-View GPU HUD.
ST_B=$(curl -s "http://127.0.0.1:$HTTP_B/swarm/status")
chk "p21 signed /swarm/status carries gpu_util_pct, active_requests, tok_per_s and active_flow" python3 -c 'import json,sys; d=json.loads(sys.argv[1]); n=d["swarm_status"]["node"]; fl=n.get("active_flow"); sys.exit(0 if "gpu_util_pct" in n and "active_requests" in n and isinstance(fl,dict) and fl.get("from")=="peer-a" and fl.get("to")=="peer-b" and fl.get("link")=="TB" else 1)' "$ST_B"
FT_OUT=$("$NET" fleet-telemetry --keychain "$KC_PATH" --peers "$PEERS_FILE" --as peer-a 2>&1 || true)
chk "p21 fleet-telemetry returns verified JSON for peer-b and peer-c" python3 -c 'import json,sys; d=json.loads(sys.argv[1]); by={n["host"]:n for n in d.get("nodes",[])}; sys.exit(0 if d.get("self")=="peer-a" and by.get("peer-b",{}).get("verified") is True and by.get("peer-c",{}).get("verified") is True and "gpu_util_pct" in by["peer-b"] else 1)' "$FT_OUT"

exec 3>&- || true
echo "P18_E2E_CHECKS=$PASS/$((PASS + FAIL))"
[ "$FAIL" -eq 0 ]
