#!/bin/bash
# S10 Pass 8c full chain (9:50 AM S9 -> Upgrade -> Provision x3 steps -> Install engine (AirClient, real offline) -> Enable RM -> real-engine heal -> undo engine/provisioning/RM/S10). Derived from the Pass 5 end-to-end walkthrough (provisioning + real engine; derived from tools/s10_e2e_test.sh) on 3 fixture Macs (AlphaPro, AirHub, AirClient) mirroring the 9:50 AM S9 state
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
FX=$ROOT/tmp/p8cfc/tmp/s8fleet_fx
rm -rf "$ROOT/tmp/p8cfc"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/tamper" "$FX/fw" "$FX/prov"
fail=0; n=0; hangs=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
frozen_now() { for f in $FROZEN; do shasum -a 256 "$f" | cut -d' ' -f1; done | tr '\n' ' ' | sed 's/ $//'; }
kview() { { security list-keychains -d user; security default-keychain -d user; } | shasum | cut -c1-16; }
ok $([ "$(frozen_now)" = "$FROZEN_SHA" ] && echo 0 || echo 1) "frozen S9 files match their pins before the run"
eval "$(sed -n '/^echo "== shims"/,/^cnt() /p' tools/s8_fleet_fixture_test.sh)"
sed -i '' 's#case "$path" in /Users/Shared/GrokProjects/swarmhud/tools/fleet/\*) ;;#case "$path" in /Users/Shared/GrokProjects/swarmhud/tools/fleet/*) ;; /Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/*) cp -c "/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/$(basename "$path")" "$dst"; echo "scp-shim: bundle $(basename "$path")" >> "$log"; exit 0;;#' "$FX/shims/scp"
sed -i '' 's#-q) shift;;#-q|-B) shift;;#' "$FX/shims/scp"
grep -q 'runtimes/s10-engine-bundle' "$FX/shims/scp" || { echo "FAIL scp shim patch"; exit 1; }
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
# Pass 16: installed nodes run swarmhud-s10-net from inside SwarmHUDNode.app (bin/swarmhud-s10-net is a symlink to it).
# Signing the bundle gives that executable a different CDHash from the bare payload binary, and Keychain item access
# lists trust only the creating binary's CDHash. So every Keychain probe below (kc-make holder, key-status, wrap-status,
# seal, kc-read) runs an identically built and signed probe copy of SwarmHUDNode.app; the bare binary got -25293.
PROBE_APP=$PXD/SwarmHUDNode.app
mkdir -p "$PROBE_APP/Contents/MacOS"
cp -p "$PXD/swarmhud-s10/bin/swarmhud-s10-net" "$PROBE_APP/Contents/MacOS/swarmhud-s10-net"
cat > "$PROBE_APP/Contents/Info.plist" <<'APPPL'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.davidrush.swarmhud.s10.node</string>
  <key>CFBundleName</key>
  <string>SwarmHUDNode</string>
  <key>CFBundleExecutable</key>
  <string>swarmhud-s10-net</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>1.0</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSUIElement</key>
  <true/>
  <key>LSBackgroundOnly</key>
  <true/>
  <key>NSLocalNetworkUsageDescription</key>
  <string>SwarmHUD uses the local network to exchange signed heartbeats and status with your enrolled Macs.</string>
</dict>
</plist>
APPPL
chmod 644 "$PROBE_APP/Contents/Info.plist"
/usr/bin/codesign --force --sign - --identifier com.davidrush.swarmhud.s10.node "$PROBE_APP" >/dev/null 2>&1
N10=$PROBE_APP/Contents/MacOS/swarmhud-s10-net
echo "== 3 Mac keychains with 0 swarm key items (post-S9 keys=pending), made the S8/S9 way (TempKeychain::create)"
SW=$(( (RANDOM * 32768 + RANDOM) % 2000000000 + 1 ))
mkdir -p "$FX/prov/AlphaPro" "$FX/prov/AirHub" "$FX/prov/AirClient"
exec 5> >(exec "$N10" kc-make "$FX/prov/AlphaPro" > "$FX/prov/AlphaPro.kc.out" 2>&1)
exec 6> >(exec "$N10" kc-make "$FX/prov/AirHub" > "$FX/prov/AirHub.kc.out" 2>&1)
exec 7> >(exec "$N10" kc-make "$FX/prov/AirClient" > "$FX/prov/AirClient.kc.out" 2>&1)
exec 8>/dev/null
for m in AlphaPro AirHub AirClient; do for i in $(seq 1 100); do [ -s "$FX/prov/$m.kc.out" ] && break; sleep 0.1; done; eval "KC_$m=\$(head -1 \"$FX/prov/$m.kc.out\")"; done
ks() { SWARMHUD_S10_KEYCHAIN=$1 SWARMHUD_S10_SWARM=$SW TO 20 "$N10" key-status; }
ok $([ -f "$KC_AlphaPro" ] && [ -f "$KC_AirHub" ] && [ -f "$KC_AirClient" ] && ks "$KC_AlphaPro" | grep -q present=no && ks "$KC_AirHub" | grep -q present=no && ks "$KC_AirClient" | grep -q present=no && echo 0 || echo 1) "3 fixture Mac keychains, 0 swarm key items in each (the real post-S9 state)"
python3 -c 'import socket
s=[socket.socket() for _ in range(14)]
[x.bind(("127.0.0.1",0)) for x in s]
print(" ".join(str(x.getsockname()[1]) for x in s))' > "$FX/prov/ports"
read -r -a PT < "$FX/prov/ports"
EP=${PT[12]}; EPX=${PT[13]}; EWAIT=${EWAIT:-4000}
mkdir -p "$FX/prov/www"; printf '#!/bin/sh\ncd "%s" || exit 1\nPYTHONDONTWRITEBYTECODE=1 exec /usr/bin/python3 -B -m http.server %s --bind 127.0.0.1\n' "$FX/prov/www" "$EP" > "$FX/prov/engine.sh"; chmod +x "$FX/prov/engine.sh"
k=0
for m in AlphaPro AirHub AirClient; do
  b=$((4*k)); k=$((k+1))
  if [ $m = AirClient ]; then tb=-; else tb=127.0.0.1:${PT[b]}; fi
  eval "SELF_$m=$tb,127.0.0.1:${PT[b+1]},127.0.0.1:${PT[b+2]},127.0.0.1:${PT[b+3]}"
  eval "kc=\$KC_$m; sa=\$SELF_$m"
  if [ $m = AirClient ]; then e="SWARMHUD_S10_ENGINE_PORT=$EP SWARMHUD_S10_ENGINE_WAIT_MS=$EWAIT SWARMHUD_S10_LIVE_LOG=$FX/AirClient.live.log HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 HF_HUB_OFFLINE=1 PIP_NO_INDEX=1"; else e="SWARMHUD_S10_ENGINE_PORT=$EPX"; fi
  eval "ENVS_$m=\"SWARMHUD_S10_KEYCHAIN=$kc SWARMHUD_S10_SWARM=$SW SWARMHUD_S10_SELF_ADDRS=$sa $e\""
  eval "printf 'E=\"%s\"\n' \"\$ENVS_$m\"" > "$FX/prov/env-$m"
done
cat > "$FX/prov/ssh.sh" <<'SSH'
#!/bin/bash
# fixture SSH transport: ssh.sh david@<host>.local "<command>" runs <command> in that fixture home with that Mac's
# keychain; stdin and stdout are the pipe (nothing is written to a file)
d=$(cd "$(dirname "$0")/.." && pwd); h=$1; h=${h#*@}; h=${h%.local}
case $h in alphapro) m=AlphaPro;; airhub) m=AirHub;; airclient) m=AirClient;; *) exit 255;; esac
. "$d/prov/env-$m"
[ -f "$d/prov/env-$m.override" ] && . "$d/prov/env-$m.override"
cd "$d/home-$m" && exec env -i HOME="$d/home-$m" PATH=/usr/bin:/bin $E /bin/zsh -f -c "$2"
SSH
chmod +x "$FX/prov/ssh.sh"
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
runpv() { local h=$1 m=$2; ( cd "$h" && printf '%s\n' "$4" | eval "env -i HOME=\"$h\" USER=david LOGNAME=david TMPDIR=/tmp PATH=\"$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin\" FIXTURE_HOST=$m FLEET_SRC=\"$ROOT/tools/fleet\" TAMPER_SRC=\"$FX/tamper\" SHIM_LOG=\"$FX/shim.log\" SCP_TAMPER=0 SWARMHUD_FLEET_FIXTURE_FW=\"$SFWX\" FW_STATE=\"$FW_STATE\" FW_LOG=\"$FX/fw.log\" SUDO_LOG=\"$FX/sudo.log\" SWARMHUD_S10_SSH_CMD=\"${SSHX:-$FX/prov/ssh.sh}\" \$ENVS_$m /bin/zsh -f -c \"\$(cat \"$3\")\"" > "$5" 2>&1 ); }
echo "== Pass 5c: local-only P-256 sealed-key provisioning. STOP paths change nothing; SSH carries only plain files"
printf '#!/bin/bash\necho "ssh: connect to host $(echo "$1" | cut -d@ -f2) port 22: No route to host" >&2\nexit 255\n' > "$FX/prov/ssh-fail.sh"
printf '#!/bin/bash\ncase "$2" in *s10-sealed-key.bin.tmp*) echo "ssh: connect to host $(echo "$1" | cut -d@ -f2) port 22: Operation timed out" >&2; exit 255;; esac\nexec "$(dirname "$0")/ssh.sh" "$@"\n' > "$FX/prov/ssh-fail-put.sh"
chmod +x "$FX/prov/ssh-fail.sh" "$FX/prov/ssh-fail-put.sh"
sed -i '' 's|^cd "$d/home-$m" \&\& exec|printf "%s\\t%s\\n" "$m" "$2" >> "$d/prov/ssh-cmd.log"; cd "$d/home-$m" \&\& exec|' "$FX/prov/ssh.sh"
: > "$FX/prov/ssh-cmd.log"
mkdir -p "$FX/prov/Locked"
exec 9> >(exec "$N10" kc-make "$FX/prov/Locked" > "$FX/prov/Locked.kc.out" 2>&1)
for i in $(seq 1 100); do [ -s "$FX/prov/Locked.kc.out" ] && break; sleep 0.1; done; KCL=$(head -1 "$FX/prov/Locked.kc.out")
security lock-keychain "$KCL"; lrc=$?
ok $([ $lrc = 0 ] && [ -f "$KCL" ] && echo 0 || echo 1) "a 4th temporary keychain made and locked (security lock-keychain, rc $lrc) to stand in for a locked login keychain"
ws() { eval "hh=\$H_$1; kk=\$KC_$1"; HOME=$hh SWARMHUD_S10_KEYCHAIN=$kk SWARMHUD_S10_SWARM=$SW TO 20 "$N10" wrap-status; }
allsnap() { for x in $MACS; do eval "hh=\$H_$x; kk=\$KC_$x"; snap "$hh"; ls -A "$hh/.config/swarmhud" "$hh/.local/share"; ks "$kk"; ws $x; done | shasum | cut -c1-16; }
pv() { local m=$1; U=$(echo $m | tr a-z A-Z); eval "h=\$H_$m; FW_STATE=\$FWS_$m"; blk "Provision S10" $m "$FX/blocks/$m-provision.zsh"; runpv "$h" $m "$FX/blocks/$m-provision.zsh" "y" "$2"; }
S0=$(allsnap)
pv AlphaPro "$FX/stop-nopub.log"; rc=$?
ok $([ $rc != 0 ] && grep -q "STOP: airhub has no wrap public key yet" "$FX/stop-nopub.log" && [ "$(allsnap)" = "$S0" ] && echo 0 || echo 1) "AlphaPro before AirHub/AirClient prepared: plain STOP (rc $rc, missing s10-wrap.pub), nothing changed on any Mac"
SSHX=$FX/prov/ssh-fail.sh pv AlphaPro "$FX/stop-ssh.log"; rc=$?
ok $([ $rc != 0 ] && grep -q "STOP: SSH to airhub failed (not reachable or key refused): nothing changed" "$FX/stop-ssh.log" && grep -q "No route to host" "$FX/stop-ssh.log" && [ "$(allsnap)" = "$S0" ] && echo 0 || echo 1) "SSH failure (AirHub unreachable) during AlphaPro provisioning: plain STOP (rc $rc), nothing changed on any Mac"
SAVE=$ENVS_AlphaPro; ENVS_AlphaPro=$(echo "$ENVS_AlphaPro" | sed "s|SWARMHUD_S10_KEYCHAIN=[^ ]*|SWARMHUD_S10_KEYCHAIN=$KCL|")
pv AlphaPro "$FX/stop-locked.log"; rc=$?; ENVS_AlphaPro=$SAVE
ok $([ $rc != 0 ] && grep -q "STOP: this Mac's login keychain is locked, or this session cannot show a Keychain prompt (errSecInteractionNotAllowed)" "$FX/stop-locked.log" && grep -q "STOP: could not read this Mac's login keychain" "$FX/stop-locked.log" && [ "$(allsnap)" = "$S0" ] && echo 0 || echo 1) "locked login keychain on AlphaPro: plain STOP (rc $rc) before the typed phrase, no prompt, nothing changed"
echo "== Step 1: AirHub and AirClient Provision (prepare: P-256 wrap key in the local keychain, public key file); AirClient's Thunderbolt link is down"
for m in AirHub AirClient; do
  pv $m "$FX/$m.pv1.log"; rc=$?; eval "h=\$H_$m; kc=\$KC_$m"
  ok $([ $rc = 0 ] && grep -q "step 1 of 2 done on $m" "$FX/$m.pv1.log" && ws $m | grep -q 'wrap=yes pub=yes sealed=no' && [ "$(stat -f %Lp "$h/.config/swarmhud/s10-wrap.pub")" = 644 ] && [ "$(tr -d '\n' < "$h/.config/swarmhud/s10-wrap.pub" | wc -c | tr -d ' ')" = 130 ] && ks "$kc" | grep -q present=no && echo 0 || echo 1) "$m: Provision block (step 1) -> wrap key in its own keychain, s10-wrap.pub (mode 644, 65-byte P-256 point), no fleet key yet"
done
S1=$(allsnap)
pv AirHub "$FX/stop-early.log"; rc=$?
ok $([ $rc != 0 ] && grep -q "STOP: AlphaPro has not sealed the fleet key for AirHub yet" "$FX/stop-early.log" && [ "$(allsnap)" = "$S1" ] && echo 0 || echo 1) "AirHub's block pasted again before AlphaPro: plain STOP (rc $rc, no sealed blob), nothing changed"
SSHX=$FX/prov/ssh-fail-put.sh pv AlphaPro "$FX/stop-put.log"; rc=$?
ok $([ $rc != 0 ] && grep -q "STOP: sealing for airhub or the SSH copy to airhub failed" "$FX/stop-put.log" && grep -q "Operation timed out" "$FX/stop-put.log" && [ "$(allsnap)" = "$S1" ] && echo 0 || echo 1) "SSH drops while AlphaPro pushes AirHub's sealed key: plain STOP (rc $rc), rolled back, nothing changed on any Mac"
echo "== Step 2: AlphaPro Provision (fleet key in AlphaPro's keychain; sealed locally to each peer's public key; ciphertext + peer table pushed)"
pv AlphaPro "$FX/AlphaPro.pv.log"; rc=$?
ok $([ $rc = 0 ] && grep -q 'created=yes readback=ok' "$FX/AlphaPro.pv.log" && ks "$KC_AlphaPro" | grep -q 'present=yes valid=yes' && [ "$(stat -f %Lp "$H_AirHub/.config/swarmhud/s10-sealed-key.bin")" = 600 ] && [ "$(stat -f %Lp "$H_AirClient/.config/swarmhud/s10-sealed-key.bin")" = 600 ] && [ "$(head -c 4 "$H_AirHub/.config/swarmhud/s10-sealed-key.bin")" = S10K ] && echo 0 || echo 1) "AlphaPro: fleet key created (default ACL); sealed blobs on AirHub and AirClient (mode 600, S10K header)"
for m in AirHub AirClient; do eval "h=\$H_$m"; cp -p "$h/.config/swarmhud/s10-sealed-key.bin" "$FX/prov/$m.sealed.orig"; done
S2=$(allsnap)
python3 -c 'import sys; p=sys.argv[1]; b=bytearray(open(p,"rb").read()); b[len(b)//2]^=1; open(p,"wb").write(b)' "$H_AirClient/.config/swarmhud/s10-sealed-key.bin"
pv AirClient "$FX/stop-tamper.log"; rc=$?
ok $([ $rc != 0 ] && grep -q "does not open with this Mac's wrap key (tampered, corrupt, or sealed for another Mac): nothing changed" "$FX/stop-tamper.log" && ks "$KC_AirClient" | grep -q present=no && ws AirClient | grep -q 'wrap=yes pub=yes sealed=yes' && echo 0 || echo 1) "tampered sealed blob on AirClient: AES-GCM check fails -> plain STOP (rc $rc), nothing written to the keychain"
cp -p "$FX/prov/AirHub.sealed.orig" "$H_AirClient/.config/swarmhud/s10-sealed-key.bin"
pv AirClient "$FX/stop-wrongkey.log"; rc=$?
ok $([ $rc != 0 ] && grep -q "does not open with this Mac's wrap key" "$FX/stop-wrongkey.log" && ks "$KC_AirClient" | grep -q present=no && echo 0 || echo 1) "AirHub's blob on AirClient (wrong key pair): plain STOP (rc $rc), nothing written"
cp -p "$FX/prov/AirClient.sealed.orig" "$H_AirClient/.config/swarmhud/s10-sealed-key.bin"
SAVE=$ENVS_AirHub; ENVS_AirHub=$(echo "$ENVS_AirHub" | sed "s|SWARMHUD_S10_KEYCHAIN=[^ ]*|SWARMHUD_S10_KEYCHAIN=$KCL|")
pv AirHub "$FX/stop-locked2.log"; rc=$?; ENVS_AirHub=$SAVE
ok $([ $rc != 0 ] && grep -q "login keychain is locked" "$FX/stop-locked2.log" && [ "$(allsnap)" = "$S2" ] && echo 0 || echo 1) "locked local keychain on AirHub at step 3: plain STOP (rc $rc) before the phrase, nothing changed"
exec 9>&-
echo "== Step 3: AirHub and AirClient Provision again (finish: unseal locally, store the fleet key, delete blob + public key + wrap key)"
for m in AirHub AirClient; do
  pv $m "$FX/$m.pv.log"; rc=$?; eval "h=\$H_$m; kc=\$KC_$m"; pf=$h/.config/swarmhud/fleet-s10-peers.txt
  ok $([ $rc = 0 ] && grep -q 'UNSEAL stored=yes readback=ok sealed_deleted=yes pub_deleted=yes wrap_deleted=yes' "$FX/$m.pv.log" && ks "$kc" | grep -q 'present=yes valid=yes' && ws $m | grep -q 'wrap=no pub=no sealed=no' && [ ! -e "$h/.config/swarmhud/s10-self-peers.txt" ] && [ "$(stat -f %Lp "$pf")" = 600 ] && [ "$(wc -l < "$pf" | tr -d ' ')" = 3 ] && head -1 "$pf" | grep -q '^alphapro ' && echo 0 || echo 1) "$m: step 3 -> fleet key in its own keychain (default ACL), peer table (mode 600); sealed blob, wrap.pub and wrap key all gone"
done
for i in $(seq 1 100); do pgrep -f "kc-make $FX/prov/Locked" > /dev/null || break; sleep 0.1; done
ok $(grep -q "keychain_dir_left=false" "$FX/prov/Locked.kc.out" && [ ! -e "$KCL" ] && echo 0 || echo 1) "the locked temporary keychain is deleted"
PF=$H_AlphaPro/.config/swarmhud/fleet-s10-peers.txt
ok $(grep -q "^airclient - 127.0.0.1:[0-9]* 127.0.0.1:[0-9]* 127.0.0.1:[0-9]*$" "$PF" && cmp -s "$PF" "$H_AirHub/.config/swarmhud/fleet-s10-peers.txt" && cmp -s "$PF" "$H_AirClient/.config/swarmhud/fleet-s10-peers.txt" && [ "$(grep -c '^a[a-z]* 127.0.0.1' "$PF")" = 2 ] && echo 0 || echo 1) "TB down on AirClient: its row is '- ETH WIFI HTTP' (TB column empty, Ethernet then Wi-Fi kept in order), the same table on all 3"
NSSH=$(wc -l < "$FX/prov/ssh-cmd.log" | tr -d ' '); NBAD=$(grep -c 'swarmhud-s10-net\|security\|key-export\|unseal\|wrap-init' "$FX/prov/ssh-cmd.log")
ok $([ "$NSSH" -gt 0 ] && [ "$NBAD" = 0 ] && echo 0 || echo 1) "SSH wrapper log: $NSSH remote commands, $NBAD ran swarmhud-s10-net or security (0 Keychain operations over SSH; only cat/mv/rm of plain files)"
LEFT=$(find "$FX"/home-* \( -name 's10-sealed-key.bin*' -o -name 's10-wrap.pub' -o -name 's10-self-peers.txt' \) | wc -l | tr -d ' '); WL=0; for m in $MACS; do ws $m | grep -q 'wrap=no' || WL=$((WL+1)); done
ok $([ "$LEFT" = 0 ] && [ "$WL" = 0 ] && echo 0 || echo 1) "after provisioning: $LEFT sealed/pub/address files and $WL wrap key items left on the 3 Macs"
o=$(cd "$H_AlphaPro" && echo 04 | script -q /dev/null env HOME="$H_AlphaPro" SWARMHUD_S10_KEYCHAIN="$KC_AlphaPro" SWARMHUD_S10_SWARM=$SW "$N10" seal 2>&1)
ok $(echo "$o" | grep -q 'seal refuses to write to a terminal' && echo 0 || echo 1) "seal to a terminal is refused (no ciphertext or key shown)"
o=$(env HOME="$H_AlphaPro" "$N10" key-export 2>&1); rc=$?
ok $([ $rc = 2 ] && echo "$o" | grep -q usage && echo 0 || echo 1) "key-export is removed from swarmhud-s10-net (rc $rc, usage)"
rm -f "$FX"/prov/*.sealed.orig

for m in $MACS; do eval "kc=\$KC_$m"; TO 20 "$N10" kc-read "$kc" $SW > /dev/null 2>&1; rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); ok $([ $rc = 0 ] && echo 0 || echo 1) "$m: swarmhud-s10-net reads the provisioned item with no consent prompt (hard 20 s alarm, exit $rc)"; done
TO 6 /usr/bin/security find-generic-password -s org.swarmhud.swarm.$SW -a s10-remote -w "$KC_AirHub" > /dev/null 2>&1; rc=$?
ok $([ $rc = 142 ] && echo 0 || echo 1) "control: /usr/bin/security reading AirHub's item waits on a consent prompt and is killed by the hard timeout (exit $rc)"
echo "== Install S10 engine block on AirClient (real offline install: bundle over the scp path, PATH without uv/python3.13/brew, proxies closed)"
o=$(env -i PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" /bin/zsh -fc 'command -v uv; command -v python3.13; command -v python3.12; command -v brew; true')
ok $([ -z "$o" ] && echo 0 || echo 1) "fixture PATH has no uv, python3.13, python3.12 or brew"
FW_STATE=$FWS_AirClient; C=$H_AirClient
blk "Install S10 engine" AirClient "$FX/blocks/AirClient-eng.zsh"
T0E=$(date +%s); runpv "$C" AirClient "$FX/blocks/AirClient-eng.zsh" "y" "$FX/AirClient.eng.log"; rc=$?
echo "install_engine_seconds=$(( $(date +%s) - T0E )) rc=$rc"; tail -4 "$FX/AirClient.eng.log"
ok $([ $rc = 0 ] && grep -q 'all 12 verified' "$FX/AirClient.eng.log" && grep -qx "engine_cmd=$C/.local/share/swarmhud-s10-engine/run-engine.sh" "$C/.config/swarmhud/engine-s10.conf" && [ "$(grep -c 'scp-shim: bundle' "$FX/shim.log")" = 16 ] && echo 0 || echo 1) "AirClient: Install S10 engine block rc=$rc -> bundle manifest + 15 bundle files over scp ($(grep -c 'scp-shim: bundle' "$FX/shim.log") scp calls), all sha-verified, engine-s10.conf has engine_cmd set"
ok $(grep -q -- "--port $EP" "$C/.local/share/swarmhud-s10-engine/run-engine.sh" && echo 0 || echo 1) "run-engine.sh binds the fixture S3 port $EP"
echo "== the real installed S3 engine on AirClient (run-engine.sh -> mlx_lm.server on 127.0.0.1:$EP)"
T0S=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000')
"$C/.local/share/swarmhud-s10-engine/run-engine.sh" > /dev/null 2>&1 5>&- 6>&- 7>&- 8>&- &
for i in $(seq 1 1200); do P0=$(lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t 2>/dev/null | head -1); [ -n "$P0" ] && break; sleep 0.1; done
echo "engine_first_listen_ms=$(( $(perl -MTime::HiRes=time -e 'printf "%d", time*1000') - T0S ))"
ok $([ -n "$P0" ] && echo 0 || echo 1) "AirClient real engine pid $P0 listening on $EP before the walkthrough"
ok $(awk '/^do_upgrade\(\)/,/^do_enable\(\)/; /^do_install_engine\(\)/,/^do_undo_engine\(\)/; /^do_fleet_install\(\)/,/^do_fleet_undo\(\)/' "$ROOT/tools/fleet/swarmhud-fleet-s10.zsh" | grep -q "launchctl\|LaunchAgents" && echo 1 || echo 0) "S10 default upgrade/engine/fleet-install paths never call launchctl or touch LaunchAgents (opt-in autostart only)"
echo "== open SwarmHUD the normal way on all 3 (swarmhud in a terminal; SIGHUP at its default, as in a Ghostty tab)"
for m in $MACS; do
  eval "h=\$H_$m"
  ( exec 5>&- 6>&- 7>&- 8>&-; cd "$h" && exec env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp TERM=xterm-256color COLORTERM=truecolor PATH="$h/.local/bin:/usr/bin:/bin" $(eval echo "\$ENVS_$m") perl -e '$SIG{HUP}="DEFAULT"; exec @ARGV' script -q /dev/null swarmhud ) < <(exec 5>&- 6>&- 7>&- 8>&-; sleep 400) > "$FX/$m.hud.out" 2>&1 &
  eval "HUD_$m=\$!"
done
fleet() { local h=$1 typed=$2; shift 2; ( exec 5>&- 6>&- 7>&- 8>&-; cd "$h" && printf '%s\n' "$typed" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$h/.local/bin:/usr/bin:/bin" $ENVS_AlphaPro perl -e 'alarm shift; exec @ARGV' 20 swarmhud fleet "$@" ); }
A=$H_AlphaPro; C=$H_AirClient
for i in $(seq 1 50); do o=$(fleet "$A" "" status 2>&1); echo "$o" | grep -q "verified=3" && break; sleep 0.2; done
NS=0; PP=0
for m in $MACS; do
  eval "h=\$H_$m"
  sp=$(pgrep -f "^$h/.local/share/swarmhud-s10/bin/swarmhud-s10-net serve" | head -1)
  [ -n "$sp" ] && NS=$((NS+1)) && ps -o comm= -p "$(ps -o ppid= -p "$sp" | tr -d ' ')" | grep -q "swarmhud$" && PP=$((PP+1))
done
ok $([ $NS = 3 ] && [ $PP = 3 ] && echo 0 || echo 1) "each HUD started swarmhud-s10-net serve as its own child ($NS nodes, $PP with the HUD as parent)"
# Pass 16: AirClient now runs the real MLX engine, so its HUD can take a few seconds longer to paint its first frame
# than AlphaPro/AirHub. Wait (bounded, 30 s) for both PTY captures to be non-empty before the same -s check.
for i in $(seq 1 150); do [ -s "$FX/AlphaPro.hud.out" ] && [ -s "$FX/AirClient.hud.out" ] && break; sleep 0.2; done
ok $([ -s "$FX/AlphaPro.hud.out" ] && [ -s "$FX/AirClient.hud.out" ] && echo 0 || echo 1) "the HUDs are drawing in their terminals"
o=$(fleet "$A" "" status 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); echo "$o" > "$FX/st1.txt"
ok $(echo "$o" | grep -q "^airclient .*LIVE state=STEADY self_heal=ready health=HEALTHY mode=swarm" && echo "$o" | grep -q "^alphapro .*LIVE state=STEADY self_heal=n/a" && echo "$o" | grep -q "^airhub .*LIVE state=STEADY self_heal=n/a" && echo 0 || echo 1) "Option C: swarmhud fleet status LIVE lines say STEADY on all 3 (Owner self_heal=ready health=HEALTHY)"
ok $([ $rc = 0 ] && echo "$o" | grep -q "FLEET_STATUS nodes=3 verified=3 offline=0 bad_signature=0" && echo "$o" | grep -q "^alphapro .*Doctor" && echo "$o" | grep -q "^airhub .*Witness" && echo "$o" | grep -q "^airclient .*Owner" && [ "$(echo "$o" | grep -c ' read ')" = 3 ] && echo 0 || echo 1) "swarmhud fleet status (from AlphaPro): 3/3 signed statuses verified, Doctor/Witness/Owner, all remote_admin=read"
o=$(fleet "$A" "" fit 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); mj=$(echo "$o" | sed -n 's/^MATRIX_JSON //p')
ok $([ $rc = 0 ] && echo "$mj" | grep -q '"advisory_only":true' && echo "$mj" | grep -q '"memory_source":"estimate"' && echo "$mj" | grep -q '"speed_status":"not measured"' && echo "$o" | grep -q "ADVISORY ONLY" && echo "$mj" | grep -q alphapro && echo "$mj" | grep -q airhub && echo "$mj" | grep -q airclient && echo 0 || echo 1) "swarmhud fleet fit: 3-node matrix, \"estimate\" / \"not measured\" labels, advisory_only=true"
o=$(fleet "$A" "y" stop AirClient 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1))
ok $([ $rc = 5 ] && echo "$o" | grep -q "REFUSED by airclient: status=403" && fleet "$A" "" status | grep -q "^airclient .* running " && echo 0 || echo 1) "swarmhud fleet stop AirClient while read-only: refused (403), engine still running"
ok $(kill -0 $P0 2>/dev/null && [ "$(lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | head -1)" = "$P0" ] && echo 0 || echo 1) "after the refused stop the OS engine process $P0 is alive and still listening on $EP"
echo "== Enable Remote Management block on AirClient"
FW_STATE=$FWS_AirClient
blk "Enable S10 remote management" AirClient "$FX/blocks/AirClient-enable.zsh"
runb "$C" AirClient "$FX/blocks/AirClient-enable.zsh" "n"$'\n'"y" "$FX/AirClient.en.log"; rc=$?
sleep 1
ok $([ $rc = 0 ] && fleet "$A" "" status | grep -q "^airclient .* manage " && echo 0 || echo 1) "Enable block on AirClient -> the running node picks up remote_admin=manage (fleet status shows manage)"
o=$(fleet "$A" "y" stop AirClient 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); echo "$o" > "$FX/stop.txt"
ok $([ $rc = 0 ] && echo "$o" | grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200" && echo "$o" | grep -q "result: stopped" && fleet "$A" "" status | grep -q "^airclient .* stopped " && echo 0 || echo 1) "swarmhud fleet stop AirClient (typed phrase): signed receipt, engine stopped in its status"
ok $(grep -q "engine_pid=$P0 engine_port=$EP wiring=real_process" "$FX/stop.txt" && grep -q 'pid_exited=yes port_closed=yes' "$FX/stop.txt" && ! kill -0 $P0 2>/dev/null && [ -z "$(lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t)" ] && echo 0 || echo 1) "stop acted on the real process: receipt names pid $P0 / port $EP / wiring=real_process; OS: pid $P0 gone, port $EP closed"
o=$(fleet "$A" "y" start AirClient 2>&1); rc=$?; [ $rc = 142 ] && hangs=$((hangs+1)); echo "$o" > "$FX/start.txt"
ok $([ $rc = 0 ] && echo "$o" | grep -q "status=200" && echo "$o" | grep -q "result: started" && fleet "$A" "" status | grep -q "^airclient .* running " && echo 0 || echo 1) "swarmhud fleet start AirClient: signed receipt, engine running again"
P1=$(lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | head -1)
ok $([ -n "$P1" ] && [ "$P1" != "$P0" ] && kill -0 $P1 2>/dev/null && grep -q "engine_pid=$P1 engine_port=$EP wiring=real_process listening=yes" "$FX/start.txt" && echo 0 || echo 1) "start spawned a new real process: receipt names pid $P1; OS: pid $P1 alive and listening on $EP"
ok $(grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200 .* link=ethernet" "$FX/stop.txt" && grep -q "RECEIPT verified (HMAC-SHA256) from airclient: status=200 .* link=ethernet" "$FX/start.txt" && grep -q "^airclient .*verified" "$FX/st1.txt" && echo 0 || echo 1) "TB down on AirClient: status, stop and start reach it over the Ethernet fallback lane (signed receipts say link=ethernet)"
echo "ENGINE_PIDS before=$P0 after_stop=none after_start=$P1"
echo "== kill the Owner's real engine -> SOS -> PATCH -> restart via installed engine_cmd -> CLAIM -> AGREE -> HEALED"
sleep 2; NH0=$(grep -c 'LIVE HEALED' "$FX/AirClient.live.log" 2>/dev/null); NH0=${NH0:-0}
( for i in $(seq 1 60); do fleet "$A" "" status 2>/dev/null | grep "^airclient .*LIVE"; sleep 0.05; done > "$FX/heal_status.txt" ) & HSP=$!
TK=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000'); kill -9 $P1
PH=""; for i in $(seq 1 1200); do p=$(lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | head -1); [ -n "$p" ] && [ "$p" != "$P1" ] && [ "$(grep -c 'LIVE HEALED' "$FX/AirClient.live.log")" -gt "$NH0" ] && { PH=$p; break; }; sleep 0.1; done
echo "heal_ms=$(( $(perl -MTime::HiRes=time -e 'printf "%d", time*1000') - TK )) new_pid=$PH"
grep -E 'LIVE (FAULT|SOS|PATCH|CLAIM|HEALED|ROLLBACK)' "$FX/AirClient.live.log" | tail -8
ok $([ -n "$PH" ] && grep -q 'LIVE SOS' "$FX/AirClient.live.log" && grep -q 'LIVE PATCH from=alphapro' "$FX/AirClient.live.log" && grep -q "LIVE CLAIM .*engine_pid=$PH" "$FX/AirClient.live.log" && grep -q "LIVE HEALED engine_pid=$PH" "$FX/AirClient.live.log" && ps -o command= -p $PH | grep -q "swarmhud-s10-engine" && echo 0 || echo 1) "heal committed through SOS -> PATCH (Doctor alphapro) -> CLAIM -> AGREE -> HEALED; new real mlx_lm.server pid $PH from the installed engine_cmd listening on $EP"
o=$(fleet "$A" "" status 2>&1); echo "$o" > "$FX/st2.txt"
wait $HSP 2>/dev/null; echo "fleet status LIVE states seen during the heal: $(sed 's/.*LIVE state=\([^ ]*\).*/\1/' "$FX/heal_status.txt" | uniq | tr '\n' ' ')"
ok $(grep -q "LIVE state=PATCHING self_heal=ready\|LIVE state=FAULT self_heal=ready" "$FX/heal_status.txt" && echo 0 || echo 1) "Option C: swarmhud fleet status polled during the heal reported the transient FAULT/PATCHING state"
ok $(echo "$o" | grep -q "^airclient .*LIVE state=HEALED self_heal=ready health=HEALED" && echo 0 || echo 1) "Option C: after the heal swarmhud fleet status reports AirClient HEALED"
HPW=$(cat "$FX"/*.hud.out | grep -ac 'HOLD: NO\|SELF-HEAL\|PATCHING\|HEALED'); ok $([ "$HPW" = 0 ] && echo 0 || echo 1) "Option C: the 3 real HUDs in their PTYs drew 0 live-state words through steady, FAULT, PATCHING and HEALED ($HPW hits)"
ok $(echo "$o" | grep -q "FLEET_STATUS nodes=3 verified=3" && echo 0 || echo 1) "after the heal: swarmhud fleet status 3/3 signed and verified"
P1=$PH
ok $([ $hangs = 0 ] && echo 0 || echo 1) "0 hard-timeout kills: no Keychain consent prompt and no hang in any fleet call or node ($hangs)"
echo "== close the HUDs, undo everything"
for m in $MACS; do eval "kill \$HUD_$m" 2>/dev/null; done
sleep 3
[ -n "${P1:-}" ] && kill $P1 2>/dev/null; for i in $(seq 1 50); do [ -z "$(lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t)" ] && break; sleep 0.1; done
LEFT=$(( $(pgrep -f "$FX/home-" | wc -l) + $(pgrep -x swarmhud | wc -l) + $(lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | wc -l) ))
ok $([ "$LEFT" = 0 ] && echo 0 || echo 1) "terminals closed (SIGHUP to the HUDs): HUDs and their swarmhud-s10-net children all exited ($LEFT processes left)"
echo "== undo in reverse order: engine, provisioning, remote management, S10"
FW_STATE=$FWS_AirClient
blk "Undo S10 engine install" AirClient "$FX/blocks/AirClient-uneng.zsh"
runpv "$C" AirClient "$FX/blocks/AirClient-uneng.zsh" "y" "$FX/AirClient.uneng.log"; rc=$?
ok $([ $rc = 0 ] && [ ! -e "$C/.local/share/swarmhud-s10-engine" ] && [ ! -e "$C/.config/swarmhud/engine-s10.conf" ] && echo 0 || echo 1) "AirClient: Undo S10 engine install block -> engine folder and engine-s10.conf gone (none existed before)"
for m in $MACS; do
  U=$(echo $m | tr a-z A-Z); eval "h=\$H_$m; FW_STATE=\$FWS_$m; kc=\$KC_$m"
  blk "Undo S10 provisioning" $m "$FX/blocks/$m-unpv.zsh"
  runpv "$h" $m "$FX/blocks/$m-unpv.zsh" "y" "$FX/$m.unpv.log"; rc=$?
  ok $([ $rc = 0 ] && ks "$kc" | grep -q present=no && [ ! -e "$h/.config/swarmhud/fleet-s10-peers.txt" ] && [ ! -e "$h/.local/share/swarmhud-s10-provision" ] && echo 0 || echo 1) "$m: Undo S10 provisioning block -> key item deleted, peer table and record removed"
done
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
exec 5>&- 6>&- 7>&- 8>&-
for i in $(seq 1 100); do pgrep -f "kc-make $FX/prov" > /dev/null || break; sleep 0.1; done
TO 6 security find-generic-password -s org.swarmhud.swarm.$SW > /dev/null 2>&1; rc=$?
cat "$FX"/prov/*.kc.out; echo "kview_now=$(kview) kview_before=$KV0"; pgrep -fl "kc-make" || true
ok $(grep -q "keychain_dir_left=false" "$FX/prov/AlphaPro.kc.out" && grep -q "keychain_dir_left=false" "$FX/prov/AirHub.kc.out" && grep -q "keychain_dir_left=false" "$FX/prov/AirClient.kc.out" && [ "$(kview)" = "$KV0" ] && [ $rc != 0 ] && [ $rc != 142 ] && echo 0 || echo 1) "3 fixture keychains deleted; user keychain search list and default unchanged; no org.swarmhud.swarm.$SW item in the user keychains (exit $rc)"
rm -rf "$PXD"
ok $([ "$(frozen_now)" = "$FROZEN_SHA" ] && echo 0 || echo 1) "frozen S9 files match their pins after the run"
LEFTX=$(find "$FX"/home-* -name "*swarmhud-s10*" | wc -l | tr -d " ")
ok $([ "$LEFTX" = 0 ] && echo 0 || echo 1) "0 S10 paths left in the 3 homes ($LEFTX)"
rm -rf "$ROOT/tmp/p8cfc"
echo "S10_P8C_FULLCHAIN_CHECKS=$n FAILED=$fail HARD_TIMEOUT_KILLS=$hangs"
if [ $fail -eq 0 ]; then echo "S10_P8C_FULLCHAIN PASS"; else echo "S10_P8C_FULLCHAIN FAIL"; fi
exit $fail
