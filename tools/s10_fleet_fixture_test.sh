#!/bin/bash
# S10 Pass 3 fleet fixtures: lint docs/S10_FLEET_PASTE_BLOCKS.md (12 DRAFT blocks: Upgrade SwarmHUD S9 to S10, Enable
# and Undo S10 remote management, Undo SwarmHUD S10, for AlphaPro, AirHub, AirClient; no BotMachine) and run each block
# against isolated fixture homes mirroring the REAL 9:50 AM S9 state of each Mac: S9 installed from the frozen payload
# (76c603cf...) by the frozen tools/fleet/swarmhud-fleet.zsh (42d19d4c...) with AlphaPro Doctor b08c5cb7, AirHub
# Witness 7463f792, AirClient Owner a3c1c12a, firewall ON, stealth OFF, S9 rule prior none -> allowed. Same shims as
# tools/s8_fleet_fixture_test.sh (scp, scutil, id, sudo, socketfilterfw); nothing contacts any real Mac; the real sudo
# and firewall are never used.
# Checks: upgrade refusals before S9, failures partway through the upgrade (wrong phrases, script/payload sha mismatch,
# S9 manifest check, aborted binary swap, firewall step failing with and without rollback) each leaving the Mac fully S9
# or recoverable byte-exact by Undo S10; a clean upgrade (node_id/roles/peers kept, signed S10 binaries, firewall rule
# for swarmhud-s10-net, remote management read); Enable/Undo remote management on S10; byte-exact S10 -> S9 undo
# (home, S9 binaries, manifest, roles, node_id, firewall state file); BotMachine refusal; frozen S9 files unchanged.
# Output: one PASS/FAIL line per check, then S10_FLEET_FIXTURES PASS|FAIL.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S10_FLEET_PASTE_BLOCKS.md
FROZEN="tools/fleet/swarmhud-fleet.zsh tools/fleet/swarmhud-fleet-s8-ada72437.zsh tools/fleet/swarmhud-s8-payload.tgz docs/S9_FLEET_PASTE_BLOCKS.md"
FROZEN_SHA="42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983 ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930 76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3 17efcf92862d076f6da0a3d92e80432d536c6ae413a1195e84cbd3ba7fcec7b6"
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/tamper" "$FX/fw"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
frozen_now() { for f in $FROZEN; do shasum -a 256 "$f" | cut -d' ' -f1; done | tr '\n' ' ' | sed 's/ $//'; }
ok $([ "$(frozen_now)" = "$FROZEN_SHA" ] && echo 0 || echo 1) "frozen S9 files match their pins before the run"
# shared fixture helpers (shims, fwstate, mkfx, snap, runb) from the S8 fixture test, verbatim
eval "$(sed -n '/^echo "== shims"/,/^cnt() /p' tools/s8_fleet_fixture_test.sh)"
printf '\n' >> "$FX/tamper/swarmhud-fleet-s10.zsh"
# Pass 10 regression: wrap mock socketfilterfw to enforce real macOS 27.2 signing-identifier uniqueness.
# If two binaries share the same codesign Identifier=, --add matches the existing entry and does NOT add the second path!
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

echo "== lint $DOC"
/usr/bin/python3 - "$DOC" "$FX/blocks" "$ROOT/tools/fleet" <<'PY'
import hashlib, os, re, sys
doc, out, fleet = sys.argv[1], sys.argv[2], sys.argv[3]
raw = open(doc).read(); text = raw.split("\n")
def fsha(n): return hashlib.sha256(open(os.path.join(fleet, n), "rb").read()).hexdigest()
want_s, want_p = fsha("swarmhud-fleet-s10.zsh"), fsha("swarmhud-s10-payload.tgz")
want_e = hashlib.sha256(open(os.path.join(os.path.dirname(os.path.dirname(fleet)), "runtimes/s10-engine-bundle/s10-engine-bundle.sha256"), "rb").read()).hexdigest()
script = open(os.path.join(fleet, "swarmhud-fleet-s10.zsh")).read()
bad = 0
def chk(ok, what):
    global bad
    print(("PASS " if ok else "FAIL ") + what)
    if not ok: bad += 1
chk("(DRAFTS" in text[0] and "**DRAFTS: nothing here has been run on any real Mac.**" in raw, "doc is titled DRAFTS and says nothing has been run on a real Mac")
blocks, i = [], 0
while i < len(text):
    if text[i].startswith("\x60\x60\x60"):
        j = i + 1
        while not text[j].startswith("\x60\x60\x60"): j += 1
        k = i - 1
        while not text[k].strip(): k -= 1
        blocks.append((text[k], text[i][3:], text[i+1:j], j)); i = j + 1
    else: i += 1
chk(len(blocks) == 37, "37 fenced blocks (4 Pass 16 any-Mac + 3 Auto-Start + 6 consolidated AirClient/AlphaPro + 24 per-Mac blocks): found %d" % len(blocks))
chk(not any("BotMachine" in h + "\n".join(b) for h, _, b, _ in blocks), "no BotMachine block")
seen = set()
modes = {
    "Enable SwarmHUD S10 Auto-Start": "fleet-autostart-install",
    "Check SwarmHUD S10 Auto-Start status": "fleet-autostart-status",
    "Undo SwarmHUD S10 Auto-Start": "fleet-autostart-undo",
    "Update SwarmHUD S10 fleet": "fleet-update",
    "Undo SwarmHUD S10 fleet update": "fleet-undo-update",
    "Install SwarmHUD S10 fleet": "fleet-install",
    "Undo SwarmHUD S10 fleet": "fleet-undo",
    "Upgrade SwarmHUD S9 to S10": "upgrade",
    "Enable S10 remote management": "enable",
    "Undo S10 remote management": "undo",
    "Undo SwarmHUD S10": "undo-s10",
    "Provision S10": "provision",
    "Undo S10 provisioning": "undo-provision",
    "Install S10 engine": "install-engine",
    "Undo S10 engine install": "undo-engine",
}
for head, lang, body, end in blocks:
    m = re.fullmatch(r"\*\*(Enable SwarmHUD S10 Auto-Start|Check SwarmHUD S10 Auto-Start status|Undo SwarmHUD S10 Auto-Start|Update SwarmHUD S10 fleet|Undo SwarmHUD S10 fleet update|Install SwarmHUD S10 fleet|Undo SwarmHUD S10 fleet|Upgrade SwarmHUD S9 to S10|Enable S10 remote management|Undo S10 remote management|Undo SwarmHUD S10|Provision S10|Undo S10 provisioning|Install S10 engine|Undo S10 engine install) on (AlphaPro|AirHub|AirClient|any Mac)\*\*", head)
    chk(m is not None, "heading %s" % head)
    if not m: continue
    act, mac = m.groups(); mode = modes[act]; seen.add((mode, mac))
    b = "\n".join(body); name = "%s on %s" % (act, mac)
    if mac == "any Mac":
        b = "\n".join(body); name = "%s on any Mac" % act
        chk(act in ("Update SwarmHUD S10 fleet", "Undo SwarmHUD S10 fleet update", "Install SwarmHUD S10 fleet", "Undo SwarmHUD S10 fleet"), "%s: any-Mac block is a consolidated fleet action" % name)
        seen.add((mode, mac))
        chk(lang == "zsh" and body[:4] == ["( set -e -o pipefail", "cd ~", "H=david@botmachine", "H=$H.local"] and body[-1] == ")", "%s: zsh fence, ( set -e -o pipefail, cd ~, H=david@botmachine then H=$H.local" % name)
        chk("\x21" not in b and not any(l.lstrip().startswith("#") for l in body), "%s: 0 exclamation marks, 0 lines starting with #" % name)
        det = ["LH=$(scutil --get LocalHostName 2>/dev/null || hostname -s)", "MAC=", "case ${(L)LH} in", "  alphapro*) MAC=AlphaPro ;;", "  airhub*) MAC=AirHub ;;", "  airclient*) MAC=AirClient ;;", "esac",
               '[[ -n $MAC ]] || { print -r -- "STOP: this Mac is $LH, not AlphaPro, AirHub, or AirClient: nothing changed"; exit 1; }', "K=~/.ssh/David-$MAC-id_ed25519",
               '[[ -f $K ]] || { print -r -- "STOP: SSH key $K not found on $MAC: nothing changed"; exit 1; }']
        chk(body[4:4+len(det)] == det, "%s: auto-detects this Mac (AlphaPro/AirHub/AirClient) and its ~/.ssh/David-<Mac>-id_ed25519 key, explicit STOP otherwise" % name)
        scps = [l for l in body if l.startswith("scp ")]
        has_p = mode in ("fleet-install", "fleet-update")
        has_e = mode == "fleet-install"
        chk(scps and all(l.endswith("< /dev/null") and '-i "$K"' in l and "-o BatchMode=yes" in l and ('"$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/' in l or (has_e and '"$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/s10-engine-bundle.sha256"' in l)) for l in scps), "%s: scp with the detected Mac key, -o BatchMode=yes and < /dev/null" % name)
        pins = re.findall(r'print -r -- "([0-9a-f]{64})  \$D/([^"]+)" \| shasum -a 256 -c - \|\| \{ print -r -- "STOP: sha256 mismatch for ([^:]+): nothing changed"; exit 1; \}', b)
        want = [(want_s, "swarmhud-fleet-s10.zsh", "swarmhud-fleet-s10.zsh")] + ([(want_p, "swarmhud-s10-payload.tgz", "swarmhud-s10-payload.tgz")] if has_p else []) + ([(want_e, "s10-engine-bundle.sha256", "s10-engine-bundle.sha256")] if has_e else [])
        chk(pins == want and len(scps) == len(want), "%s: %d sha pin(s) = current pins, each with explicit STOP" % (name, len(want)))
        args = (' "$D/swarmhud-s10-payload.tgz"' if has_p else "") + (' "$D/s10-engine-bundle.sha256"' if has_e else "")
        run = '/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" %s "$MAC"%s' % (mode, args)
        chk([l for l in body if l.startswith("/bin/zsh -f")] == [run], "%s: runs /bin/zsh -f ... %s \"$MAC\" once" % (name, mode))
        chk('swarmhud-fleet.zsh"' not in b and "swarmhud-s8-payload" not in b and "S9_FLEET" not in b, "%s: fetches no frozen S9 file" % name)
        after = "\n".join(text[end+1:end+4])
        chk("[y/n]" in after, "%s: simple [y/n] confirmation documented" % name)
        open(os.path.join(out, "anyMac-%s.zsh" % mode), "w").write(b + "\n")
        continue
    chk(lang == "zsh" and body[:4] == ["( set -e -o pipefail", "cd ~", "H=david@botmachine", "H=$H.local"] and body[-1] == ")", "%s: zsh fence, ( set -e -o pipefail, cd ~, H=david@botmachine then H=$H.local" % name)
    chk("\x21" not in b and not any(l.lstrip().startswith("#") for l in body), "%s: 0 exclamation marks, 0 lines starting with #" % name)
    scps = [l for l in body if l.startswith("scp ")]
    has_p = mode in ("upgrade", "fleet-install", "fleet-update")
    has_e = mode in ("install-engine", "fleet-install")
    chk(("K=~/.ssh/David-%s-id_ed25519" % mac) in body and scps and all(l.endswith("< /dev/null") and '-i "$K"' in l and ('"$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/' in l or (has_e and '"$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/s10-engine-bundle.sha256"' in l)) for l in scps), "%s: scp with the Mac key and < /dev/null" % name)
    pins = re.findall(r'print -r -- "([0-9a-f]{64})  \$D/([^"]+)" \| shasum -a 256 -c - \|\| \{ print -r -- "STOP: sha256 mismatch for ([^:]+): nothing changed"; exit 1; \}', b)
    want = [(want_s, "swarmhud-fleet-s10.zsh", "swarmhud-fleet-s10.zsh")] + ([(want_p, "swarmhud-s10-payload.tgz", "swarmhud-s10-payload.tgz")] if has_p else []) + ([(want_e, "s10-engine-bundle.sha256", "s10-engine-bundle.sha256")] if has_e else [])
    chk(pins == want and len(scps) == len(want), "%s: %d sha pin(s) = current pins, each with explicit STOP" % (name, len(want)))
    args = (' "$D/swarmhud-s10-payload.tgz"' if has_p else "") + (' "$D/s10-engine-bundle.sha256"' if has_e else "")
    run = '/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" %s %s%s' % (mode, mac, args)
    chk([l for l in body if l.startswith("/bin/zsh -f")] == [run], "%s: runs /bin/zsh -f ... %s %s once" % (name, mode, mac))
    chk('swarmhud-fleet.zsh"' not in b and "swarmhud-s8-payload" not in b and "S9_FLEET" not in b, "%s: fetches no frozen S9 file" % name)
    after = "\n".join(text[end+1:end+4])
    chk("[y/n]" in after, "%s: simple [y/n] confirmation documented" % name)
    open(os.path.join(out, "%s-%s.zsh" % (mac, mode)), "w").write(b + "\n")
chk(len(seen) == 37 and ("fleet-update", "any Mac") in seen and ("fleet-undo-update", "any Mac") in seen and ("fleet-install", "any Mac") in seen and ("fleet-undo", "any Mac") in seen and ("fleet-autostart-install", "AirClient") in seen and ("fleet-autostart-status", "AirClient") in seen and ("fleet-autostart-undo", "AirClient") in seen and ("fleet-update", "AirClient") in seen and ("fleet-undo-update", "AirClient") in seen and ("fleet-update", "AlphaPro") in seen and ("fleet-undo-update", "AlphaPro") in seen and ("fleet-install", "AlphaPro") in seen and ("fleet-undo", "AlphaPro") in seen, "33 blocks present including Auto-Start Enable/Status/Undo and consolidated AirClient/AlphaPro blocks")
chk('print -n "Proceed? [y/n] "' in script, "script: uses simple Proceed? [y/n] confirmation")
bad_tty = [l.strip() for l in script.split("\n") if "tty 1" in l and ("$(" in l or re.search(r"(?<!\|)\|(?!\|)", l)) and not l.strip().startswith("#")]
chk(not bad_tty, "script: 0 piped or $(...) wrapped tty 1 calls (prevents hidden Keychain password prompt hangs): %r" % bad_tty)
chk('IDENT=com.davidrush.swarmhud.s10.node' in script and 'IDENT_S9=com.davidrush.swarmhud.node' in script, "script: distinct S10 signing identifier (com.davidrush.swarmhud.s10.node != com.davidrush.swarmhud.node)")
code = script.split("emulate -L zsh")[1]
sudo = [l.strip() for l in code.split("\n") if re.search(r"(^|[;&|\s])sudo\s+\$SFW|(^|[;&|]\s*)sudo\s", l) and "print " not in l and not l.strip().startswith("#")]
chk(sudo and all(re.search(r"sudo \$SFW --(add|remove|unblockapp|blockapp) (\$NODE10|\$fw_target|\$LA_APP_BIN)", l) for l in sudo) and "$S9NODE" not in " ".join(sudo), "script: sudo only for socketfilterfw rule commands on swarmhud-s10-net (%d lines), never on the S9 node binary" % len(sudo))
chk("--setglobalstate" not in code and "--setstealthmode" not in code, "script: never changes the firewall global state or stealth mode")
print("LINT_FAILED=%d" % bad)
sys.exit(1 if bad else 0)
PY
ok $? "lint: S10 DRAFT paste-block format rules"

CONFP=.config/swarmhud/remote-admin-s10.conf
S9CONF=.config/swarmhud/node-s8.conf
S9MAN=.local/share/swarmhud-s8/.install-manifest
NB10=.local/share/swarmhud-s10/bin/swarmhud-s10-net
M10=.local/share/swarmhud-s10/.install-manifest
s9install() { # $1 home, $2 Mac, $3 default role -> exit code (frozen S9 script + frozen payload, fixture firewall on)
  ( cd "$1" && printf '\nINSTALL SWARMHUD S9 ON %s AS %s\nALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON %s\n' "$(echo $2 | tr a-z A-Z)" "$(echo $3 | tr a-z A-Z)" "$(echo $2 | tr a-z A-Z)" | env -i HOME="$1" USER=david LOGNAME=david TMPDIR=/tmp \
      PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST="$2" SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
      /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install9 "$2" "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/$2.s9.log" 2>&1 )
}
st10() { ( cd "$1" && env -i HOME="$1" PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=$2 /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet-s10.zsh" status $2 2>&1 ); }
s9files() { shasum -a 256 "$1/$S9CONF" "$1/$S9MAN" "$1"/.local/share/swarmhud-s8/SHA256SUMS "$1"/.local/share/swarmhud-s8/bin/* | cut -d' ' -f1 | tr '\n' ' '; readlink "$1/.local/bin/swarmhud"; }
same9() { [ "$(snap "$1")" = "$S9SNAP" ] && cmp -s "$FW_STATE" "$FW_STATE.s9"; }
mksudo() { # $1 name, $2 regex of socketfilterfw options that fail
  printf '#!/bin/bash\necho "sudo-shim: $*" >> "$SUDO_LOG"\nfor a in "$@"; do echo "$a" | grep -Eqx -- "%s" && { echo "Sorry, try again." >&2; exit 1; }; done\nshift; SUDO_SHIM_ACTIVE=1 exec "$SWARMHUD_FLEET_FIXTURE_FW" "$@"\n' "$2" > "$FX/$1"; chmod 755 "$FX/$1"
}
cp "$FX/shims/sudo" "$FX/sudo-ok"; mksudo sudo-fail1 '--unblockapp'; mksudo sudo-fail2 '--unblockapp|--remove'
PS=$(tar -xOzf tools/fleet/swarmhud-s10-payload.tgz swarmhud-s10/SHA256SUMS)
for m in AlphaPro AirHub AirClient; do
  U=$(echo $m | tr a-z A-Z)
  case $m in AlphaPro) D=Doctor; LID=b08c5cb7;; AirHub) D=Witness; LID=7463f792;; AirClient) D=Owner; LID=a3c1c12a;; esac
  G=$FX/blocks/$m-upgrade.zsh; E=$FX/blocks/$m-enable.zsh; X=$FX/blocks/$m-undo.zsh; Z=$FX/blocks/$m-undo-s10.zsh
  UP="y"
  UN="y"
  echo "== $m: refusals before S9"
  h=$(mkfx $m); FW_STATE=$(fwstate $m 1 0 none "$h/$NB"); fwlogs; S0=$(snap "$h")
  runb "$h" $m "$G" "$UP" "$FX/$m.nos9.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "S9 is not installed" "$FX/$m.nos9.log" && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "$m: upgrade refused without S9, nothing changed"
  echo "== $m: mirror the 9:50 AM live S9 state"
  s9install "$h" $m $D; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "stage s9" "$h/$S9MAN" && grep -qx "roles=$D" "$h/$S9CONF" && echo 0 || echo 1) "$m: S9 installed in the fixture from payload $(shasum -a 256 tools/fleet/swarmhud-s8-payload.tgz | cut -c1-12) with the frozen script $(shasum -a 256 tools/fleet/swarmhud-fleet.zsh | cut -c1-12)"
  ok $(grep -qx "node_id=$LID" "$h/$S9CONF" && grep -qx "roles=$D" "$h/$S9CONF" && grep -qx "global=1" "$FW_STATE" && grep -qx "stealth=0" "$FW_STATE" && grep -qx "app $h/$NB allowed" "$FW_STATE" && grep -qx "fw $h/$NB none" "$h/$S9MAN" && echo 0 || echo 1) "$m: mirrors live S9: node_id=$LID roles=$D, firewall on, stealth off, S9 rule prior none -> allowed"
  cp "$FW_STATE" "$FW_STATE.s9"; fwlogs; S9SNAP=$(snap "$h"); F9=$(s9files "$h")
  o=$(st10 "$h" $m)
  ok $(echo "$o" | grep -q "S9 installed (S10 not installed)" && echo "$o" | grep -q "remote_admin=read, the default" && echo 0 || echo 1) "$m: status: S9 installed, S10 not installed, remote management read"
  runb "$h" $m "$E" "n"$'\n'"y" "$FX/$m.nos10.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "S10 is not installed" "$FX/$m.nos10.log" && same9 "$h" && echo 0 || echo 1) "$m: Enable Remote Management refused on S9 (needs S10), nothing changed"
  echo "== $m: failures partway through the S9 -> S10 upgrade"
  runb "$h" $m "$G" "n" "$FX/$m.wp.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "declined: nothing changed" "$FX/$m.wp.log" && same9 "$h" && [ ! -s "$FX/sudo.log" ] && echo 0 || echo 1) "$m: upgrade declined (n) -> nothing changed (fully S9, no sudo)"
  runb "$h" $m "$G" "" "$FX/$m.wf.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "declined: nothing changed" "$FX/$m.wf.log" && same9 "$h" && [ ! -s "$FX/sudo.log" ] && echo 0 || echo 1) "$m: upgrade declined (empty Enter) -> nothing changed (fully S9, no sudo)"
  SCP_TAMPER=1 runb "$h" $m "$G" "$UP" "$FX/$m.ts.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed" "$FX/$m.ts.log" && same9 "$h" && echo 0 || echo 1) "$m: tampered script -> STOP on sha mismatch, fully S9"
  cp tools/fleet/swarmhud-fleet-s10.zsh "$FX/tamper/"; printf 'x' >> "$FX/tamper/swarmhud-s10-payload.tgz"
  SCP_TAMPER=1 runb "$h" $m "$G" "$UP" "$FX/$m.tp.log"; rc=$?
  cp tools/fleet/swarmhud-s10-payload.tgz "$FX/tamper/"; printf '\n' >> "$FX/tamper/swarmhud-fleet-s10.zsh"
  ok $([ $rc -ne 0 ] && grep -q "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed" "$FX/$m.tp.log" && same9 "$h" && echo 0 || echo 1) "$m: tampered payload -> STOP on sha mismatch, fully S9"
  cp -p "$h/$S9CONF" "$FX/conf.keep"; printf 'peers=hand-edit\n' >> "$h/$S9CONF"
  runb "$h" $m "$G" "$UP" "$FX/$m.mf.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "differs from the S9 manifest: nothing changed" "$FX/$m.mf.log" && [ ! -e "$h/.local/share/swarmhud-s10" ] && [ ! -s "$FX/sudo.log" ] && echo 0 || echo 1) "$m: S9 manifest check fails (node-s8.conf edited) -> STOP, nothing changed"
  cp -p "$FX/conf.keep" "$h/$S9CONF"
  ln -sfh /usr/bin/true "$h/.local/bin/swarmhud"
  runb "$h" $m "$G" "$UP" "$FX/$m.lk.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "does not point at the S9 swarmhud: nothing changed" "$FX/$m.lk.log" && [ ! -e "$h/.local/share/swarmhud-s10" ] && echo 0 || echo 1) "$m: swarmhud symlink not into S9 -> STOP, nothing changed"
  ln -sfh "$h/.local/share/swarmhud-s8/bin/swarmhud" "$h/.local/bin/swarmhud"
  ok $(same9 "$h" && echo 0 || echo 1) "$m: fixture back to the exact S9 state after the two check failures"
  chmod 555 "$h/.local/share"
  runb "$h" $m "$G" "$UP" "$FX/$m.sw.log"; rc=$?
  chmod 755 "$h/.local/share"
  ok $([ $rc -ne 0 ] && grep -q "could not create .*: nothing changed" "$FX/$m.sw.log" && same9 "$h" && [ ! -s "$FX/sudo.log" ] && echo 0 || echo 1) "$m: aborted binary swap (cannot create the S10 dir) -> STOP, fully S9"
  cp "$FX/sudo-fail1" "$FX/shims/sudo"
  runb "$h" $m "$G" "$UP" "$FX/$m.f1.log"; rc=$?
  cp "$FX/sudo-ok" "$FX/shims/sudo"
  ok $([ $rc -ne 0 ] && grep -q "STOP: the firewall step failed: rolled back, $m is fully S9" "$FX/$m.f1.log" && same9 "$h" && grep -q -- "--remove $h/$NB10" "$FX/sudo.log" && echo 0 || echo 1) "$m: firewall --unblockapp fails after --add -> rule removed again, rolled back: home and firewall state byte-exact S9"
  fwlogs; cp "$FX/sudo-fail2" "$FX/shims/sudo"
  runb "$h" $m "$G" "$UP" "$FX/$m.f2.log"; rc=$?
  cp "$FX/sudo-ok" "$FX/shims/sudo"
  ok $([ $rc -ne 0 ] && grep -q "could not be put back: $m still runs S9 (symlink unchanged)" "$FX/$m.f2.log" && [ "$(readlink "$h/.local/bin/swarmhud")" = "$h/.local/share/swarmhud-s8/bin/swarmhud" ] && [ "$(s9files "$h")" = "$F9" ] && echo 0 || echo 1) "$m: firewall step and its rollback both fail -> STOP, swarmhud still S9, S9 files untouched"
  runb "$h" $m "$Z" "$UN" "$FX/$m.f2u.log"; rc=$?
  ok $([ $rc -eq 0 ] && same9 "$h" && echo 0 || echo 1) "$m: Undo S10 after that failure -> home and firewall state byte-exact S9"
  echo "== $m: S9 -> S10 upgrade"
  fwlogs
  runb "$h" $m "$G" "$UP" "$FX/$m.up.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "stage s10" "$h/$M10" && grep -qx "complete" "$h/$M10" && [ "$(readlink "$h/.local/bin/swarmhud")" = "$h/.local/share/swarmhud-s10/bin/swarmhud" ] && echo 0 || echo 1) "$m: upgrade -> stage s10 manifest complete, swarmhud -> S10"
  ok $( (cd "$h/.local/share/swarmhud-s10" && echo "$PS" | grep " bin/swarmhud$" | shasum -a 256 -c -s -) && /usr/bin/codesign --verify --deep --strict "$h/.local/share/swarmhud-s10/SwarmHUDNode.app" >/dev/null 2>&1 && (true) && [ "$(codesign -dv "$h/.local/share/swarmhud-s10/bin/swarmhud" 2>&1 | grep -c '^Identifier=com.davidrush.swarmhud.s10.node$')$(codesign -dv "$h/$NB10" 2>&1 | grep -c '^Identifier=com.davidrush.swarmhud.s10.node$')" = 11 ] && "$h/.local/bin/swarmhud" fleet --help | grep -q "swarmhud fleet" && echo 0 || echo 1) "$m: S10 swarmhud + swarmhud-s10-net match payload SHA256SUMS, signed com.davidrush.swarmhud.s10.node (distinct from S9), 'swarmhud fleet --help' runs"
  ok $(grep -qx "node_id=$LID" "$h/$S9CONF" && grep -qx "roles=$D" "$h/$S9CONF" && [ "$(s9files "$h" | sed 's/ [^ ]*$//')" = "$(echo "$F9" | sed 's/ [^ ]*$//')" ] && echo 0 || echo 1) "$m: node_id=$LID, roles=$D, peers kept: node-s8.conf, S9 manifest, SHA256SUMS and every S9 binary byte-identical"
  ok $(grep -qx "app $h/$NB10 allowed" "$FW_STATE" && grep -qx "app $h/$NB allowed" "$FW_STATE" && grep -qx "global=1" "$FW_STATE" && grep -qx "stealth=0" "$FW_STATE" && [ "$(wc -l < "$FX/sudo.log" | tr -d ' ')" = 2 ] && grep -qxF "sudo-shim: $SFWX --add $h/$NB10" "$FX/sudo.log" && grep -qxF "sudo-shim: $SFWX --unblockapp $h/$NB10" "$FX/sudo.log" && grep -qx "fw $h/$NB10 none" "$h/$M10" && echo 0 || echo 1) "$m: firewall: swarmhud-s10-net allowed (prior none recorded), S9 rule still allowed, firewall on, stealth off, 2 sudo calls on swarmhud-s10-net only"
  o=$(st10 "$h" $m)
  ok $(echo "$o" | grep -q "S10 installed" && echo "$o" | grep -q "remote_admin=read, the default" && [ ! -e "$h/$CONFP" ] && echo 0 || echo 1) "$m: remote management stays read after the upgrade (no remote-admin conf)"
  SU=$(snap "$h"); cp "$FW_STATE" "$FW_STATE.s10"
  runb "$h" $m "$G" "$UP" "$FX/$m.up2.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "S10 is already installed" "$FX/$m.up2.log" && [ "$(snap "$h")" = "$SU" ] && echo 0 || echo 1) "$m: upgrade again refused (already S10), nothing changed"
  echo "== $m: Enable / Undo remote management on S10"
  runb "$h" $m "$E" "n"$'\n'"n" "$FX/$m.ew.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "declined: nothing changed" "$FX/$m.ew.log" && [ "$(snap "$h")" = "$SU" ] && echo 0 || echo 1) "$m: enable declined (n), nothing changed"
  runb "$h" $m "$E" "n"$'\n'"y" "$FX/$m.e.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "remote_admin=manage" "$h/$CONFP" && grep -qx "log_sharing=false" "$h/$CONFP" && grep -qx "prior none" "$h/.local/share/swarmhud-s10-remote/.manifest" && echo "$(st10 "$h" $m)" | grep -q "remote_admin=manage log_sharing=false" && echo 0 || echo 1) "$m: enable -> remote_admin=manage, log_sharing=false; status shows it"
  ok $(cmp -s "$FW_STATE" "$FW_STATE.s10" && [ "$(wc -l < "$FX/sudo.log" | tr -d ' ')" = 2 ] && grep -qx "node_id=$LID" "$h/$S9CONF" && echo 0 || echo 1) "$m: enable used no sudo and no firewall call; S9 and S10 installs untouched"
  S2=$(snap "$h")
  runb "$h" $m "$Z" "$UN" "$FX/$m.zrm.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "remote management is enabled on $m" "$FX/$m.zrm.log" && [ "$(snap "$h")" = "$S2" ] && echo 0 || echo 1) "$m: Undo S10 refused while remote management is enabled, nothing changed"
  runb "$h" $m "$X" "y" "$FX/$m.x.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$SU" ] && echo 0 || echo 1) "$m: Undo Remote Management -> byte-exact to the upgraded state"
  runb "$h" $m "$E" "y"$'\n'"y" "$FX/$m.el.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "log_sharing=true" "$h/$CONFP" && echo 0 || echo 1) "$m: enable with log sharing -> log_sharing=true"
  printf 'remote_admin=manage\nlog_sharing=true\nhand edit\n' > "$h/$CONFP"; S3=$(snap "$h")
  runb "$h" $m "$X" "y" "$FX/$m.xe.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "edited after enable: nothing changed" "$FX/$m.xe.log" && [ "$(snap "$h")" = "$S3" ] && echo 0 || echo 1) "$m: Undo Remote Management refuses a conf edited after enable"
  printf '# SwarmHUD S10 remote management (written by swarmhud-fleet-s10.zsh; removed by its undo)\nremote_admin=manage\nlog_sharing=true\n' > "$h/$CONFP"
  runb "$h" $m "$X" "y" "$FX/$m.xl.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$SU" ] && echo 0 || echo 1) "$m: Undo Remote Management after log-sharing enable -> byte-exact upgraded state"
  echo "== $m: S10 -> S9 byte-exact undo"
  runb "$h" $m "$Z" "n" "$FX/$m.zw.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "declined: nothing changed" "$FX/$m.zw.log" && [ "$(snap "$h")" = "$SU" ] && echo 0 || echo 1) "$m: Undo S10 declined (n), nothing changed"
  runb "$h" $m "$Z" "" "$FX/$m.zf.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "declined: nothing changed" "$FX/$m.zf.log" && [ "$(snap "$h")" = "$SU" ] && cmp -s "$FW_STATE" "$FW_STATE.s10" && echo 0 || echo 1) "$m: Undo S10 declined (empty Enter), nothing changed"
  cp -p "$h/$S9CONF" "$FX/conf.keep"; printf 'x\n' >> "$h/$S9CONF"
  runb "$h" $m "$Z" "$UN" "$FX/$m.zc.log"; rc=$?
  cp -p "$FX/conf.keep" "$h/$S9CONF"
  ok $([ $rc -ne 0 ] && grep -q "changed since the upgrade, so the undo could not be byte-exact: nothing changed" "$FX/$m.zc.log" && [ "$(snap "$h")" = "$SU" ] && echo 0 || echo 1) "$m: Undo S10 refuses when an S9 file changed since the upgrade, nothing changed"
  fwlogs
  runb "$h" $m "$Z" "$UN" "$FX/$m.z.log"; rc=$?
  ok $([ $rc -eq 0 ] && same9 "$h" && echo 0 || echo 1) "$m: Undo S10 -> home byte-exact to the 9:50 AM S9 state and firewall state file byte-identical"
  ok $([ "$(s9files "$h")" = "$F9" ] && grep -qx "node_id=$LID" "$h/$S9CONF" && grep -qx "roles=$D" "$h/$S9CONF" && grep -qx "stage s9" "$h/$S9MAN" && grep -qx "app $h/$NB allowed" "$FW_STATE" && ! grep -q "$NB10" "$FW_STATE" && grep -qx "stealth=0" "$FW_STATE" && [ "$(wc -l < "$FX/sudo.log" | tr -d ' ')" = 1 ] && grep -qxF "sudo-shim: $SFWX --remove $h/$NB10" "$FX/sudo.log" && echo 0 || echo 1) "$m: after Undo S10: S9 binaries, SHA256SUMS, manifest, node_id=$LID, roles=$D, symlink, S9 rule allowed, S10 rule gone (1 sudo --remove)"
  o=$(st10 "$h" $m)
  runb "$h" $m "$Z" "" "$FX/$m.z2.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -q "S10 is not installed on $m: nothing to undo" "$FX/$m.z2.log" && echo "$o" | grep -q "S9 installed (S10 not installed)" && same9 "$h" && echo 0 || echo 1) "$m: Undo S10 again -> nothing to undo; status S9"
  rm -rf "$h"
done
echo "== Pass 10 regression: socketfilterfw bundle-ID collision check"
hc=$(mkfx AlphaPro); FW_STATE=$(fwstate AlphaPro 1 0 none "$hc/$NB"); fwlogs
s9install "$hc" AlphaPro Doctor
cp "$hc/$NB" "$FX/collide-bin"
FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_SHIM_ACTIVE=1 "$SFWX" --add "$FX/collide-bin" > "$FX/collide.out" 2>&1
ok $(grep -q "already a part of the firewall" "$FX/collide.out" && ! grep -q "$FX/collide-bin" "$FW_STATE" && echo 0 || echo 1) "regression: colliding Identifier=com.davidrush.swarmhud.node rejected by mock socketfilterfw (reproduces macOS 27.2 real-Mac bug)"
rm -rf "$hc" "$FX/collide-bin"
echo "== BotMachine"
h=$(mkfx BotMachine); S0=$(snap "$h")
for mode in upgrade enable undo-s10; do
  ( cd "$h" && printf '\n' | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=BotMachine /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet-s10.zsh" $mode BotMachine "$ROOT/tools/fleet/swarmhud-s10-payload.tgz" > "$FX/bm.$mode.log" 2>&1 ); rc=$?
  ok $([ $rc -ne 0 ] && grep -q "BotMachine is the build, test and sim host" "$FX/bm.$mode.log" && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "$mode on BotMachine refused, nothing changed"
done
ok $(grep -q "stdin is not\|bad host\|bad path\|missing key" "$FX/shim.log" && echo 1 || echo 0) "scp shim: every fetch used david@botmachine.local, tools/fleet, the Mac's key, stdin /dev/null ($(grep -c 'scp-shim: david' "$FX/shim.log") fetches)"
ok $([ -z "$(ls -d /tmp/swarmhud-s10.* 2>/dev/null)" ] && echo 0 || echo 1) "no /tmp/swarmhud-s10.* left behind"
ok $([ "$(frozen_now)" = "$FROZEN_SHA" ] && echo 0 || echo 1) "frozen S9 files match their pins after the run"
rm -rf "$FX"
echo "S10_FLEET_FIXTURE_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_FLEET_FIXTURES PASS"; else echo "S10_FLEET_FIXTURES FAIL"; fi
exit $fail
