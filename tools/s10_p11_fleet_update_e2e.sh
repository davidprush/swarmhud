#!/bin/bash
# S10 Pass 11 Consolidated AlphaPro Fleet Update & Rollback E2E test:
# Extracts the EXACT Update, Undo-Update, and Install paste blocks from docs/S10_FLEET_PASTE_BLOCKS.md
# and runs them across 3 post-install fixture homes (AlphaPro, AirHub, AirClient: S10 installed, provisioned, engine + RM on AirClient).
# Verifies: TB4 peer refresh (AirClient 198.51.100.3), S9/Keychain/engine/confs untouched, firewall rules kept,
# 3/3 signed swarmhud fleet status, byte-exact fleet-undo-update, and forced-failure byte-exact rollback.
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
    "**Update SwarmHUD S10 fleet on AlphaPro**": "fleet-update.zsh",
    "**Undo SwarmHUD S10 fleet update on AlphaPro**": "fleet-undo-update.zsh",
    "**Install SwarmHUD S10 fleet on AlphaPro**": "fleet-install.zsh",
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
ok $? "extracted consolidated AlphaPro fleet-update, fleet-undo-update, and fleet-install blocks from $DOC"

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
  SWARMHUD_S10_ENGINE_SRC="$ROOT_BASE/runtimes/s10-engine-bundle" \
  SWARMHUD_S10_FREE_KB=20971520 \
  SWARMHUD_S10_AUTO_YES=1 \
  SWARMHUD_S10_LOG_SHARING="${SWARMHUD_S10_LOG_SHARING:-}" \
  SWARMHUD_S10_FORCE_UPDATE_FAIL="${SWARMHUD_S10_FORCE_UPDATE_FAIL:-}" \
  SWARMHUD_S10_FORCE_PEERS_FAIL="${SWARMHUD_S10_FORCE_PEERS_FAIL:-}" \
  AIRCLIENT_ADDRS="$AIRCLIENT_ADDRS" \
  /bin/zsh -f "$ROOT_BASE/tools/fleet/swarmhud-fleet-s10.zsh" "$sub" "$target" ${arg1:+"$arg1"}
FH
chmod 755 "$FX/fleet-helper"

run_alpha() {
  local blk="$1" inp="$2" log="$3" ac_addr="$4" force_fail="${5:-}"
  ( cd "$H_AlphaPro" && printf '%s\n' "$inp" | env -i HOME="$H_AlphaPro" USER=david LOGNAME=david TMPDIR=/tmp \
      PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" \
      ROOT="$ROOT" FX_BASE="$FX" ROOT_BASE="$ROOT" FLEET_SRC="$ROOT/tools/fleet" TAMPER_SRC="$FX/tamper" SHIM_LOG="$FX/shim.log" \
      FIXTURE_HOST=AlphaPro \
      SWARMHUD_FLEET_FIXTURE_FW="$SFWX" \
      FW_STATE="$FWS_AlphaPro" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
      SWARMHUD_S10_KEYCHAIN="$KC_AlphaPro" \
      SWARMHUD_S10_SELF_ADDRS="198.51.100.2:18450,-,192.0.2.2:18452,198.51.100.2:18453" \
      SWARMHUD_S10_SSH_CMD="$FX/ssh-file-shim" \
      SWARMHUD_S10_ENGINE_SRC="$ROOT/runtimes/s10-engine-bundle" SWARMHUD_S10_FREE_KB=20971520 \
      SWARMHUD_S10_FLEET_SSH_HELPER="$FX/fleet-helper" \
      SWARMHUD_S10_FORCE_UPDATE_FAIL="$force_fail" \
      AIRCLIENT_ADDRS="$ac_addr" \
      /bin/zsh -f "$blk" > "$log" 2>&1 )
}

AC_LAN="-,-,192.0.2.45:18452,192.0.2.45:18453"
AC_TB4="198.51.100.3:18450,-,192.0.2.45:18452,198.51.100.3:18453"
run_alpha "$FX/blocks/fleet-install.zsh" "$(printf 'y\ny\nn')" "$FX/pre-install.log" "$AC_LAN"
ok $? "pre-condition: fleet-install succeeded on 3 Macs (AirClient LAN-only, engine + RM enabled)"
ok $(grep -q '^airclient - - 192.0.2.45:18452 192.0.2.45:18453$' "$H_AlphaPro/.config/swarmhud/fleet-s10-peers.txt" && echo 0 || echo 1) "pre-condition: AirClient starts LAN-only in fleet-s10-peers.txt"

for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; kc=\$KC_$m; fws=\$FWS_$m"
  shasum -a 256 "$h/.config/swarmhud/node-s8.conf" "$h/.local/share/swarmhud-s8/bin/swarmhud-s8-net" > "$FX/$m.s9.pre"
  shasum -a 256 "$h/.local/share/swarmhud-s10/bin/swarmhud" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" "$h/.local/share/swarmhud-s10/SHA256SUMS" > "$FX/$m.bin.pre"
  cp "$h/.config/swarmhud/fleet-s10-peers.txt" "$FX/$m.peers.pre"
  cp "$fws" "$FX/$m.fw.pre"
  SWARMHUD_S10_KEYCHAIN="$kc" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" key-status > "$FX/$m.kc.pre" 2>&1
done
shasum -a 256 "$H_AirClient/.local/share/swarmhud-s10-engine/.install-manifest" "$H_AirClient/.config/swarmhud/engine-s10.conf" "$H_AirClient/.config/swarmhud/remote-admin-s10.conf" > "$FX/AirClient.eng.pre"

run_alpha "$FX/blocks/fleet-update.zsh" "y" "$FX/fleet-update.log" "$AC_TB4"
ok $? "consolidated AlphaPro fleet-update paste block exited 0 across all 3 Macs"
ok $(grep -q "firewall:     on;" "$FX/fleet-update.log" && ! grep -q "firewall:     off;" "$FX/fleet-update.log" && grep -q -- "--remove.*swarmhud-s10-net" "$FX/fw.log" && grep -q -- "--unblockapp.*swarmhud-s10-net" "$FX/fw.log" && echo 0 || echo 1) "Bug 2 regression: update-node detected firewall: on and refreshed S10 firewall rule on all 3 Macs"
ok $(grep -q "3/3 MACs match" "$FX/fleet-update.log" && echo 0 || echo 1) "Bug 1 regression: fleet-update re-provisioned fleet key under new CDHashes (3/3 key-mac match)"

for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; kc=\$KC_$m; fws=\$FWS_$m"
  ok $(grep -q '^airclient 198.51.100.3:18450 - 192.0.2.45:18452 198.51.100.3:18453$' "$h/.config/swarmhud/fleet-s10-peers.txt" && echo 0 || echo 1) "$m: fleet-s10-peers.txt refreshed with AirClient TB4 198.51.100.3 as primary lane + HTTP"
  ok $( (cd "$h/.local/share/swarmhud-s10" && shasum -a 256 -c -s SHA256SUMS) && /usr/bin/codesign --verify "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" 2>/dev/null && echo 0 || echo 1) "$m: updated binaries pass SHA256SUMS and codesign --verify"
  ok $(grep -qx "app $h/.local/share/swarmhud-s10/bin/swarmhud-s10-net allowed" "$fws" && grep -qx "app $h/.local/share/swarmhud-s8/bin/swarmhud-s8-net allowed" "$fws" && echo 0 || echo 1) "$m: S10 and S9 firewall rules both allowed after update"
  shasum -a 256 "$h/.config/swarmhud/node-s8.conf" "$h/.local/share/swarmhud-s8/bin/swarmhud-s8-net" > "$FX/$m.s9.post"
  ok $(cmp -s "$FX/$m.s9.pre" "$FX/$m.s9.post" && echo 0 || echo 1) "$m: S9 files completely untouched"
  SWARMHUD_S10_KEYCHAIN="$kc" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" key-status > "$FX/$m.kc.post" 2>&1
  ok $(grep -q "present=yes valid=yes" "$FX/$m.kc.post" && echo 0 || echo 1) "$m: Keychain swarm key valid after CDHash re-provision"
done
shasum -a 256 "$H_AirClient/.local/share/swarmhud-s10-engine/.install-manifest" "$H_AirClient/.config/swarmhud/engine-s10.conf" "$H_AirClient/.config/swarmhud/remote-admin-s10.conf" > "$FX/AirClient.eng.post"
ok $(cmp -s "$FX/AirClient.eng.pre" "$FX/AirClient.eng.post" && echo 0 || echo 1) "AirClient: MLX engine manifest, engine-s10.conf, and remote-admin-s10.conf untouched"

LP="$FX/loop-peers.txt"
cat > "$LP" <<'LPE'
alphapro 127.0.0.1:19450 - - 127.0.0.1:19453
airhub 127.0.0.1:19460 - - 127.0.0.1:19463
airclient 127.0.0.1:19470 - - 127.0.0.1:19473
LPE
for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; kc=\$KC_$m"
  HOME="$h" SWARMHUD_S10_KEYCHAIN="$kc" SWARMHUD_S10_PEERS="$LP" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" serve > "$FX/$m.serve.log" 2>&1 &
  PIDS+=($!)
done
sleep 0.8
HOME="$H_AlphaPro" SWARMHUD_S10_KEYCHAIN="$KC_AlphaPro" SWARMHUD_S10_PEERS="$LP" "$H_AlphaPro/.local/share/swarmhud-s10/bin/swarmhud" fleet status > "$FX/status.out" 2>&1
st_rc=$?
for p in ${PIDS[@]+"${PIDS[@]}"}; do kill -TERM "$p" 2>/dev/null || true; done
for p in ${PIDS[@]+"${PIDS[@]}"}; do wait "$p" 2>/dev/null || true; done
PIDS=()
ok $([ $st_rc -eq 0 ] && grep -q '^alphapro' "$FX/status.out" && grep -q '^airhub' "$FX/status.out" && grep -q '^airclient' "$FX/status.out" && ! grep -q 'OFFLINE\|BAD SIGNATURE' "$FX/status.out" && echo 0 || echo 1) "3/3 signed nodes verified via updated swarmhud fleet status"

run_alpha "$FX/blocks/fleet-undo-update.zsh" "y" "$FX/fleet-undo-update.log" "$AC_TB4"
ok $? "consolidated AlphaPro fleet-undo-update paste block exited 0"
for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m"
  shasum -a 256 "$h/.local/share/swarmhud-s10/bin/swarmhud" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" "$h/.local/share/swarmhud-s10/SHA256SUMS" > "$FX/$m.bin.undo"
  ok $(cmp -s "$FX/$m.bin.pre" "$FX/$m.bin.undo" && cmp -s "$FX/$m.peers.pre" "$h/.config/swarmhud/fleet-s10-peers.txt" && echo 0 || echo 1) "$m: fleet-undo-update restored binaries and fleet-s10-peers.txt byte-exact"
done

run_alpha "$FX/blocks/fleet-update.zsh" "y" "$FX/fleet-update-fail.log" "$AC_TB4" "AirClient"
fail_rc=$?
ok $([ $fail_rc -ne 0 ] && grep -q "rolled back byte-exact" "$FX/fleet-update-fail.log" && echo 0 || echo 1) "forced failure on AirClient exited non-zero and triggered fleet rollback"
for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m"
  shasum -a 256 "$h/.local/share/swarmhud-s10/bin/swarmhud" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" "$h/.local/share/swarmhud-s10/SHA256SUMS" > "$FX/$m.bin.rb"
  ok $(cmp -s "$FX/$m.bin.pre" "$FX/$m.bin.rb" && cmp -s "$FX/$m.peers.pre" "$h/.config/swarmhud/fleet-s10-peers.txt" && [ ! -d "$h/.local/share/swarmhud-s10/.prev-update" ] && echo 0 || echo 1) "$m: forced-failure rollback restored binaries + peers byte-exact and cleaned .prev-update"
done

[ $fail -eq 0 ] || { echo "--- pre-install.log ---"; tail -30 "$FX/pre-install.log" 2>/dev/null; echo "--- fleet-update.log ---"; tail -30 "$FX/fleet-update.log" 2>/dev/null; echo "--- status.out ---"; cat "$FX/status.out" 2>/dev/null; }
cleanup
trap - EXIT
KC1=$(security list-keychains -d user | shasum | cut -c1-16)
ok $([ "$KC0" = "$KC1" ] && echo 0 || echo 1) "user keychain search list unchanged"
echo "S10_P11_UPDATE_E2E_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P11_UPDATE_E2E PASS"; else echo "S10_P11_UPDATE_E2E FAIL"; fi
exit $fail
