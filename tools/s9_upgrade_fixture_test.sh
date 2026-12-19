#!/bin/bash
# S9 pass 4: mirrored upgrade fixtures. Installs the REAL S8 state on fixture homes of AlphaPro, AirHub and AirClient
# with the archived S8 script (ada72437...) and the archived S8 payload (79b3b918...), firewall ON, stealth OFF, rule
# present; then runs the paste blocks of docs/S9_FLEET_PASTE_BLOCKS.md (12 blocks): full S8->S9 upgrade, role change,
# undo9 back to clean, archived S8 undo, and failures mid-upgrade (sha mismatch, manifest check, S8 undo aborted or
# failed, S9 install aborted or failed). Also lints every block's format. Shims as in tools/s8_fleet_fixture_test.sh;
# nothing contacts any real Mac and the real sudo / firewall are never changed.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S9_FLEET_PASTE_BLOCKS.md
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/tamper" "$FX/fw" "$FX/s8"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }
eval "$(sed -n '/^echo "== shims"/,/^cnt() /p' tools/s8_fleet_fixture_test.sh)"
# archive-aware scp shim: keeps the path under tools/fleet/ (so archive/... resolves to the archived file)
/usr/bin/python3 - "$FX/shims/scp" <<'PY'
import sys
p = sys.argv[1]; s = open(p).read()
old = 'cp "$srcdir/$(basename "$path")" "$dst"'
assert old in s
s = s.replace(old, 'rel=${path#/Users/Shared/GrokProjects/swarmhud/tools/fleet/}; cp "$srcdir/$rel" "$dst"')
open(p, "w").write(s)
PY
grep -q 'rel=' "$FX/shims/scp" || { echo "scp shim patch failed"; exit 1; }
cp "$ROOT/tools/fleet/swarmhud-fleet-s8-ada72437.zsh" "$FX/s8/swarmhud-fleet.zsh"
cp "$ROOT/tools/fleet-archive/s8-payload-79b3b918/swarmhud-s8-payload.tgz" "$FX/s8/swarmhud-s8-payload.tgz"
chmod 644 "$FX/s8/"*
echo "archived S8 script $(shasum -a 256 "$FX/s8/swarmhud-fleet.zsh" | cut -c1-64); archived S8 payload $(shasum -a 256 "$FX/s8/swarmhud-s8-payload.tgz" | cut -c1-64)"

echo "== format lint $DOC"
/usr/bin/python3 - "$DOC" "$FX/blocks" "$ROOT/tools/fleet" <<'PY'
import hashlib, os, re, sys
doc, out, fleet = sys.argv[1:]
text = open(doc).read().split("\n")
bad = 0
def chk(c, what):
    global bad
    print(("PASS " if c else "FAIL ") + what)
    if not c: bad += 1
blocks, i = [], 0
while i < len(text):
    if text[i].startswith("\x60\x60\x60"):
        j = i + 1
        while not text[j].startswith("\x60\x60\x60"): j += 1
        k = i - 1
        while not text[k].strip(): k -= 1
        blocks.append((text[k], text[i][3:], text[i+1:j])); i = j + 1
    else: i += 1
kinds = {"Upgrade S8 to S9": "upgrade", "Archived S8 Undo": "archundo", "Run S9": "install9", "Undo S9": "undo9"}
chk(len(blocks) == 12, "12 fenced blocks (Upgrade, Archived S8 Undo, Run S9, Undo S9 x 3 Macs): found %d" % len(blocks))
seen = set()
for head, lang, body in blocks:
    m = re.fullmatch(r"\*\*(Upgrade S8 to S9|Archived S8 Undo|Run S9|Undo S9) on (AlphaPro|AirHub|AirClient)\*\*", head)
    chk(m is not None, "heading %s" % head)
    if not m: continue
    kind, mac = kinds[m.group(1)], m.group(2); seen.add((kind, mac)); name = "%s on %s" % (m.group(1), mac)
    b = "\n".join(body)
    chk(lang == "zsh" and body[0] == "( set -e -o pipefail" and body[1] == "cd ~" and body[2] == "H=david@botmachine" and body[3] == "H=$H.local" and body[-1] == ")", "%s: starts ( set -e -o pipefail / cd ~ / H=david@botmachine / H=$H.local, ends )" % name)
    chk("\x21" not in b, "%s: zero '!' characters" % name)
    chk(not any(l.lstrip().startswith("#") for l in body), "%s: zero lines starting with #" % name)
    chk("BotMachine" not in b, "%s: no BotMachine" % name)
    scps = [l for l in body if l.startswith("scp ")]
    chk(len(scps) > 0 and all(l.endswith("< /dev/null") and '-i "$K"' in l for l in scps) and ("K=~/.ssh/David-%s-id_ed25519" % mac) in body, "%s: scp with the Mac's key, each < /dev/null" % name)
    pins = [l for l in body if "shasum -a 256 -c -" in l]
    good = len(pins) == len(scps)
    for l in pins:
        mm = re.fullmatch(r'print -r -- "([0-9a-f]{64})  \$D/([^"]+)" \| shasum -a 256 -c - \|\| \{ print -r -- "STOP: sha256 mismatch for [^"]+.*"; exit 1; \}', l)
        if not mm: good = False; continue
        f = {"swarmhud-fleet-s8.zsh": "swarmhud-fleet-s8-ada72437.zsh"}.get(mm.group(2), mm.group(2))
        if hashlib.sha256(open(os.path.join(fleet, f), "rb").read()).hexdigest() != mm.group(1): good = False
    chk(good, "%s: every fetched file has a sha pin that matches tools/fleet and an explicit STOP on mismatch (%d pins)" % (name, len(pins)))
    runs = [l for l in body if l.startswith("/bin/zsh -f ")]
    chk(len(runs) >= 1, "%s: runs scripts with /bin/zsh -f" % name)
    if kind == "upgrade":
        chk(any("swarmhud-fleet-s8-ada72437.zsh" in l for l in scps) and any('swarmhud-fleet-s8.zsh" undo %s' % mac in l for l in runs) and any('install9 %s ' % mac in l for l in runs) and ".install-manifest" in b, "%s: manifest check, archived S8 undo, then install9" % name)
    if kind == "archundo":
        chk(len(scps) == 1 and "swarmhud-fleet-s8-ada72437.zsh" in scps[0] and 'undo %s' % mac in runs[0], "%s: fetches the archived S8 script and runs undo" % name)
    open(os.path.join(out, "%s-%s.zsh" % (mac, kind)), "w").write(b + "\n")
chk(len(seen) == 12, "every Mac has all 4 block kinds")
print("LINT_FAILED=%d" % bad)
sys.exit(1 if bad else 0)
PY
ok $? "lint: format rules for all 12 blocks"

s8install() { # $1 home $2 mac: real S8 install with archived script + payload
  local U=$(echo $2 | tr a-z A-Z)
  ( cd "$1" && printf 'INSTALL SWARMHUD S8 ON %s\nALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON %s\n' "$U" "$U" | env -i HOME="$1" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=$2 SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" /bin/zsh -f "$FX/s8/swarmhud-fleet.zsh" install $2 "$FX/s8/swarmhud-s8-payload.tgz" > "$FX/$2.s8install.log" 2>&1 )
}
fresh() { # $1 mac -> sets h, S0; S8 installed, firewall on, stealth off, rule allowed
  h=$(mkfx $1); FW_STATE=$(fwstate $1-p4 1 0 none "$h/$NB"); cp "$FW_STATE" "$FW_STATE.orig"; fwlogs
  S0=$(snap "$h"); s8install "$h" $1
}
is_s8() { [ -f "$h/$MANP" ] && ! grep -qx "stage s9" "$h/$MANP" && grep -qx "role=$1" "$h/$CONFP"; }
is_s9() { [ -f "$h/$MANP" ] && grep -qx "stage s9" "$h/$MANP"; }
CONFP=.config/swarmhud/node-s8.conf
MANP=.local/share/swarmhud-s8/.install-manifest
for m in AlphaPro AirHub AirClient; do
  U=$(echo $m | tr a-z A-Z)
  case $m in AlphaPro) R8=doctor; D=DOCTOR; DR=Doctor;; AirHub) R8=witness; D=WITNESS; DR=Witness;; AirClient) R8=owner; D=OWNER; DR=Owner;; esac
  echo "== $m: mirrored real S8 state, full upgrade, role change, undo9"
  fresh $m
  ok $(is_s8 $R8 && grep -qx "app $h/$NB allowed" "$FW_STATE" && [ "$(sed -n 's/^stealth=//p' "$FW_STATE")" = 0 ] && echo 0 || echo 1) "$m: S8 installed from archived script ada72437 + payload 79b3b918, firewall on, stealth off, rule present"
  S8=$(snap "$h"); cp "$FW_STATE" "$FW_STATE.s8"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "UNDO SWARMHUD S8 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U"$'\n\n'"INSTALL SWARMHUD S9 ON $U AS $D"$'\n'"ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U" "$FX/$m.up.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -q "matches its manifest" "$FX/$m.up.log" && is_s9 && grep -qx "roles=$DR" "$h/$CONFP" && grep -qx "app $h/$NB allowed" "$FW_STATE" && echo 0 || echo 1) "$m scenario 1: full S8->S9 upgrade (manifest check, archived S8 undo, install9 role chooser, firewall allow): $(grep -E '^roles:' "$FX/$m.up.log" | tail -1)"
  S9S=$(snap "$h")
  runb "$h" $m "$FX/blocks/$m-install9.zsh" "owner,doctor,witness"$'\n'"CHANGE SWARMHUD ROLES ON $U TO OWNER,DOCTOR,WITNESS" "$FX/$m.rc.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -qx "roles=Owner,Doctor,Witness" "$h/$CONFP" && echo 0 || echo 1) "$m scenario 2: role change re-run -> roles=Owner,Doctor,Witness"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD ROLE CHANGE ON $U" "$FX/$m.u1.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S9S" ] && echo 0 || echo 1) "$m scenario 2: undo9 restores the pre-change roles byte-exact"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD S9 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U" "$FX/$m.u2.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m scenario 3: undo9 removes S9; home and firewall byte-exact to the pre-S8 state"
  rm -rf "$h"

  echo "== $m: archived S8 undo"
  fresh $m
  runb "$h" $m "$FX/blocks/$m-archundo.zsh" "UNDO SWARMHUD S8 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U" "$FX/$m.au.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m: Archived S8 Undo (archived script ada72437) removes S8; byte-exact pre-S8 state and firewall"
  rm -rf "$h"

  echo "== $m: failures mid-upgrade"
  fresh $m; S8=$(snap "$h"); cp "$FW_STATE" "$FW_STATE.s8"
  cp "$FX/blocks/$m-upgrade.zsh" "$FX/t.zsh"; sed -i '' 's#swarmhud-fleet-s8-ada72437.zsh#swarmhud-fleet.zsh#' "$FX/t.zsh"
  runb "$h" $m "$FX/t.zsh" "" "$FX/$m.f1.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: sha256 mismatch for archived S8 swarmhud-fleet.zsh" "$FX/$m.f1.log" && [ "$(snap "$h")" = "$S8" ] && cmp -s "$FW_STATE" "$FW_STATE.s8" && echo 0 || echo 1) "$m failure: sha mismatch (archived script) -> STOP, Mac stays fully S8"
  printf '\n# edited\n' >> "$h/$CONFP"; S8M=$(snap "$h")
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "" "$FX/$m.f2.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: .*node-s8.conf is missing or differs from the S8 install manifest" "$FX/$m.f2.log" && [ "$(snap "$h")" = "$S8M" ] && cmp -s "$FW_STATE" "$FW_STATE.s8" && echo 0 || echo 1) "$m failure: manifest check (edited node-s8.conf) -> STOP, nothing changed"
  rm -rf "$h"; fresh $m
  rm -f "$h/.local/bin/swarmhud"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "" "$FX/$m.f3.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: .*is not the S8 symlink" "$FX/$m.f3.log" && echo 0 || echo 1) "$m failure: manifest check (symlink missing) -> STOP, nothing changed"
  rm -rf "$h"; fresh $m; S8=$(snap "$h")
  sed -i '' "/^app .*swarmhud-s8-net/d" "$FW_STATE"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "" "$FX/$m.f4.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: the firewall rule for .* is missing" "$FX/$m.f4.log" && [ "$(snap "$h")" = "$S8" ] && echo 0 || echo 1) "$m failure: manifest check (firewall rule missing) -> STOP, nothing changed"
  rm -rf "$h"
  h=$(mkfx $m); FW_STATE=$(fwstate $m-none 1 0 none "$h/$NB"); S0=$(snap "$h")
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "" "$FX/$m.f5.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: SwarmHUD S8 is not installed" "$FX/$m.f5.log" && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "$m failure: no S8 install -> STOP, nothing changed"
  rm -rf "$h"

  fresh $m; S8=$(snap "$h"); cp "$FW_STATE" "$FW_STATE.s8"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "no" "$FX/$m.f6.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: the S8 undo did not finish" "$FX/$m.f6.log" && [ "$(snap "$h")" = "$S8" ] && cmp -s "$FW_STATE" "$FW_STATE.s8" && echo 0 || echo 1) "$m failure: S8 undo aborted (wrong phrase) -> STOP, Mac stays fully S8"
  printf '#!/bin/bash\necho "sudo-shim: $*" >> "$SUDO_LOG"\nfor a in "$@"; do [ "$a" = --remove ] && { echo "Sorry, try again." >&2; exit 1; }; done\nshift; SUDO_SHIM_ACTIVE=1 exec "$SWARMHUD_FLEET_FIXTURE_FW" "$@"\n' > "$FX/sudo-rmfail"; chmod 755 "$FX/sudo-rmfail"
  cp "$FX/shims/sudo" "$FX/sudo-ok"; cp "$FX/sudo-rmfail" "$FX/shims/sudo"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "UNDO SWARMHUD S8 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U" "$FX/$m.f7.log"; rc=$?
  cp "$FX/sudo-ok" "$FX/shims/sudo"
  ok $([ $rc -ne 0 ] && grep -q "STOP: the S8 undo did not finish" "$FX/$m.f7.log" && [ "$(snap "$h")" = "$S8" ] && cmp -s "$FW_STATE" "$FW_STATE.s8" && ! grep -q "install9" "$FX/$m.f7.log" && echo 0 || echo 1) "$m failure: S8 undo failed (sudo --remove failed) -> STOP, S9 not installed, Mac stays fully S8"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "UNDO SWARMHUD S8 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U"$'\n'"Nurse" "$FX/$m.f8.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: the S9 install did not finish" "$FX/$m.f8.log" && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m failure: S9 install9 aborted (bad roles) after S8 undo -> STOP, Mac fully clean (pre-S8 state, firewall restored)"
  rm -rf "$h"; fresh $m
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "UNDO SWARMHUD S8 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U"$'\n\n'"no" "$FX/$m.f9.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "STOP: the S9 install did not finish" "$FX/$m.f9.log" && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m failure: S9 install9 aborted (wrong approval phrase) -> STOP, Mac fully clean"
  rm -rf "$h"; fresh $m
  printf '#!/bin/bash\necho "sudo-shim: $*" >> "$SUDO_LOG"\nfor a in "$@"; do [ "$a" = --unblockapp ] && { echo "Sorry, try again." >&2; exit 1; }; done\nshift; SUDO_SHIM_ACTIVE=1 exec "$SWARMHUD_FLEET_FIXTURE_FW" "$@"\n' > "$FX/sudo-fail"; chmod 755 "$FX/sudo-fail"
  cp "$FX/sudo-fail" "$FX/shims/sudo"
  runb "$h" $m "$FX/blocks/$m-upgrade.zsh" "UNDO SWARMHUD S8 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U"$'\n\n'"INSTALL SWARMHUD S9 ON $U AS $D"$'\n'"ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U" "$FX/$m.f10.log"; rc=$?
  cp "$FX/sudo-ok" "$FX/shims/sudo"
  ok $([ $rc -ne 0 ] && grep -q "STOP: the S9 install did not finish" "$FX/$m.f10.log" && is_s9 && ! grep -qx "role=$R8" "$h/$CONFP" && echo 0 || echo 1) "$m failure: S9 install9 failed (sudo --unblockapp failed) -> STOP; S8 gone, S9 files written with manifest (recoverable by S9 undo), no S8/S9 mix"
  runb "$h" $m "$FX/blocks/$m-undo9.zsh" "UNDO SWARMHUD S9 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U" "$FX/$m.f10u.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m recovery: S9 Undo after the failed install9 -> byte-exact pre-S8 state and firewall"
  rm -rf "$h"
done
ok $([ -z "$(ls -d /tmp/swarmhud-s9.* /tmp/swarmhud-s8.* 2>/dev/null)" ] && echo 0 || echo 1) "no /tmp/swarmhud-s8.* or /tmp/swarmhud-s9.* left behind"
rm -rf "$FX"
echo "S9_UPGRADE_FIXTURE_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S9_UPGRADE_FIXTURES PASS"; else echo "S9_UPGRADE_FIXTURES FAIL"; fi
exit $fail
