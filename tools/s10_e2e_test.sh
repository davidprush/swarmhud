#!/bin/bash
# S10 Pass 4 end-to-end walkthrough on 3 fixture Macs (AlphaPro, AirHub, AirClient) mirroring the 9:50 AM S9 state
# (frozen script 42d19d4c... + frozen payload 76c603cf..., b08c5cb7 Doctor / 7463f792 Witness / a3c1c12a Owner,
# firewall on, stealth off, S9 rule none -> allowed, no keychain items: S9 is keys=pending).
#   1. the swarm key item is created exactly as S8/S9 create theirs (TempKeychain::create + SecItemAdd, default access
#      list = only the creating binary, here swarmhud-s10-net; no -T, no ACL edit); control: /usr/bin/security reading
#      it hangs on a consent prompt and is killed by the hard timeout
#   2. S9 -> S10 with the DRAFT Upgrade blocks; 0 launchd items
#   3. SwarmHUD opened the normal way on all 3 (swarmhud from ~/.local/bin in a terminal; here a pty via script(1));
#      the HUD starts swarmhud-s10-net serve as its child
#   4. swarmhud fleet status / fit / refused stop; Enable Remote Management block on AirClient; stop + start with signed
#      receipts and engine state changes; every call under a hard timeout (perl alarm: a hang = exit 142 = FAIL)
#   5. HUDs closed (node children exit with them); Undo Remote Management + Undo S10 blocks; each home and firewall
#      state byte-exact to the 9:50 AM S9 state; user keychain list/default unchanged; key item and keychain deleted
# Output: PASS/FAIL lines, then S10_E2E PASS|FAIL.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S10_FLEET_PASTE_BLOCKS.md
FROZEN="tools/fleet/swarmhud-fleet.zsh tools/fleet/swarmhud-fleet-s8-ada72437.zsh tools/fleet/swarmhud-s8-payload.tgz docs/S9_FLEET_PASTE_BLOCKS.md"
FROZEN_SHA="42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983 ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930 76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3 17efcf92862d076f6da0a3d92e80432d536c6ae413a1195e84cbd3ba7fcec7b6"
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/tamper" "$FX/fw" "$FX/prov"
fail=0; n=0; hangs=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
frozen_now() { for f in $FROZEN; do shasum -a 256 "$f" | cut -d' ' -f1; done | tr '\n' ' ' | sed 's/ $//'; }
kview() { { security list-keychains -d user; security default-keychain -d user; } | shasum | cut -c1-16; }
ok $([ "$(frozen_now)" = "$FROZEN_SHA" ] && echo 0 || echo 1) "frozen S9 files match their pins before the run"
eval "$(sed -n '/^echo "== shims"/,/^cnt() /p' tools/s8_fleet_fixture_test.sh)"
TO() { perl -e 'alarm shift; exec @ARGV' "$@"; }
blk() { awk -v h="**$1 on $2**" '$0==h{f=1;next} f&&/^```zsh/{g=1;next} g&&/^```/{exit} g{print}' "$DOC" > "$3"; }
S9CONF=.config/swarmhud/node-s8.conf; S9MAN=.local/share/swarmhud-s8/.install-manifest
s9install() {
  ( cd "$1" && printf '\nINSTALL SWARMHUD S9 ON %s AS %s\nALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON %s\n' "$(echo $2 | tr a-z A-Z)" "$(echo $3 | tr a-z A-Z)" "$(echo $2 | tr a-z A-Z)" | env -i HOME="$1" USER=david LOGNAME=david TMPDIR=/tmp \
      PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST="$2" SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
      /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install9 "$2" "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/$2.s9.log" 2>&1 )
}
KV0=$(kview)
PXD=$(mktemp -d /tmp/s10px.XXXXXX); tar -xzf tools/fleet/swarmhud-s10-payload.tgz -C "$PXD"; N10=$PXD/swarmhud-s10/bin/swarmhud-s10-net
echo "== swarm key item, created the S8/S9 way"
SW=$(( (RANDOM * 32768 + RANDOM) % 2000000000 + 1 ))
mkfifo "$FX/prov/kcf"
"$N10" kc-hold "$FX/prov" $SW < "$FX/prov/kcf" > "$FX/prov/kc.out" 2>&1 & KH=$!
exec 8>"$FX/prov/kcf"
for i in $(seq 1 100); do [ -s "$FX/prov/kc.out" ] && break; sleep 0.1; done
KC=$(head -1 "$FX/prov/kc.out")
ok $([ -f "$KC" ] && TO 20 "$N10" kc-read "$KC" $SW | grep -q "KC-READ ok bytes=64" && echo 0 || echo 1) "key item created by swarmhud-s10-net with TempKeychain::create + SecItemAdd (default access list, no -T, no ACL edit), read back by the same binary"
TO 6 /usr/bin/security find-generic-password -s org.swarmhud.swarm.$SW -a s10-remote -w "$KC" > /dev/null 2>&1; rc=$?
ok $([ $rc = 142 ] && echo 0 || echo 1) "control: a different binary (/usr/bin/security) reading that item waits on a consent prompt and is killed by the hard timeout (exit $rc): the timeout catches prompts"
python3 -c 'import socket
s=[socket.socket() for _ in range(12)]
[x.bind(("127.0.0.1",0)) for x in s]
print(" ".join(str(x.getsockname()[1]) for x in s))' > "$FX/prov/ports"
awk '{ for (k = 0; k < 3; k++) printf "%s 127.0.0.1:%s 127.0.0.1:%s 127.0.0.1:%s 127.0.0.1:%s\n", (k == 0 ? "alphapro" : (k == 1 ? "airhub" : "airclient")), $(4*k+1), $(4*k+2), $(4*k+3), $(4*k+4) }' "$FX/prov/ports" > "$FX/prov/peers.txt"
ENVS="SWARMHUD_S10_PEERS=$FX/prov/peers.txt SWARMHUD_S10_KEYCHAIN=$KC SWARMHUD_S10_SWARM=$SW"
MACS="AlphaPro AirHub AirClient"
for m in $MACS; do
  U=$(echo $m | tr a-z A-Z)
  case $m in AlphaPro) D=Doctor; LID=b08c5cb7;; AirHub) D=Witness; LID=7463f792;; AirClient) D=Owner; LID=a3c1c12a;; esac
  echo "== $m: 9:50 AM S9 state, then the Upgrade block"
  h=$(mkfx $m); FW_STATE=$(fwstate $m 1 0 none "$h/$NB"); fwlogs
  s9install "$h" $m $D; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "node_id=$LID" "$h/$S9CONF" && grep -qx "roles=$D" "$h/$S9CONF" && grep -qx "stage s9" "$h/$S9MAN" && grep -qx "global=1" "$FW_STATE" && grep -qx "stealth=0" "$FW_STATE" && grep -qx "app $h/$NB allowed" "$FW_STATE" && grep -qx "fw $h/$NB none" "$h/$S9MAN" && [ -z "$(find "$h" -name '*.keychain*' -newer "$FX/prov/ports")" ] && echo 0 || echo 1) "$m: S9 from the frozen script + payload: node_id=$LID roles=$D, firewall on, stealth off, rule none -> allowed, no keychain item written (keys=pending)"
  cp "$FW_STATE" "$FX/$m.fw.s9"; snap "$h" > "$FX/$m.snap.s9"
  blk "Upgrade SwarmHUD S9 to S10" $m "$FX/blocks/$m-upgrade.zsh"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "y" "$FX/$m.up.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(readlink "$h/.local/bin/swarmhud")" = "$h/.local/share/swarmhud-s10/bin/swarmhud" ] && grep -qx "app $h/.local/share/swarmhud-s10/bin/swarmhud-s10-net allowed" "$FW_STATE" && grep -qx "roles=$D" "$h/$S9CONF" && echo 0 || echo 1) "$m: Upgrade block -> S10 (swarmhud -> S10, swarmhud-s10-net allowed, roles=$D kept)"
  ok $([ ! -e "$h/Library/LaunchAgents" ] && [ -z "$(find "$h" -name '*.plist' -path '*Launch*')" ] && echo 0 || echo 1) "$m: 0 launchd / LaunchAgent items after the upgrade"
  eval "FWS_$m=\$FW_STATE; H_$m=\$h"
done
ok $(grep -c 'launchctl\|LaunchAgents' tools/fleet/swarmhud-fleet-s10.zsh | grep -qx 0 && echo 0 || echo 1) "S10 script never mentions launchctl or LaunchAgents"
echo "== open SwarmHUD the normal way on all 3 (swarmhud in a terminal; SIGHUP at its default, as in a Ghostty tab)"
for m in $MACS; do
  eval "h=\$H_$m"
  ( exec 8>&-; cd "$h" && exec env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp TERM=xterm-256color COLORTERM=truecolor PATH="$h/.local/bin:/usr/bin:/bin" $ENVS perl -e '$SIG{HUP}="DEFAULT"; exec @ARGV' script -q /dev/null swarmhud ) < <(sleep 90) > "$FX/$m.hud.out" 2>&1 &
  eval "HUD_$m=\$!"
done
fleet() { local h=$1 typed=$2; shift 2; ( exec 8>&-; cd "$h" && printf '%s\n' "$typed" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$h/.local/bin:/usr/bin:/bin" $ENVS perl -e 'alarm shift; exec @ARGV' 20 swarmhud fleet "$@" ); }
A=$H_AlphaPro; C=$H_AirClient
for i in $(seq 1 50); do o=$(fleet "$A" "" status 2>&1); echo "$o" | grep -q "verified=3" && break; sleep 0.2; done
NS=0; PP=0
for m in $MACS; do
  eval "h=\$H_$m"
  sp=$(pgrep -f "^$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net serve" | head -1)
  [ -n "$sp" ] && NS=$((NS+1)) && ps -o comm= -p "$(ps -o ppid= -p "$sp" | tr -d ' ')" | grep -q "swarmhud$" && PP=$((PP+1))
done
ok $([ $NS = 3 ] && [ $PP = 3 ] && echo 0 || echo 1) "each HUD started swarmhud-s10-net serve as its own child ($NS nodes, $PP with the HUD as parent)"
ok $([ -s "$FX/AlphaPro.hud.out" ] && [ -s "$FX/AirClient.hud.out" ] && echo 0 || echo 1) "the HUDs are drawing in their terminals"
o=$(fleet "$A" "" status 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); echo "$o" > "$FX/st1.txt"
ok $([ $rc = 0 ] && echo "$o" | grep -q "FLEET_STATUS nodes=3 verified=3 offline=0 bad_signature=0" && echo "$o" | grep -q "^alphapro .*Doctor" && echo "$o" | grep -q "^airhub .*Witness" && echo "$o" | grep -q "^airclient .*Owner" && [ "$(echo "$o" | grep -c ' read ')" = 3 ] && echo 0 || echo 1) "swarmhud fleet status (from AlphaPro): 3/3 signed statuses verified, Doctor/Witness/Owner, all remote_admin=read"
o=$(fleet "$A" "" fit 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); mj=$(echo "$o" | sed -n 's/^MATRIX_JSON //p')
ok $([ $rc = 0 ] && echo "$mj" | grep -q '"advisory_only":true' && echo "$mj" | grep -q '"memory_source":"estimate"' && echo "$mj" | grep -q '"speed_status":"not measured"' && echo "$o" | grep -q "ADVISORY ONLY" && echo "$mj" | grep -q alphapro && echo "$mj" | grep -q airhub && echo "$mj" | grep -q airclient && echo 0 || echo 1) "swarmhud fleet fit: 3-node matrix, \"estimate\" / \"not measured\" labels, advisory_only=true"
o=$(fleet "$A" "y" stop AirClient 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1))
ok $([ $rc = 5 ] && echo "$o" | grep -q "REFUSED by airclient: status=403" && fleet "$A" "" status | grep -q "^airclient .* running " && echo 0 || echo 1) "swarmhud fleet stop AirClient while read-only: refused (403), engine still running"
echo "== Enable Remote Management block on AirClient"
FW_STATE=$FWS_AirClient
blk "Enable S10 remote management" AirClient "$FX/blocks/AirClient-enable.zsh"
runb "$C" AirClient "$FX/blocks/AirClient-enable.zsh" "n"$'\n'"y" "$FX/AirClient.en.log"; rc=$?
sleep 1
ok $([ $rc = 0 ] && fleet "$A" "" status | grep -q "^airclient .* manage " && echo 0 || echo 1) "Enable block on AirClient -> the running node picks up remote_admin=manage (fleet status shows manage)"
o=$(fleet "$A" "y" stop AirClient 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); echo "$o" > "$FX/stop.txt"
ok $([ $rc = 0 ] && echo "$o" | grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200" && echo "$o" | grep -q "result: stopped" && fleet "$A" "" status | grep -q "^airclient .* stopped " && echo 0 || echo 1) "swarmhud fleet stop AirClient (typed phrase): signed receipt, engine stopped in its status"
o=$(fleet "$A" "y" start AirClient 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1))
ok $([ $rc = 0 ] && echo "$o" | grep -q "status=200" && echo "$o" | grep -q "result: started" && fleet "$A" "" status | grep -q "^airclient .* running " && echo 0 || echo 1) "swarmhud fleet start AirClient: signed receipt, engine running again"
ok $([ $hangs = 0 ] && echo 0 || echo 1) "0 hard-timeout kills: no Keychain consent prompt and no hang in any fleet call or node ($hangs)"
echo "== close the HUDs, undo everything"
for m in $MACS; do eval "kill \$HUD_$m" 2>/dev/null; done
sleep 3
LEFT=$(( $(pgrep -f "$FX/home-" | wc -l) + $(pgrep -x swarmhud | wc -l) ))
ok $([ "$LEFT" = 0 ] && echo 0 || echo 1) "terminals closed (SIGHUP to the HUDs): HUDs and their swarmhud-s10-net children all exited ($LEFT processes left)"
blk "Undo S10 remote management" AirClient "$FX/blocks/AirClient-undo.zsh"
runb "$C" AirClient "$FX/blocks/AirClient-undo.zsh" "y" "$FX/AirClient.unrm.log"; rc=$?
ok $([ $rc = 0 ] && [ ! -e "$C/.config/swarmhud/remote-admin-s10.conf" ] && echo 0 || echo 1) "Undo Remote Management block on AirClient"
for m in $MACS; do
  U=$(echo $m | tr a-z A-Z); eval "h=\$H_$m; FW_STATE=\$FWS_$m"; fwlogs
  blk "Undo SwarmHUD S10" $m "$FX/blocks/$m-undo-s10.zsh"
  runb "$h" $m "$FX/blocks/$m-undo-s10.zsh" "y" "$FX/$m.un10.log"; rc=$?
  snap "$h" > "$FX/$m.snap.after"
  ok $([ $rc = 0 ] && cmp -s "$FX/$m.snap.s9" "$FX/$m.snap.after" && cmp -s "$FW_STATE" "$FX/$m.fw.s9" && echo 0 || echo 1) "$m: Undo S10 block -> home (S9 binaries, manifest, roles, node_id, symlink) and firewall state byte-exact to the 9:50 AM S9 state"
  [ $rc = 0 ] && ! cmp -s "$FX/$m.snap.s9" "$FX/$m.snap.after" && diff "$FX/$m.snap.s9" "$FX/$m.snap.after" | head -5
done
exec 8>&-; wait $KH
ok $(grep -q "KC-HOLD removed=true keychain_dir_left=false" "$FX/prov/kc.out" && [ "$(kview)" = "$KV0" ] && echo 0 || echo 1) "key item deleted, temporary keychain deleted, user keychain search list and default unchanged"
rm -rf "$PXD"
ok $([ "$(frozen_now)" = "$FROZEN_SHA" ] && echo 0 || echo 1) "frozen S9 files match their pins after the run"
rm -rf "$FX"
echo "S10_E2E_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_E2E PASS"; else echo "S10_E2E FAIL"; fi
exit $fail
