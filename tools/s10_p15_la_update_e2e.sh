#!/bin/bash
# S10 Pass 15 LaunchAgent + fleet-update ordering E2E test (derived from the Pass 14 autostart fixture)
# S10 Pass 14 Optional GUI LaunchAgent Auto-Start E2E test (isolated fixture homes + mock launchctl + real plutil -lint).
# NEVER touches BotMachine real ~/Library/LaunchAgents.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S10_FLEET_PASTE_BLOCKS.md
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/fw" "$FX/kc" "$FX/tamper" "$FX/la"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16)
REAL_LA0=$(ls -la "$HOME/Library/LaunchAgents" 2>/dev/null | shasum -a 256 | cut -c1-16)
cleanup() {
  for kc in "$FX"/kc/*.keychain-db; do [ -f "$kc" ] && security delete-keychain "$kc" >/dev/null 2>&1 || true; done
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

# Mock launchctl tracking per-Mac loaded state inside $FX/la/<mac>.loaded (never calls real /bin/launchctl)
cat > "$FX/mock-launchctl" <<'MLC'
#!/bin/bash
set -u
sub="$1"; shift
mac="${FIXTURE_HOST:-unknown}"
st="$FX_BASE/la/$mac.loaded"
echo "launchctl[$mac]: $sub $*" >> "$FX_BASE/la/launchctl.log"
case "$sub" in
  bootstrap)
    dom="$1"; plist="$2"
    [ -f "$plist" ] || exit 2
    echo "loaded pid=4242 plist=$plist dom=$dom" > "$st"
    exit 0
    ;;
  bootout)
    rm -f "$st"
    exit 0
    ;;
  kickstart)
    [ -f "$st" ] || exit 3
    exit 0
    ;;
  print)
    [ -f "$st" ] || exit 113
    echo "gui/501/com.davidrush.swarmhud.node = {"
    echo "    state = running"
    echo "    pid = 4242"
    echo "}"
    exit 0
    ;;
  *) exit 0 ;;
esac
MLC
chmod 755 "$FX/mock-launchctl"

/usr/bin/python3 - "$DOC" "$FX/blocks" <<'PY'
import os, sys
raw = open(sys.argv[1]).read().split("\n")
out = sys.argv[2]
i = 0; found = {}; BT = chr(96) * 3
want = {
    "**Enable SwarmHUD S10 Auto-Start on AirClient**": "la-install.zsh",
    "**Check SwarmHUD S10 Auto-Start status on AirClient**": "la-status.zsh",
    "**Undo SwarmHUD S10 Auto-Start on AirClient**": "la-undo.zsh",
    "**Install SwarmHUD S10 fleet on AlphaPro**": "ap-install.zsh",
    "**Update SwarmHUD S10 fleet on AirClient**": "ac-update.zsh",
    "**Undo SwarmHUD S10 fleet update on AirClient**": "ac-undo-update.zsh",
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
assert len(found) == 6, f"missing blocks: {found}"
PY
ok $? "extracted consolidated Auto-Start Enable/Status/Undo paste blocks from $DOC"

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
  AirClient) addr="198.51.100.3:18450,-,192.0.2.45:18452,198.51.100.3:18453" ;;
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
  SWARMHUD_S10_LAUNCHCTL="$FX_BASE/mock-launchctl" \
  SWARMHUD_S10_FORCE_AUTOSTART_FAIL="${SWARMHUD_S10_FORCE_AUTOSTART_FAIL:-}" \
  SWARMHUD_S10_FORCE_UPDATE_FAIL="${SWARMHUD_S10_FORCE_UPDATE_FAIL:-}" \
  SWARMHUD_S10_ENGINE_SRC="$ROOT_BASE/runtimes/s10-engine-bundle" \
  SWARMHUD_S10_FREE_KB=20971520 \
  SWARMHUD_S10_AUTO_YES=1 \
  SWARMHUD_S10_LOG_SHARING="${SWARMHUD_S10_LOG_SHARING:-}" \
  /bin/zsh -f "$ROOT_BASE/tools/fleet/swarmhud-fleet-s10.zsh" "$sub" "$target" ${arg1:+"$arg1"}
FH
chmod 755 "$FX/fleet-helper"

run_from() {
  local mac="$1" blk="$2" inp="$3" log="$4" ffail="${5:-}"
  eval "local h=\$H_$mac fws=\$FWS_$mac kc=\$KC_$mac"
  ( cd "$h" && printf '%s\n' "$inp" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp \
      PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" \
      ROOT="$ROOT" FX_BASE="$FX" ROOT_BASE="$ROOT" FLEET_SRC="$ROOT/tools/fleet" TAMPER_SRC="$FX/tamper" SHIM_LOG="$FX/shim.log" \
      FIXTURE_HOST="$mac" \
      SWARMHUD_FLEET_FIXTURE_FW="$SFWX" \
      FW_STATE="$fws" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
      SWARMHUD_S10_KEYCHAIN="$kc" \
      SWARMHUD_S10_SELF_ADDRS="198.51.100.2:18450,-,192.0.2.105:18452,198.51.100.2:18453" \
      SWARMHUD_S10_SSH_CMD="$FX/ssh-file-shim" \
      SWARMHUD_S10_ENGINE_SRC="$ROOT/runtimes/s10-engine-bundle" SWARMHUD_S10_FREE_KB=20971520 \
      SWARMHUD_S10_FLEET_SSH_HELPER="$FX/fleet-helper" \
      SWARMHUD_S10_LAUNCHCTL="$FX/mock-launchctl" \
      SWARMHUD_S10_FORCE_AUTOSTART_FAIL="$ffail" \
      SWARMHUD_S10_FORCE_UPDATE_FAIL="${UPDFAIL:-}" \
      /bin/zsh -f "$blk" > "$log" 2>&1 )
}

# Pre-condition: full S10 install (verifies default install creates 0 LaunchAgents)
run_from AlphaPro "$FX/blocks/ap-install.zsh" "$(printf 'y\ny\ny')" "$FX/pre-install.log"
ok $? "pre-condition: fleet-install succeeded on 3 Macs"
la_default=0
for m in AlphaPro AirHub AirClient; do eval "h=\$H_$m"; [ -e "$h/Library/LaunchAgents/com.davidrush.swarmhud.node.plist" ] && la_default=1; done
ok $la_default "default fleet-install creates 0 LaunchAgents (strictly optional)"

# Capture pre-autostart fingerprints of S9, S10 binaries, Keychain, engine, confs
for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; kc=\$KC_$m"
  shasum -a 256 "$h/.config/swarmhud/node-s8.conf" "$h/.config/swarmhud/fleet-s10-peers.txt" > "$FX/$m.pre"
  SWARMHUD_S10_KEYCHAIN="$kc" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" key-status > "$FX/$m.kc.pre" 2>&1
done

# 1. Enable Auto-Start from AirClient
run_from AirClient "$FX/blocks/la-install.zsh" "y" "$FX/la-install.log"
ok $? "consolidated Enable Auto-Start block on AirClient exited 0"
for m in AlphaPro AirHub AirClient; do
  eval "h=\$H_$m; kc=\$KC_$m"
  pl="$h/Library/LaunchAgents/com.davidrush.swarmhud.node.plist"
  app="$h/.local/share/swarmhud-s10/SwarmHUDNode.app"
  appb="$app/Contents/MacOS/swarmhud-s10-net"
  appp="$app/Contents/Info.plist"
  cd1=$(/usr/bin/codesign -dv --verbose=4 "$appb" 2>&1 | sed -n 's/^CDHash=//p' | head -1)
  cd2=$(/usr/bin/codesign -dv --verbose=4 "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" 2>&1 | sed -n 's/^CDHash=//p' | head -1)
  ok $([ -f "$pl" ] && /usr/bin/plutil -lint "$pl" >/dev/null 2>&1 && grep -q "<string>Aqua</string>" "$pl" && grep -q "<string>com.davidrush.swarmhud.node</string>" "$pl" && grep -q "<string>$appb</string>" "$pl" && /usr/bin/plutil -lint "$appp" >/dev/null 2>&1 && grep -q "NSLocalNetworkUsageDescription" "$appp" && /usr/bin/codesign --verify --deep --strict "$app" >/dev/null 2>&1 && [ -n "$cd1" ] && [ "$cd1" = "$cd2" ] && echo 0 || echo 1) "$m: valid Aqua plist + signed SwarmHUDNode.app (NSLocalNetworkUsageDescription, strict verify, CDHash match)"
  shasum -a 256 "$h/.config/swarmhud/node-s8.conf" "$h/.config/swarmhud/fleet-s10-peers.txt" > "$FX/$m.post"
  SWARMHUD_S10_KEYCHAIN="$kc" "$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net" key-status > "$FX/$m.kc.post" 2>&1
  ok $(cmp -s "$FX/$m.pre" "$FX/$m.post" && cmp -s "$FX/$m.kc.pre" "$FX/$m.kc.post" && echo 0 || echo 1) "$m: S9, S10 binary, peer table, and Keychain item untouched"
done

# 2. Check status from AirClient + verify AlphaPro and AirHub can also drive fleet-autostart-status
run_from AirClient "$FX/blocks/la-status.zsh" "" "$FX/la-status.log"
ok $([ $? -eq 0 ] && [ "$(grep -c "plist=yes plutil=yes loaded=yes pid=4242" "$FX/la-status.log")" = 3 ] && echo 0 || echo 1) "Check Auto-Start status block reports 3/3 plist=yes plutil=yes loaded=yes"
for drv in AlphaPro AirHub; do
  eval "h=\$H_$drv"
  ( cd "$h" && env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" ROOT="$ROOT" FX_BASE="$FX" ROOT_BASE="$ROOT" FIXTURE_HOST="$drv" SWARMHUD_S10_FLEET_SSH_HELPER="$FX/fleet-helper" SWARMHUD_S10_LAUNCHCTL="$FX/mock-launchctl" /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet-s10.zsh" fleet-autostart-status "$drv" > "$FX/st-$drv.log" 2>&1 )
  ok $([ $? -eq 0 ] && [ "$(grep -c "loaded=yes" "$FX/st-$drv.log")" = 3 ] && echo 0 || echo 1) "driver $drv: fleet-autostart-status works from any Mac"
done

# 3. Idempotent re-run of Enable Auto-Start
run_from AirClient "$FX/blocks/la-install.zsh" "y" "$FX/la-reinstall.log"
ok $? "idempotent re-run of Enable Auto-Start exited 0"

# 4. Undo Auto-Start from AirClient
run_from AirClient "$FX/blocks/la-undo.zsh" "y" "$FX/la-undo.log"
ok $? "consolidated Undo Auto-Start block on AirClient exited 0"
la_left=0
for m in AlphaPro AirHub AirClient; do eval "h=\$H_$m"; [ -e "$h/Library/LaunchAgents/com.davidrush.swarmhud.node.plist" ] && la_left=1; [ -e "$FX/la/$m.loaded" ] && la_left=1; done
ok $la_left "Undo Auto-Start unloaded and removed plist + loaded state on all 3 Macs"

# 5. Forced failure on 3rd Mac (AirHub) rolls back the first 2 Macs (AirClient, AlphaPro) cleanly
run_from AirClient "$FX/blocks/la-install.zsh" "y" "$FX/la-fail.log" "AirHub"
frc=$?
la_rb=0
for m in AlphaPro AirHub AirClient; do eval "h=\$H_$m"; [ -e "$h/Library/LaunchAgents/com.davidrush.swarmhud.node.plist" ] && la_rb=1; [ -e "$FX/la/$m.loaded" ] && la_rb=1; done
ok $([ $frc -ne 0 ] && [ $la_rb -eq 0 ] && grep -q "rolled back all Macs" "$FX/la-fail.log" && echo 0 || echo 1) "forced failure on 3rd Mac rolled back all Macs cleanly (0 plists left)"


# ---------- S10 Pass 15: fleet-update / fleet-undo-update ordering with the LaunchAgent installed ----------
PL=Library/LaunchAgents/com.davidrush.swarmhud.node.plist
LALOG="$FX/la/launchctl.log"
loaded_all() { local c=0 m; for m in AlphaPro AirHub AirClient; do [ -e "$FX/la/$m.loaded" ] && c=$((c+1)); done; echo $c; }
plist_all() { local c=0 m; for m in AlphaPro AirHub AirClient; do eval "local h=\$H_$m"; [ -f "$h/$PL" ] && c=$((c+1)); done; echo $c; }
marks_left() { local c=0 m; for m in AlphaPro AirHub AirClient; do eval "local h=\$H_$m"; [ -e "$h/.local/share/swarmhud-s10/.prev-update-launchagent" ] && c=$((c+1)); done; echo $c; }
bins() { local m; for m in AlphaPro AirHub AirClient; do eval "local h=\$H_$m"; shasum -a 256 "$h/.local/share/swarmhud-s10/bin/swarmhud"; done; }
payload_bins() { local m; for m in AlphaPro AirHub AirClient; do tar -xzOf tools/fleet/swarmhud-s10-payload.tgz swarmhud-s10/bin/swarmhud | shasum -a 256 | sed "s|-|bin/swarmhud|"; done; }
order_ok() {  # $1 = log slice file: for every Mac, last bootout comes before the final bootstrap, and a bootstrap happens
  /usr/bin/python3 - "$1" <<'PYO'
import sys, re
lines = open(sys.argv[1]).read().splitlines()
bad = []
for mac in ["AlphaPro", "AirHub", "AirClient"]:
    ev = [l.split(": ",1)[1].split()[0] for l in lines if l.startswith(f"launchctl[{mac}]: ")]
    ev = [e for e in ev if e in ("bootout", "bootstrap")]
    if "bootstrap" not in ev or "bootout" not in ev: bad.append(f"{mac}: missing events {ev}"); continue
    if ev[-1] != "bootstrap": bad.append(f"{mac}: ends with {ev[-1]} {ev}"); continue
    if ev.index("bootout") > len(ev) - 1 - ev[::-1].index("bootstrap"): bad.append(f"{mac}: no bootout before final bootstrap {ev}")
    # nothing may bootstrap between the first bootout and the final bootstrap except... final must be the only bootstrap after first bootout
    first_out = ev.index("bootout")
    mid = [e for e in ev[first_out:-1] if e == "bootstrap"]
    if mid: bad.append(f"{mac}: bootstrap before the end {ev}")
print("ORDER", "ok" if not bad else "; ".join(bad), {m: [l.split(": ",1)[1].strip() for l in lines if l.startswith(f"launchctl[{m}]: ")] for m in ["AlphaPro"]})
sys.exit(1 if bad else 0)
PYO
}

run_from AirClient "$FX/blocks/la-install.zsh" "y" "$FX/p15-la-install.log"
ok $([ $? -eq 0 ] && [ "$(loaded_all)" = 3 ] && [ "$(plist_all)" = 3 ] && echo 0 || echo 1) "P15 setup: LaunchAgent installed and loaded on 3/3 Macs"
bins > "$FX/bins.pre"

: > "$LALOG.tmp"; cp "$LALOG" "$FX/la.before-update" 2>/dev/null || : > "$FX/la.before-update"
run_from AirClient "$FX/blocks/ac-update.zsh" "y" "$FX/p15-update.log"
urc=$?
tail -n +"$(( $(wc -l < "$FX/la.before-update") + 1 ))" "$LALOG" > "$FX/la.update.slice"
bins > "$FX/bins.post"
ok $([ $urc -eq 0 ] && grep -q "3/3 MACs match" "$FX/p15-update.log" && [ "$(cut -d" " -f1 "$FX/bins.post")" = "$(payload_bins | cut -d" " -f1)" ] && echo 0 || echo 1) "P15: consolidated fleet-update AirClient block exited 0, key re-provisioned 3/3, binaries replaced"
ok $(order_ok "$FX/la.update.slice" > "$FX/order-update.txt" 2>&1 && echo 0 || echo 1) "P15: fleet-update boots the LaunchAgent out before the swap and bootstraps it only at the end, after key re-provisioning ($(cat "$FX/order-update.txt" | cut -c1-200))"
ok $(grep -q "=== \[3/3\] Verify" "$FX/p15-update.log" && awk '/=== \[3\/3\] Verify/{v=1} /LaunchAgent restart after key re-provisioning/{print (v?"after":"before"); exit}' "$FX/p15-update.log" | grep -qx after && [ "$(grep -c 'AUTOSTART-RESUME .* loaded=yes' "$FX/p15-update.log")" = 3 ] && echo 0 || echo 1) "P15: LaunchAgent restart section runs after [3/3] key verification and reports loaded=yes on 3/3"
ok $([ "$(loaded_all)" = 3 ] && [ "$(plist_all)" = 3 ] && [ "$(marks_left)" = 0 ] && echo 0 || echo 1) "P15: after fleet-update, LaunchAgent loaded on 3/3, plists kept, resume markers cleaned"

: > "$FX/la.before-undo"; cp "$LALOG" "$FX/la.before-undo"
run_from AirClient "$FX/blocks/ac-undo-update.zsh" "y" "$FX/p15-undo.log"
drc=$?
tail -n +"$(( $(wc -l < "$FX/la.before-undo") + 1 ))" "$LALOG" > "$FX/la.undo.slice"
bins > "$FX/bins.undo"
ok $([ $drc -eq 0 ] && cmp -s "$FX/bins.pre" "$FX/bins.undo" && echo 0 || echo 1) "P15: consolidated fleet-undo-update AirClient block exited 0 and restored pre-update binaries"
ok $(order_ok "$FX/la.undo.slice" > "$FX/order-undo.txt" 2>&1 && [ "$(grep -c 'AUTOSTART-RESUME .* loaded=yes' "$FX/p15-undo.log")" = 3 ] && echo 0 || echo 1) "P15: fleet-undo-update boots the LaunchAgent out before restoring and bootstraps it only after key re-provisioning"
ok $([ "$(loaded_all)" = 3 ] && [ "$(marks_left)" = 0 ] && echo 0 || echo 1) "P15: after fleet-undo-update, LaunchAgent loaded on 3/3, markers cleaned"

# Forced failure on the 3rd Mac during the binary step: rollback must bring the LaunchAgent back (old binary, old key)
cp "$LALOG" "$FX/la.before-fail"
UPDFAIL=AirHub run_from AirClient "$FX/blocks/ac-update.zsh" "y" "$FX/p15-update-fail.log"
frc2=$?
bins > "$FX/bins.fail"
ok $([ $frc2 -ne 0 ] && grep -q "rolled back" "$FX/p15-update-fail.log" && cmp -s "$FX/bins.pre" "$FX/bins.fail" && echo 0 || echo 1) "P15: forced update failure on AirHub rolled back binaries byte-exact on updated Macs"
ok $([ "$(loaded_all)" = 3 ] && [ "$(plist_all)" = 3 ] && [ "$(marks_left)" = 0 ] && echo 0 || echo 1) "P15: after the rolled-back update, LaunchAgent is loaded again on 3/3 (old binary + old key), markers cleaned"

run_from AirClient "$FX/blocks/la-undo.zsh" "y" "$FX/p15-la-undo.log"
ok $([ $? -eq 0 ] && [ "$(plist_all)" = 0 ] && [ "$(loaded_all)" = 0 ] && echo 0 || echo 1) "P15 cleanup: Undo Auto-Start removed plist + loaded state on 3/3"

[ $fail -eq 0 ] || { echo "--- update ---"; tail -40 "$FX/p15-update.log"; echo "--- undo ---"; tail -30 "$FX/p15-undo.log"; echo "--- fail ---"; tail -30 "$FX/p15-update-fail.log"; cat "$FX/order-update.txt" "$FX/order-undo.txt" 2>/dev/null; }
cleanup
trap - EXIT
KC1=$(security list-keychains -d user | shasum | cut -c1-16)
REAL_LA1=$(ls -la "$HOME/Library/LaunchAgents" 2>/dev/null | shasum -a 256 | cut -c1-16)
ok $([ "$KC0" = "$KC1" ] && [ "$REAL_LA0" = "$REAL_LA1" ] && echo 0 || echo 1) "hygiene: user keychain list and BotMachine real ~/Library/LaunchAgents unchanged"
echo "S10_P15_LA_UPDATE_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P15_LA_UPDATE PASS"; else echo "S10_P15_LA_UPDATE FAIL"; fi
exit $fail
