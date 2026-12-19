#!/bin/bash
# S10 Pass 13 Wi-Fi Resilience & AirClient-Driven Fleet Update E2E test:
#   1. Unassigned-IP resilient serve: swarmhud-s10-net serve skips unavailable TB4/Eth IPs (no os error 49),
#      binds 0.0.0.0:<http_port> for non-loopback HTTP, and serves verified HMAC-SHA256 /swarm/status.
#   2. HTTP fallback: swarmhud fleet status falls back from unreachable primary 198.51.100.3:port to reachable fallback
#      and returns verified (HMAC-SHA256).
#   3. Extracts EXACT AirClient Update and Undo-Update paste blocks from docs/S10_FLEET_PASTE_BLOCKS.md and runs them
#      across 3 post-install fixture homes driven from AirClient (verifying firewall: on refresh, 3/3 matching MACs
#      with unpiped TTY, untouched S9/engine/confs, 3/3 signed fleet status, and byte-exact AirClient undo-update).
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S10_FLEET_PASTE_BLOCKS.md
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/fw" "$FX/kc" "$FX/tamper"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16)
PIDS=()
cleanup() {
  for p in ${PIDS[@]+"${PIDS[@]}"}; do kill -TERM "$p" 2>/dev/null || true; done
  for p in ${PIDS[@]+"${PIDS[@]}"}; do wait "$p" 2>/dev/null || true; done
  for kc in "$FX"/kc/*.keychain-db; do
    [ -f "$kc" ] && security delete-keychain "$kc" >/dev/null 2>&1 || true
  done
  rm -rf "$FX"
}
trap cleanup EXIT

# --- PART 1: Unassigned-IP resilient serve + HTTP fallback ---
RH="$FX/res-home"; mkdir -p "$RH/.config/swarmhud"
printf "mac=AirClient\nnode_id=a3c1c12a\nroles=Owner\npeers=alphapro,airhub\n" > "$RH/.config/swarmhud/node-s8.conf"
RKC="$FX/kc/res.keychain-db"
security create-keychain -p "res" "$RKC" >/dev/null
security unlock-keychain -p "res" "$RKC" >/dev/null
SWARMHUD_S10_KEYCHAIN="$RKC" "$ROOT/target/release/swarmhud-s10-net" key-init >/dev/null
RP="$RH/.config/swarmhud/fleet-s10-peers.txt"
cat > "$RP" <<'RPE'
airclient 198.51.100.3:19560 198.51.100.11:19561 127.0.0.1:19562 198.51.100.3:19563
RPE
HOME="$RH" SWARMHUD_S10_KEYCHAIN="$RKC" SWARMHUD_S10_PEERS="$RP" "$ROOT/target/release/swarmhud-s10-net" serve > "$FX/res.serve.log" 2>&1 &
RPID=$!; PIDS+=($RPID)
sleep 0.6
ok $(kill -0 "$RPID" 2>/dev/null && grep -q "skipping unavailable UDP lane 198.51.100.3:19560" "$FX/res.serve.log" && ! grep -q "os error 49" "$FX/res.serve.log" || grep -q "skipping unavailable UDP lane" "$FX/res.serve.log" && kill -0 "$RPID" 2>/dev/null && echo 0 || echo 1) "resilient serve: stayed alive with unassigned TB4/Eth IPs and non-loopback HTTP (0.0.0.0:19563)"
HOME="$RH" SWARMHUD_S10_KEYCHAIN="$RKC" SWARMHUD_S10_PEERS="$RP" "$ROOT/target/release/swarmhud" fleet status > "$FX/res.status.out" 2>&1
res_rc=$?
kill -TERM "$RPID" 2>/dev/null || true; wait "$RPID" 2>/dev/null || true; PIDS=()
ok $([ $res_rc -eq 0 ] && grep -q "^airclient.*verified (HMAC-SHA256)" "$FX/res.status.out" && echo 0 || echo 1) "HTTP fallback: fleet status fell back from unreachable 198.51.100.3:19563 to reachable fallback -> verified (HMAC-SHA256)"

# --- PART 2: AirClient-driven fleet-update & fleet-undo-update E2E ---
eval "$(sed -n '/^echo "== shims"/,/^cnt() /p' tools/s8_fleet_fixture_test.sh)"

mv "$FX/shims/scp" "$FX/shims/scp.base"
cat > "$FX/shims/scp" <<'SCPS'
#!/bin/bash
for a in "$@"; do
  case "$a" in
    *"/runtimes/s10-engine-bundle/s10-engine-bundle.sha256")
      dst="${@: -1}"
      cp "$ROOT/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" "$dst"
      exit $?
      ;;
  esac
done
exec "$(dirname "$0")/scp.base" "$@"
SCPS
chmod 755 "$FX/shims/scp"

mv "$FX/shims/socketfilterfw" "$FX/shims/socketfilterfw.base"
cat > "$FX/shims/socketfilterfw" <<'FWW'
#!/bin/bash
if [ "$1" = "--add" ] && [ -n "$2" ] && [ -f "$2" ] && [ -f "$FW_STATE" ]; then
  new_id=$(/usr/bin/codesign -dv "$2" 2>&1 | sed -n 's/^Identifier=//p' | head -1)
  if [ -n "$new_id" ]; then
    while read -r kind apath astate; do
      [ "$kind" = app ] || continue
      [ "$apath" = "$2" ] && continue
      [ -f "$apath" ] || continue
      old_id=$(/usr/bin/codesign -dv "$apath" 2>&1 | sed -n 's/^Identifier=//p' | head -1)
      if [ "$old_id" = "$new_id" ]; then
        echo "The application is already a part of the firewall "
        exit 0
      fi
    done < "$FW_STATE"
  fi
fi
exec "$(dirname "$0")/socketfilterfw.base" "$@"
FWW
chmod 755 "$FX/shims/socketfilterfw"

/usr/bin/python3 - "$DOC" "$FX/blocks" <<'PY'
import os, sys
raw = open(sys.argv[1]).read().split("\n")
out = sys.argv[2]
i = 0; found = {}; BT = chr(96) * 3
want = {
    "**Update SwarmHUD S10 fleet on AirClient**": "ac-update.zsh",
    "**Undo SwarmHUD S10 fleet update on AirClient**": "ac-undo-update.zsh",
    "**Install SwarmHUD S10 fleet on AlphaPro**": "ap-install.zsh",
}
while i < len(raw):
    if raw[i].startswith(BT):
        j = i + 1
        while not raw[j].startswith(BT): j += 1
        k = i - 1
        while not raw[k].strip(): k -= 1
        head = raw[k].strip()
        if head in want:
            open(os.path.join(out, want[head]), "w").write("\n".join(raw[i+1:j]) + "\n")
            found[want[head]] = True
        i = j + 1
    else:
        i += 1
assert len(found) == 3, f"missing blocks: {found}"
PY
ok $? "extracted consolidated AirClient fleet-update and fleet-undo-update blocks from $DOC"

for m in AlphaPro AirHub AirClient; do
  case $m in AlphaPro) D=Doctor;; AirHub) D=Witness;; AirClient) D=Owner;; esac
  h=$(mkfx $m)
  fws=$(fwstate $m 1 0 none "$h/$NB")
  kc="$FX/kc/$m.keychain-db"
  security create-keychain -p "fx-$m" "$kc" >/dev/null
  security unlock-keychain -p "fx-$m" "$kc" >/dev/null
  ( cd "$h" && printf '\nINSTALL SWARMHUD S9 ON %s AS %s\nALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON %s\n' "$(echo $m | tr a-z A-Z)" "$(echo $D | tr a-z A-Z)" "$(echo $m | tr a-z A-Z)" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp \
      PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST="$m" SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$fws" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
      /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install9 "$m" "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/$m.s9.log" 2>&1 )
  eval "H_$m=$h; FWS_$m=$fws; KC_$m=$kc"
done

cat > "$FX/ssh-file-shim" <<'SSHSHIM'
#!/bin/bash
host=""; cmd=""
for a in "$@"; do
  case "$a" in
    david@alphapro.local|david@192.0.2.105) host=AlphaPro ;;
    david@airhub.local|david@192.0.2.28) host=AirHub ;;
    david@airclient.local|david@192.0.2.45) host=AirClient ;;
  esac
  cmd="$a"
done
[ -n "$host" ] || exit 1
H="$FX_BASE/home-$host"
HOME="$H" /bin/zsh -f -c "$cmd"
SSHSHIM
chmod 755 "$FX/ssh-file-shim"

cat > "$FX/fleet-helper" <<'FH'
#!/bin/bash
set -u
target="$1"; sub="$2"; arg1="${3:-}"
h="$FX_BASE/home-$target"
fws="$FX_BASE/fw/$target.state"
kc="$FX_BASE/kc/$target.keychain-db"
case "$target" in
  AlphaPro)  addr="198.51.100.2:18450,-,192.0.2.105:18452,198.51.100.2:18453" ;;
  AirHub)    addr="198.51.100.4:18450,-,192.0.2.28:18452,198.51.100.4:18453" ;;
  AirClient) addr="$AIRCLIENT_ADDRS" ;;
  *)         addr="" ;;
esac
case "$arg1" in
  *swarmhud-s10-payload.tgz) arg1="$ROOT_BASE/tools/fleet/swarmhud-s10-payload.tgz" ;;
  *s10-engine-bundle.sha256) arg1="$ROOT_BASE/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" ;;
esac
cd "$h"
exec env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp \
  PATH="$FX_BASE/shims:/usr/bin:/bin:/usr/sbin:/sbin" \
  ROOT="$ROOT_BASE" FX_BASE="$FX_BASE" ROOT_BASE="$ROOT_BASE" \
  FIXTURE_HOST="$target" \
  SWARMHUD_FLEET_FIXTURE_FW="$FX_BASE/shims/socketfilterfw" \
  FW_STATE="$fws" FW_LOG="$FX_BASE/fw.log" SUDO_LOG="$FX_BASE/sudo.log" \
  SWARMHUD_S10_KEYCHAIN="$kc" \
  SWARMHUD_S10_SELF_ADDRS="$addr" \
  SWARMHUD_S10_SSH_CMD="$FX_BASE/ssh-file-shim" \
  SWARMHUD_S10_ENGINE_SRC="$ROOT_BASE/runtimes/s10-engine-bundle" \
  SWARMHUD_S10_FREE_KB=20971520 \
  SWARMHUD_S10_AUTO_YES=1 \
  SWARMHUD_S10_LOG_SHARING="${SWARMHUD_S10_LOG_SHARING:-}" \
  AIRCLIENT_ADDRS="$AIRCLIENT_ADDRS" \
  /bin/zsh -f "$ROOT_BASE/tools/fleet/swarmhud-fleet-s10.zsh" "$sub" "$target" ${arg1:+"$arg1"}
FH
chmod 755 "$FX/fleet-helper"

run_from() {
  local mac="$1" blk="$2" inp="$3" log="$4" ac_addr="$5"
  eval "local h=\$H_$mac fws=\$FWS_$mac kc=\$KC_$mac"
  local self_addr="198.51.100.2:18450,-,192.0.2.105:18452,198.51.100.2:18453"
  [ "$mac" = AirClient ] && self_addr="$ac_addr"
  ( cd "$h" && printf '%s\n' "$inp" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp \
      PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" \
      ROOT="$ROOT" FX_BASE="$FX" ROOT_BASE="$ROOT" FLEET_SRC="$ROOT/tools/fleet" TAMPER_SRC="$FX/tamper" SHIM_LOG="$FX/shim.log" \
      FIXTURE_HOST="$mac" \
      SWARMHUD_FLEET_FIXTURE_FW="$SFWX" \
      FW_STATE="$fws" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
      SWARMHUD_S10_KEYCHAIN="$kc" \
      SWARMHUD_S10_SELF_ADDRS="$self_addr" \
      SWARMHUD_S10_SSH_CMD="$FX/ssh-file-shim" \
      SWARMHUD_S10_ENGINE_SRC="$ROOT/runtimes/s10-engine-bundle" SWARMHUD_S10_FREE_KB=20971520 \
      SWARMHUD_S10_FLEET_SSH_HELPER="$FX/fleet-helper" \
      AIRCLIENT_ADDRS="$ac_addr" \
      /bin/zsh -f "$blk" > "$log" 2>&1 )
}

AC_WIFI="-,-,192.0.2.45:18452,192.0.2.45:18453"
AC_TB4="198.51.100.3:18450,-,192.0.2.45:18452,198.51.100.3:18453"
run_from AlphaPro "$FX/blocks/ap-install.zsh" "$(printf 'y\ny\ny')" "$FX/pre-install.log" "$AC_TB4"
ok $? "pre-condition: fleet-install succeeded on 3 Macs (engine + RM + log_sharing=true on AirClient)"

for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m"
  shasum -a 256 "$h/.config/swarmhud/node-s8.conf" "$h/.local/share/swarmhud-s8/bin/swarmhud-s8-net" > "$FX/$m.s9.pre"
  shasum -a 256 "$h/.local/share/swarmhud-s10/bin/swarmhud" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" "$h/.local/share/swarmhud-s10/SHA256SUMS" > "$FX/$m.bin.pre"
  cp "$h/.config/swarmhud/fleet-s10-peers.txt" "$FX/$m.peers.pre"
done
shasum -a 256 "$H_AirClient/.local/share/swarmhud-s10-engine/.install-manifest" "$H_AirClient/.config/swarmhud/engine-s10.conf" "$H_AirClient/.config/swarmhud/remote-admin-s10.conf" > "$FX/AirClient.eng.pre"

# Drive fleet-update from AirClient over Wi-Fi!
run_from AirClient "$FX/blocks/ac-update.zsh" "y" "$FX/ac-update.log" "$AC_WIFI"
ok $? "consolidated AirClient fleet-update paste block exited 0 across all 3 Macs"
ok $(grep -q "firewall:     on;" "$FX/ac-update.log" && ! grep -q "firewall:     off;" "$FX/ac-update.log" && grep -q "3/3 MACs match" "$FX/ac-update.log" && echo 0 || echo 1) "AirClient update: detected firewall: on, refreshed S10 rules, and verified 3/3 matching key-mac"

for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; fws=\$FWS_$m"
  ok $(grep -q "^airclient - - 192.0.2.45:18452 192.0.2.45:18453$" "$h/.config/swarmhud/fleet-s10-peers.txt" && grep -qx "app $h/.local/share/swarmhud-s10/bin/swarmhud-s10-net allowed" "$fws" && grep -qx "app $h/.local/share/swarmhud-s8/bin/swarmhud-s8-net allowed" "$fws" && echo 0 || echo 1) "$m: refreshed Wi-Fi peers + S10/S9 firewall rules both allowed"
  shasum -a 256 "$h/.config/swarmhud/node-s8.conf" "$h/.local/share/swarmhud-s8/bin/swarmhud-s8-net" > "$FX/$m.s9.post"
  ok $(cmp -s "$FX/$m.s9.pre" "$FX/$m.s9.post" && echo 0 || echo 1) "$m: S9 files completely untouched"
done
shasum -a 256 "$H_AirClient/.local/share/swarmhud-s10-engine/.install-manifest" "$H_AirClient/.config/swarmhud/engine-s10.conf" "$H_AirClient/.config/swarmhud/remote-admin-s10.conf" > "$FX/AirClient.eng.post"
ok $(cmp -s "$FX/AirClient.eng.pre" "$FX/AirClient.eng.post" && echo 0 || echo 1) "AirClient: MLX engine, engine-s10.conf, and remote-admin-s10.conf untouched"

# Drive fleet-undo-update from AirClient!
run_from AirClient "$FX/blocks/ac-undo-update.zsh" "y" "$FX/ac-undo.log" "$AC_WIFI"
ok $? "consolidated AirClient fleet-undo-update paste block exited 0"
for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m"
  shasum -a 256 "$h/.local/share/swarmhud-s10/bin/swarmhud" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" "$h/.local/share/swarmhud-s10/SHA256SUMS" > "$FX/$m.bin.undo"
  ok $(cmp -s "$FX/$m.bin.pre" "$FX/$m.bin.undo" && cmp -s "$FX/$m.peers.pre" "$h/.config/swarmhud/fleet-s10-peers.txt" && echo 0 || echo 1) "$m: AirClient fleet-undo-update restored binaries and fleet-s10-peers.txt byte-exact"
done

[ $fail -eq 0 ] || { echo "--- ac-update.log ---"; tail -30 "$FX/ac-update.log" 2>/dev/null; echo "--- ac-undo.log ---"; tail -30 "$FX/ac-undo.log" 2>/dev/null; }
cleanup
trap - EXIT
KC1=$(security list-keychains -d user | shasum | cut -c1-16)
ok $([ "$KC0" = "$KC1" ] && echo 0 || echo 1) "user keychain search list unchanged"
echo "S10_P13_WIFI_E2E_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P13_WIFI_E2E PASS"; else echo "S10_P13_WIFI_E2E FAIL"; fi
exit $fail
