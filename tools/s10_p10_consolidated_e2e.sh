#!/bin/bash
# S10 Pass 10 Consolidated AlphaPro Fleet Install & Undo E2E test:
# Extracts the EXACT consolidated 'Install SwarmHUD S10 fleet on AlphaPro' and 'Undo SwarmHUD S10 fleet on AlphaPro'
# paste blocks from docs/S10_FLEET_PASTE_BLOCKS.md and runs them across 3 fixture homes (AlphaPro, AirHub, AirClient)
# mirroring the exact 9:50 AM S9 state + firewall.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S10_FLEET_PASTE_BLOCKS.md
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/fw" "$FX/kc" "$FX/tamper"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16)
cleanup() {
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
i = 0
found = {}
BT = chr(96) * 3
while i < len(raw):
    if raw[i].startswith(BT):
        j = i + 1
        while not raw[j].startswith(BT): j += 1
        k = i - 1
        while not raw[k].strip(): k -= 1
        head = raw[k].strip()
        if head == "**Install SwarmHUD S10 fleet on AlphaPro**":
            open(os.path.join(out, "fleet-install.zsh"), "w").write("\n".join(raw[i+1:j]) + "\n")
            found["install"] = True
        elif head == "**Undo SwarmHUD S10 fleet on AlphaPro**":
            open(os.path.join(out, "fleet-undo.zsh"), "w").write("\n".join(raw[i+1:j]) + "\n")
            found["undo"] = True
        i = j + 1
    else:
        i += 1
assert found.get("install") and found.get("undo"), f"missing consolidated blocks: {found}"
PY
ok $? "extracted consolidated AlphaPro fleet-install and fleet-undo blocks from $DOC"

for m in AlphaPro AirHub AirClient; do
  case $m in AlphaPro) D=Doctor;; AirHub) D=Witness;; AirClient) D=Owner;; esac
  h=$(mkfx $m)
  fws=$(fwstate $m 1 0 none "$h/$NB")
  kc="$FX/kc/$m.keychain-db"
  security create-keychain -p "fx-$m" "$kc" >/dev/null
  security unlock-keychain -p "fx-$m" "$kc" >/dev/null
  ( cd "$h" && printf '\nINSTALL SWARMHUD S9 ON %s AS %s\nALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON %s\n' "$(echo $m | tr a-z A-Z)" "$(echo $D | tr a-z A-Z)" "$(echo $m | tr a-z A-Z)" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp       PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST="$m" SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$fws" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log"       /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install9 "$m" "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/$m.s9.log" 2>&1 )
  eval "H_$m=$h; FWS_$m=$fws; KC_$m=$kc"
  cp "$fws" "$fws.s9"
  snap "$h" > "$FX/$m.s9.snap"
done
ok 0 "3 fixture homes initialized at exact 9:50 AM S9 state + firewall + 3 temp keychains"

cat > "$FX/ssh-file-shim" <<'SSHSHIM'
#!/bin/bash
host=""
cmd=""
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
case "$arg1" in
  *swarmhud-s10-payload.tgz) arg1="$ROOT_BASE/tools/fleet/swarmhud-s10-payload.tgz" ;;
  *s10-engine-bundle.sha256) arg1="$ROOT_BASE/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" ;;
esac
cd "$h"
exec env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp   PATH="$FX_BASE/shims:/usr/bin:/bin:/usr/sbin:/sbin"   ROOT="$ROOT_BASE" FX_BASE="$FX_BASE" ROOT_BASE="$ROOT_BASE"   FIXTURE_HOST="$target"   SWARMHUD_FLEET_FIXTURE_FW="$FX_BASE/shims/socketfilterfw"   FW_STATE="$fws" FW_LOG="$FX_BASE/fw.log" SUDO_LOG="$FX_BASE/sudo.log"   SWARMHUD_S10_KEYCHAIN="$kc"   SWARMHUD_S10_ENGINE_SRC="$ROOT_BASE/runtimes/s10-engine-bundle"   SWARMHUD_S10_FREE_KB=20971520   SWARMHUD_S10_AUTO_YES=1   SWARMHUD_S10_LOG_SHARING="${SWARMHUD_S10_LOG_SHARING:-}"   /bin/zsh -f "$ROOT_BASE/tools/fleet/swarmhud-fleet-s10.zsh" "$sub" "$target" ${arg1:+"$arg1"}
FH
chmod 755 "$FX/fleet-helper"

run_alpha_block() {
  local blk="$1" inp="$2" log="$3"
  ( cd "$H_AlphaPro" && printf '%s\n' "$inp" | env -i HOME="$H_AlphaPro" USER=david LOGNAME=david TMPDIR=/tmp       PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin"       ROOT="$ROOT" FX_BASE="$FX" ROOT_BASE="$ROOT" FLEET_SRC="$ROOT/tools/fleet" TAMPER_SRC="$FX/tamper" SHIM_LOG="$FX/shim.log"       FIXTURE_HOST=AlphaPro       SWARMHUD_FLEET_FIXTURE_FW="$SFWX"       FW_STATE="$FWS_AlphaPro" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log"       SWARMHUD_S10_KEYCHAIN="$KC_AlphaPro"       SWARMHUD_S10_SSH_CMD="$FX/ssh-file-shim"       SWARMHUD_S10_ENGINE_SRC="$ROOT/runtimes/s10-engine-bundle" SWARMHUD_S10_FREE_KB=20971520 SWARMHUD_S10_FLEET_SSH_HELPER="$FX/fleet-helper"       /bin/zsh -f "$blk" > "$log" 2>&1 )
}

run_alpha_block "$FX/blocks/fleet-install.zsh" "n" "$FX/decline.log"; rc=$?
ok $([ $rc -ne 0 ] && grep -q "declined: nothing changed" "$FX/decline.log" && [ "$(snap "$H_AlphaPro")" = "$(cat "$FX/AlphaPro.s9.snap")" ] && [ "$(snap "$H_AirHub")" = "$(cat "$FX/AirHub.s9.snap")" ] && [ "$(snap "$H_AirClient")" = "$(cat "$FX/AirClient.s9.snap")" ] && echo 0 || echo 1) "consolidated fleet-install declined (n) -> nothing changed on any Mac"

run_alpha_block "$FX/blocks/fleet-install.zsh" "$(printf 'y\ny\nn')" "$FX/install.log"; rc=$?
ok $([ $rc -eq 0 ] && grep -q "DONE: SwarmHUD S10 is installed and provisioned across AlphaPro, AirHub, and AirClient" "$FX/install.log" && echo 0 || echo 1) "ONE consolidated fleet-install block on AlphaPro succeeded (rc=$rc)"

for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; fws=\$FWS_$m; kc=\$KC_$m"
  ok $([ -f "$h/.local/share/swarmhud-s10/.install-manifest" ] && grep -qx complete "$h/.local/share/swarmhud-s10/.install-manifest" && grep -qx "app $h/.local/share/swarmhud-s10/bin/swarmhud-s10-net allowed" "$fws" && grep -qx "app $h/.local/share/swarmhud-s8/bin/swarmhud-s8-net allowed" "$fws" && echo 0 || echo 1) "$m: S10 installed, S10 firewall rule allowed, S9 firewall rule preserved"
  ok $([ -f "$h/.local/share/swarmhud-s10-provision/.manifest" ] && grep -qx "phase=done" "$h/.local/share/swarmhud-s10-provision/.manifest" && [ -f "$h/.config/swarmhud/fleet-s10-peers.txt" ] && [ ! -e "$h/.config/swarmhud/s10-sealed-key.bin" ] && SWARMHUD_S10_KEYCHAIN="$kc" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" key-status | grep -q "present=yes valid=yes" && echo 0 || echo 1) "$m: provisioned (key in keychain, peer table present, 0 sealed blobs left)"
done
for em in AlphaPro AirHub AirClient; do
  eval "eh=\$H_$em"
  ok $([ -f "$eh/.local/share/swarmhud-s10-engine/.install-manifest" ] && grep -qx complete "$eh/.local/share/swarmhud-s10-engine/.install-manifest" && grep -q "^engine_cmd=" "$eh/.config/swarmhud/engine-s10.conf" && echo 0 || echo 1) "$em: offline S10 MLX engine installed and engine_cmd set"
done
ok $(grep -qx "remote_admin=manage" "$H_AirClient/.config/swarmhud/remote-admin-s10.conf" && grep -qx "log_sharing=false" "$H_AirClient/.config/swarmhud/remote-admin-s10.conf" && [ ! -e "$H_AlphaPro/.config/swarmhud/remote-admin-s10.conf" ] && [ ! -e "$H_AirHub/.config/swarmhud/remote-admin-s10.conf" ] && echo 0 || echo 1) "AirClient: optional remote_admin=manage (log_sharing=false); AlphaPro & AirHub stay read"

run_alpha_block "$FX/blocks/fleet-undo.zsh" "y" "$FX/undo.log"; rc=$?
ok $([ $rc -eq 0 ] && grep -q "DONE: AlphaPro, AirHub, and AirClient are all back to SwarmHUD S9." "$FX/undo.log" && echo 0 || echo 1) "ONE consolidated fleet-undo block on AlphaPro succeeded (rc=$rc)"

for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; fws=\$FWS_$m"
  ok $([ "$(snap "$h")" = "$(cat "$FX/$m.s9.snap")" ] && cmp -s "$fws" "$fws.s9" && echo 0 || echo 1) "$m: byte-exact back to 9:50 AM S9 home and firewall state"
done

KC1=$(security list-keychains -d user | shasum | cut -c1-16)
ok $([ "$KC0" = "$KC1" ] && echo 0 || echo 1) "user keychain search list unchanged"

[ $fail -eq 0 ] || { echo "--- install.log ---"; cat "$FX/install.log" 2>/dev/null; echo "--- undo.log ---"; cat "$FX/undo.log" 2>/dev/null; }; echo "S10_P10_CONSOLIDATED_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P10_CONSOLIDATED PASS"; else echo "S10_P10_CONSOLIDATED FAIL"; fi
exit $fail
