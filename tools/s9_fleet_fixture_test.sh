#!/bin/bash
# S9: lint docs/S9_FLEET_PASTE_BLOCKS.md (6 blocks: AlphaPro, AirHub, AirClient; no BotMachine) and run each block
# against isolated fixture homes (same shims as tools/s8_fleet_fixture_test.sh: scp, scutil, id, sudo, socketfilterfw;
# nothing contacts any real Mac, the real sudo and the real firewall are never used). Checks the role chooser, typed
# phrases, host-keyed node id, role-change re-run, byte-exact undo of the role change and of the whole install.
# Output: one PASS/FAIL line per check, then S9_FLEET_FIXTURES PASS|FAIL.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S9_FLEET_PASTE_BLOCKS.md
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/tamper" "$FX/fw"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
# shared fixture helpers (shims, fwstate, mkfx, snap, runb) from the S8 fixture test, verbatim
eval "$(sed -n '/^echo "== shims"/,/^cnt() /p' tools/s8_fleet_fixture_test.sh)"

echo "== lint $DOC"
/usr/bin/python3 - "$DOC" "$FX/blocks" "$ROOT/tools/fleet" <<'PY'
import hashlib, os, re, sys
doc, out, fleet = sys.argv[1], sys.argv[2], sys.argv[3]
text = open(doc).read().split("\n")
sha = {f: hashlib.sha256(open(os.path.join(fleet, f), "rb").read()).hexdigest() for f in os.listdir(fleet)}
script = open(os.path.join(fleet, "swarmhud-fleet.zsh")).read()
bad = 0
def chk(ok, what):
    global bad
    print(("PASS " if ok else "FAIL ") + what)
    if not ok: bad += 1
blocks, i = [], 0
while i < len(text):
    if text[i].startswith("\x60\x60\x60"):
        j = i + 1
        while not text[j].startswith("\x60\x60\x60"): j += 1
        k = i - 1
        while not text[k].strip(): k -= 1
        blocks.append((text[k], text[i][3:], text[i+1:j], j)); i = j + 1
    else: i += 1
chk(len(blocks) == 12, "12 fenced blocks (Upgrade S8 to S9, Archived S8 Undo, Run S9, Undo S9 for AlphaPro, AirHub, AirClient): found %d" % len(blocks))
chk("BotMachine" not in "".join(h for h, _, _, _ in blocks) and not any("BotMachine" in "\n".join(b) for _, _, b, _ in blocks), "no BotMachine block (build, test and sim host only)")
seen = set()
for head, lang, body, end in blocks:
    m = re.fullmatch(r"\*\*(Run|Undo) S9 on (AlphaPro|AirHub|AirClient)\*\*", head)
    if re.fullmatch(r"\*\*(Upgrade S8 to S9|Archived S8 Undo) on (AlphaPro|AirHub|AirClient)\*\*", head):
        chk(True, "heading %s (checked in full by tools/s9_upgrade_fixture_test.sh)" % head); seen.add(("X", head)); continue
    chk(m is not None, "heading %s" % head)
    if not m: continue
    act, mac = m.groups(); seen.add((act, mac)); mode = "install9" if act == "Run" else "undo9"
    b = "\n".join(body); name = "%s S9 on %s" % (act, mac)
    want = ["swarmhud-fleet.zsh"] + (["swarmhud-s8-payload.tgz"] if mode == "install9" else [])
    pins = dict((p[1], p[0]) for p in re.findall(r'print -r -- "([0-9a-f]{64})  \$D/([^"]+)" \| shasum -a 256 -c -', b))
    chk(lang == "zsh" and body[:2] == ["( set -e -o pipefail", "cd ~"] and body[-1] == ")" and "\x21" not in b, "%s: zsh fence, subshell, no exclamation mark" % name)
    chk(("K=~/.ssh/David-%s-id_ed25519" % mac) in body and all(l.endswith("< /dev/null") and '-i "$K"' in l for l in body if l.startswith("scp ")), "%s: scp with the Mac's key and < /dev/null" % name)
    chk(sorted(pins) == sorted(want) and all(pins[f] == sha[f] for f in want), "%s: pins match tools/fleet (%s)" % (name, ", ".join(f + "=" + pins.get(f, "?")[:12] for f in want)))
    chk(sum(1 for l in body if l.startswith('/bin/zsh -f "$D/swarmhud-fleet.zsh" %s %s' % (mode, mac))) == 1, "%s: runs %s %s after the pins" % (name, mode, mac))
    after = "\n".join(text[end+1:end+5])
    if mode == "install9":
        chk(("INSTALL SWARMHUD S9 ON %s AS" % mac.upper()) in after and ("CHANGE SWARMHUD ROLES ON %s TO" % mac.upper()) in after, "%s: install and role-change phrases in the doc" % name)
    else:
        chk(("UNDO SWARMHUD ROLE CHANGE ON %s" % mac.upper()) in after and ("UNDO SWARMHUD S9 ON %s" % mac.upper()) in after, "%s: undo phrases in the doc" % name)
    open(os.path.join(out, "%s-%s.zsh" % (mac, mode)), "w").write(b + "\n")
chk(len(seen) == 12, "every S9 Mac has an Upgrade, an Archived S8 Undo, a Run and an Undo block")
chk('approve "INSTALL SWARMHUD S9 ON $UPPER AS ${(U)ROLES}"' in script and 'approve "CHANGE SWARMHUD ROLES ON $UPPER TO ${(U)ROLES}" "role change"' in script and 'approve "UNDO SWARMHUD ROLE CHANGE ON $UPPER" "role-change undo"' in script, "script: install, role-change and role-change-undo each have their own typed phrase")
chk('approve "INSTALL SWARMHUD S8 ON $UPPER"' in script and 'approve "UNDO SWARMHUD S8 ON $UPPER"' in script, "script: S8 phrases unchanged")
print("LINT_FAILED=%d" % bad)
sys.exit(1 if bad else 0)
PY
ok $? "lint: S9 format rules"

nid() { /usr/bin/python3 -c 'import hashlib,sys; print(hashlib.sha256(b"swarmhud-s9-node\x00" + sys.argv[1].lower().encode()).hexdigest()[:8])' "$1"; }
CONFP=.config/swarmhud/node-s8.conf
MANP=.local/share/swarmhud-s8/.install-manifest
for m in AlphaPro AirHub AirClient; do
  U=$(echo $m | tr a-z A-Z)
  case $m in AlphaPro) D=Doctor;; AirHub) D=Witness;; AirClient) D=Owner;; esac
  echo "== $m: S9 first install (firewall on, no rule), role change, undo role change, undo S9"
  h=$(mkfx $m); FW_STATE=$(fwstate $m 1 1 none "$h/$NB"); cp "$FW_STATE" "$FW_STATE.orig"; fwlogs
  S0=$(snap "$h")
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "Nurse" "$FX/$m.bad.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "not understood" "$FX/$m.bad.log" && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "$m: unknown role 'Nurse' refused, nothing changed"
  runb "$h" $m "$FX/blocks/$m-install9.zsh" ""$'\n'"INSTALL SWARMHUD S8 ON $U" "$FX/$m.wp.log"; rc=$?
  ok $([ $rc -ne 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m: S8 phrase does not approve an S9 install; nothing changed"
  runb "$h" $m "$FX/blocks/$m-install9.zsh" ""$'\n'"INSTALL SWARMHUD S9 ON $U AS $(echo $D | tr a-z A-Z)"$'\n'"ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U" "$FX/$m.i.log"; rc=$?
  C=$h/$CONFP
  ok $([ $rc -eq 0 ] && grep -qx "roles=$D" "$C" && grep -qx "node_id=$(nid $m)" "$C" && grep -qx "host=$(echo $m | tr A-Z a-z)" "$C" && grep -qx "stage s9" "$h/$MANP" && ! grep -q "^node=\|^role=" "$C" && echo 0 || echo 1) "$m: Enter keeps default roles=$D; node_id=$(nid $m) host-keyed; stage s9 in manifest; no legacy node=/role="
  ok $(grep -qx "peers=$(for p in alphapro airhub airclient; do [ $p = $(echo $m | tr A-Z a-z) ] || printf '%s,' $p; done | sed 's/,$//')" "$C" && echo 0 || echo 1) "$m: peers= lists the other two Macs"
  ok $(grep -qx "app $h/$NB allowed" "$FW_STATE" && echo 0 || echo 1) "$m: firewall step allowed the node binary (shim)"
  S1=$(snap "$h"); cp "$FW_STATE" "$FW_STATE.s1"; : > "$FX/sudo.log"
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "" "$FX/$m.same.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -q "already $D: nothing changed" "$FX/$m.same.log" && [ "$(snap "$h")" = "$S1" ] && echo 0 || echo 1) "$m: re-run with Enter keeps roles, nothing changed"
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "owner, doctor,witness"$'\n'"INSTALL SWARMHUD S9 ON $U AS OWNER,DOCTOR,WITNESS" "$FX/$m.rw.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "role change phrase did not match: nothing changed" "$FX/$m.rw.log" && [ "$(snap "$h")" = "$S1" ] && echo 0 || echo 1) "$m: role change needs its own phrase (install phrase refused), nothing changed"
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "owner, doctor,witness"$'\n'"CHANGE SWARMHUD ROLES ON $U TO OWNER,DOCTOR,WITNESS" "$FX/$m.r.log"; rc=$?
  sha=$(shasum -a 256 "$C" | cut -d' ' -f1)
  ok $([ $rc -eq 0 ] && grep -qx "roles=Owner,Doctor,Witness" "$C" && grep -qx "file $C $sha" "$h/$MANP" && cmp -s "$FW_STATE" "$FW_STATE.s1" && [ ! -s "$FX/sudo.log" ] && echo 0 || echo 1) "$m: role change to Owner,Doctor,Witness; manifest conf sha updated; firewall and sudo untouched"
  S2=$(snap "$h")
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "Witness"$'\n'"CHANGE SWARMHUD ROLES ON $U TO WITNESS" "$FX/$m.r2.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "roles=Witness" "$C" && echo 0 || echo 1) "$m: second role change to Witness"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD S9 ON $U" "$FX/$m.uw.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "role-change undo phrase did not match" "$FX/$m.uw.log" && grep -qx "roles=Witness" "$C" && echo 0 || echo 1) "$m: undo after a role change needs the role-change-undo phrase"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD ROLE CHANGE ON $U" "$FX/$m.u1.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S2" ] && echo 0 || echo 1) "$m: undo restores Owner,Doctor,Witness byte-exact (config, manifest, every file and mode)"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD ROLE CHANGE ON $U" "$FX/$m.u2.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S1" ] && cmp -s "$FW_STATE" "$FW_STATE.s1" && echo 0 || echo 1) "$m: second undo restores the first-install roles=$D byte-exact; firewall unchanged"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD S9 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U" "$FX/$m.u3.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m: S9 undo removes the install; home and firewall state byte-exact to before"
  echo "== $m: first install with a chosen multi-role set (firewall off)"
  rm -rf "$h"; h=$(mkfx $m); FW_STATE=$(fwstate $m-off 0 0 none "$h/$NB"); cp "$FW_STATE" "$FW_STATE.orig"; S0=$(snap "$h")
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "doctor,witness"$'\n'"INSTALL SWARMHUD S9 ON $U AS DOCTOR,WITNESS" "$FX/$m.m.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "roles=Doctor,Witness" "$h/$CONFP" && grep -q "Type exactly:  INSTALL SWARMHUD S9 ON $U AS DOCTOR,WITNESS" "$FX/$m.m.log" && echo 0 || echo 1) "$m: chooser 'doctor,witness' -> roles=Doctor,Witness, phrase names the roles"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD S9 ON $U" "$FX/$m.mu.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m: undo byte-exact (firewall off: untouched)"
  echo "== $m: S9 block refuses to run over an S8 install"
  rm -rf "$h"; h=$(mkfx $m); FW_STATE=$(fwstate $m-s8 0 0 none "$h/$NB")
  ( cd "$h" && printf 'INSTALL SWARMHUD S8 ON %s\n' "$U" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=$m SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install $m "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/$m.s8.log" 2>&1 )
  S8=$(snap "$h")
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "" "$FX/$m.s8r.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "SwarmHUD S8 is installed" "$FX/$m.s8.log.none" 2>/dev/null; [ $rc -ne 0 ] && grep -q "paste the S8 Undo on $m block first" "$FX/$m.s8r.log" && grep -qx "role=$(echo $D | tr A-Z a-z)" "$h/$CONFP" && [ "$(snap "$h")" = "$S8" ] && echo 0 || echo 1) "$m: S8 installed -> S9 block refuses, nothing changed"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "" "$FX/$m.s8u.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "use the S8 Undo on $m block" "$FX/$m.s8u.log" && [ "$(snap "$h")" = "$S8" ] && echo 0 || echo 1) "$m: S8 installed -> S9 undo refuses, nothing changed"
  rm -rf "$h"
done
# Pass 3: S8 -> S9 upgrade by the chosen path (S8 install, S8 undo, then S9 install9, then S9 undo9), firewall on.
echo "== S8 -> S9 upgrade: S8 undo, then S9 install9 (AlphaPro, AirHub, AirClient)"
for m in AlphaPro AirHub AirClient; do
  U=$(echo $m | tr a-z A-Z)
  case $m in AlphaPro) D=Doctor;; AirHub) D=Witness;; AirClient) D=Owner;; esac
  h=$(mkfx $m); FW_STATE=$(fwstate $m-up 1 1 none "$h/$NB"); cp "$FW_STATE" "$FW_STATE.orig"; fwlogs
  S0=$(snap "$h")
  ( cd "$h" && printf 'INSTALL SWARMHUD S8 ON %s\nALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON %s\n' "$U" "$U" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=$m SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install $m "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/$m.up.s8i.log" 2>&1 ); rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "app $h/$NB allowed" "$FW_STATE" && echo 0 || echo 1) "$m upgrade: S8 installed, node binary allowed by the firewall (shim)"
  ( cd "$h" && printf 'UNDO SWARMHUD S8 ON %s\nREMOVE SWARMHUD S8 NODE FROM FIREWALL ON %s\n' "$U" "$U" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=$m SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" undo $m > "$FX/$m.up.s8u.log" 2>&1 ); rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m upgrade step 1: S8 undo -> home and firewall state byte-exact to before S8"
  runb "$h" $m "$FX/blocks/$m-install9.zsh" ""$'\n'"INSTALL SWARMHUD S9 ON $U AS $(echo $D | tr a-z A-Z)"$'\n'"ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U" "$FX/$m.up.s9i.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "roles=$D" "$h/$CONFP" && grep -qx "stage s9" "$h/$MANP" && grep -qx "app $h/$NB allowed" "$FW_STATE" && grep -qx "fw $h/$NB none" "$h/$MANP" && echo 0 || echo 1) "$m upgrade step 2: S9 install9 -> roles=$D, stage s9, firewall rule re-added and recorded as prior none"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD S9 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U" "$FX/$m.up.s9u.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m upgrade: S9 undo -> home and firewall state byte-exact to before S8"
  rm -rf "$h"
done
echo "== BotMachine and ids"
h=$(mkfx BotMachine); S0=$(snap "$h")
( cd "$h" && printf '\n' | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=BotMachine /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install9 BotMachine "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/bm.log" 2>&1 ); rc=$?
ok $([ $rc -ne 0 ] && grep -q "BotMachine is the build, test and sim host" "$FX/bm.log" && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "install9 on BotMachine refused, nothing changed"
ok $([ "$(for m in AlphaPro AirHub AirClient; do nid $m; done | sort -u | wc -l | tr -d ' ')" = 3 ] && echo 0 || echo 1) "3 distinct host-keyed node ids: $(for m in AlphaPro AirHub AirClient; do printf '%s=%s ' $m $(nid $m); done)"
ok $([ "$(tmpcount)" = 0 ] && [ -z "$(ls -d /tmp/swarmhud-s9.* 2>/dev/null)" ] && echo 0 || echo 1) "no /tmp/swarmhud-s8.* or /tmp/swarmhud-s9.* left behind"
rm -rf "$FX"
echo "S9_FLEET_FIXTURE_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S9_FLEET_FIXTURES PASS"; else echo "S9_FLEET_FIXTURES FAIL"; fi
exit $fail
