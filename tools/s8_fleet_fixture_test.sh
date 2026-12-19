#!/bin/bash
# S8: lint every zsh paste block in docs/S8_FLEET_PASTE_BLOCKS.md and run each one against isolated fixtures that
# mirror each Mac (AlphaPro, AirHub, AirClient, BotMachine). Nothing contacts any real Mac: scp, scutil and id are
# PATH shims; scp copies from this repo's tools/fleet/. Fixtures live under tmp/s8fleet_fx (removed at the end).
# S8b: sudo and socketfilterfw are fixture shims too (the real sudo and the real socketfilterfw are never run with a
# change; the only real socketfilterfw calls are the read-only ones of the "hook ignored outside the fixtures" check).
# The socketfilterfw shim keeps the firewall in a state file (global=, stealth=, one "app <path> allowed|blocked" line per
# rule); install/undo must leave that file byte-exact and must never turn the firewall or stealth mode off.
# Output: one PASS/FAIL line per check, then FLEET_FIXTURES PASS|FAIL (exit 0 = all passed).
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
DOC=docs/S8_FLEET_PASTE_BLOCKS.md
FX=$ROOT/tmp/s8fleet_fx
rm -rf "$FX"; mkdir -p "$FX/shims" "$FX/blocks" "$FX/tamper" "$FX/fw"
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }

echo "== lint $DOC"
/usr/bin/python3 - "$DOC" "$FX/blocks" "$ROOT/tools/fleet" <<'PY'
import hashlib, os, re, sys
doc, out, fleet = sys.argv[1], sys.argv[2], sys.argv[3]
text = open(doc).read().split("\n")
macs = ["AlphaPro", "AirHub", "AirClient", "BotMachine"]
sha = {f: hashlib.sha256(open(os.path.join(fleet, f), "rb").read()).hexdigest() for f in os.listdir(fleet)}
script = open(os.path.join(fleet, "swarmhud-fleet.zsh")).read()
blocks, i, bad = [], 0, 0
def chk(ok, what):
    global bad
    print(("PASS " if ok else "FAIL ") + what)
    if not ok: bad += 1
while i < len(text):
    if text[i].startswith("```"):
        lang = text[i][3:].strip()
        j = i + 1
        while j < len(text) and not text[j].startswith("```"): j += 1
        k = i - 1
        while k >= 0 and not text[k].strip(): k -= 1
        blocks.append((text[k] if k >= 0 else "", lang, text[i+1:j], j))
        i = j + 1
    else:
        i += 1
chk(len(blocks) == 8, "8 fenced blocks (install + undo for 4 Macs): found %d" % len(blocks))
seen = set()
for head, lang, body, end in blocks:
    m = re.fullmatch(r"\*\*(Run|Undo) on (AlphaPro|AirHub|AirClient|BotMachine)\*\*", head)
    name = head.strip("*") if m else repr(head)
    chk(m is not None, "%s: bold heading **Run on <Mac>** / **Undo on <Mac>**" % name)
    if not m: continue
    act, mac = m.group(1), m.group(2)
    seen.add((act, mac))
    mode = "install" if act == "Run" else "undo"
    b = "\n".join(body)
    chk(lang == "zsh", "%s: zsh fence" % name)
    chk(body[:2] == ["( set -e -o pipefail", "cd ~"], "%s: starts with '( set -e -o pipefail' and 'cd ~'" % name)
    chk(body[-1:] == [")"], "%s: closes with ')'" % name)
    chk("\x21" not in b, "%s: no exclamation mark" % name)
    chk(not any(l.lstrip().startswith("#") for l in body), "%s: no line starting with #" % name)
    hi = [n for n, l in enumerate(body) if l == "H=david@botmachine"]
    hj = [n for n, l in enumerate(body) if l == "H=$H.local"]
    chk(len(hi) == 1 and len(hj) == 1 and hi[0] + 1 == hj[0], "%s: H=david@botmachine then H=$H.local" % name)
    scps = [l for l in body if l.startswith("scp ")]
    want = ["swarmhud-fleet.zsh"] + (["swarmhud-s8-payload.tgz"] if mode == "install" else [])
    got = [re.search(r'"\$H:[^"]*/([^"/]+)"', l).group(1) for l in scps if re.search(r'"\$H:[^"]*/([^"/]+)"', l)]
    chk(got == want and all(l.endswith("< /dev/null") for l in scps), "%s: scp of %s from $H, each with < /dev/null" % (name, "+".join(want)))
    chk(all('"$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/' in l for l in scps), "%s: scp source is david@botmachine.local:tools/fleet" % name)
    if mac != "BotMachine":
        chk(("K=~/.ssh/David-%s-id_ed25519" % mac) in body and all('-i "$K"' in l for l in scps), "%s: scp uses ~/.ssh/David-%s-id_ed25519" % (name, mac))
    pins = dict((p[1], p[0]) for p in re.findall(r'print -r -- "([0-9a-f]{64})  \$D/([^"]+)" \| shasum -a 256 -c -', b))
    chk(sorted(pins) == sorted(want) and all(pins[f] == sha.get(f) for f in want), "%s: sha256 pins match the real files in tools/fleet (%s)" % (name, ", ".join(f + "=" + pins.get(f, "?")[:12] for f in want)))
    run = [n for n, l in enumerate(body) if l.startswith("/bin/zsh -f ")]
    last_pin = max(n for n, l in enumerate(body) if "shasum -a 256 -c -" in l)
    exp = '/bin/zsh -f "$D/swarmhud-fleet.zsh" %s %s' % (mode, mac)
    chk(len(run) == 1 and run[0] > last_pin and body[run[0]].startswith(exp), "%s: runs the fetched script with /bin/zsh -f (%s %s) after the pins" % (name, mode, mac))
    phrase = "%s SWARMHUD S8 ON %s" % ("INSTALL" if mode == "install" else "UNDO", mac.upper())
    after = "\n".join(text[end+1:end+4])
    chk(("Typed approval phrase: `%s`" % phrase) in after and ('approve "%s SWARMHUD S8 ON $UPPER"' % ("INSTALL" if mode == "install" else "UNDO")) in script, "%s: typed-approval phrase '%s' (doc + script)" % (name, phrase))
    after6 = "\n".join(text[end+1:end+7])
    if mac == "BotMachine":
        chk("Firewall: not touched on BotMachine" in after6, "%s: says the firewall is not touched on BotMachine" % name)
    else:
        fp = ("ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON %s" if mode == "install" else "REMOVE SWARMHUD S8 NODE FROM FIREWALL ON %s") % mac.upper()
        chk(("`%s`" % fp) in after6, "%s: own firewall phrase '%s' in the doc" % (name, fp))
    open(os.path.join(out, "%s-%s.zsh" % (mac, mode)), "w").write(b + "\n")
chk(len(seen) == 8, "every Mac has a Run and an Undo block")
full = "\n".join(text)
chk('approve "ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $UPPER"' in script and 'approve "REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $UPPER"' in script, "script: firewall install and undo each have their own typed phrase")
chk(not re.search(r"--set(globalstate|stealthmode|blockall|allowsigned)", script), "script: never uses socketfilterfw --setglobalstate/--setstealthmode/--setblockall/--setallowsigned")
sudo_lines = [l for l in script.split("\n") if re.search(r"\bsudo \$SFW", l) and "print" not in l and not l.lstrip().startswith("#")]
chk(len(sudo_lines) > 0 and all(re.findall(r"sudo \$SFW --(\w+) (\S+)", l) and all(op in ("add", "unblockapp", "remove", "blockapp") and arg.rstrip(";") == "$NODE_BIN" for op, arg in re.findall(r"sudo \$SFW --(\w+) (\S+)", l)) for l in sudo_lines), "script: every sudo call is socketfilterfw --add/--unblockapp/--remove/--blockapp on the node binary only (%d lines)" % len(sudo_lines))
chk(not re.search(r"^\s*[^#]*\bsudo (?!\$SFW)", script, re.M), "script: sudo is used for nothing else")
chk("NODE_BIN=$BASE/bin/swarmhud-s8-net" in script and "SFW=/usr/libexec/ApplicationFirewall/socketfilterfw" in script, "script: node binary is $BASE/bin/swarmhud-s8-net; socketfilterfw at its system path")
chk("Confirmed node mapping: AlphaPro = node 1 Doctor, AirHub = node 2 Witness, AirClient = node 3 Owner" in full and "roposed node mapping" not in full, "doc: confirmed node mapping (no 'proposed')")
chk("each update re-runs the" in full and "com.davidrush.swarmhud.node" in full, "doc: the firewall rule is tied to the binary; each update re-runs the firewall step")
print("LINT_FAILED=%d" % bad)
PY
lint_rc=$?
ok $lint_rc "lint: all format rules"

echo "== shims"
cat > "$FX/shims/scp" <<'EOF'
#!/bin/bash
# fixture scp: copies from the repo's tools/fleet/ (or a tampered copy); checks host, key and stdin
log=$SHIM_LOG; key=""; src=""; dst=""
while [ $# -gt 0 ]; do case "$1" in -q) shift;; -i) key=$2; shift 2;; -o) shift 2;; *) if [ -z "$src" ]; then src=$1; else dst=$1; fi; shift;; esac; done
host=${src%%:*}; path=${src#*:}
[ "$host" = "david@botmachine.local" ] || { echo "scp-shim: bad host $host" >> "$log"; exit 9; }
case "$path" in /Users/Shared/GrokProjects/swarmhud/tools/fleet/*) ;; *) echo "scp-shim: bad path $path" >> "$log"; exit 9;; esac
if [ -n "$key" ]; then [ -f "$key" ] || { echo "scp-shim: missing key $key" >> "$log"; exit 9; }; fi
[ "$(stat -L -f %r /dev/stdin)" = "$(stat -f %r /dev/null)" ] || { echo "scp-shim: stdin is not /dev/null" >> "$log"; exit 9; }
srcdir=$FLEET_SRC; [ "${SCP_TAMPER:-0}" = 1 ] && srcdir=$TAMPER_SRC
cp "$srcdir/$(basename "$path")" "$dst"
echo "scp-shim: $host:$path key=${key:-default} stdin=/dev/null -> $dst" >> "$log"
EOF
cat > "$FX/shims/scutil" <<'EOF'
#!/bin/bash
[ "$1 $2" = "--get LocalHostName" ] && { echo "$FIXTURE_HOST"; exit 0; }
exec /usr/sbin/scutil "$@"
EOF
cat > "$FX/shims/id" <<'EOF'
#!/bin/bash
[ "$1" = "-un" ] && { echo david; exit 0; }
exec /usr/bin/id "$@"
EOF
cat > "$FX/shims/sudo" <<'EOF'
#!/bin/bash
# fixture sudo: only ever runs the fixture socketfilterfw; never the real sudo
echo "sudo-shim: $*" >> "$SUDO_LOG"
[ "$1" = "$SWARMHUD_FLEET_FIXTURE_FW" ] || { echo "sudo-shim: refused $1" >> "$SUDO_LOG"; exit 9; }
shift
SUDO_SHIM_ACTIVE=1 exec "$SWARMHUD_FLEET_FIXTURE_FW" "$@"
EOF
cat > "$FX/shims/socketfilterfw" <<'EOF'
#!/bin/bash
# fixture socketfilterfw: same output lines as the macOS tool; state in $FW_STATE
st=$FW_STATE; log=$FW_LOG; op=${1:-}; p=${2:-}
echo "fw-shim: sudo=${SUDO_SHIM_ACTIVE:-0} $*" >> "$log"
mut() { [ "${SUDO_SHIM_ACTIVE:-0}" = 1 ] || { echo "fw-shim: mutation without sudo: $op" >> "$log"; echo "Must be root to change settings."; exit 9; }; }
has() { grep -qxF "app $p allowed" "$st" || grep -qxF "app $p blocked" "$st"; }
put() { awk -v k="app $p" -v to="$1" '{ if ($0 == k " allowed" || $0 == k " blocked") { if (to != "") print k " " to } else print }' "$st" > "$st.tmp"; cat "$st.tmp" > "$st"; rm -f "$st.tmp"; }
case "$op" in
  --getglobalstate) g=$(sed -n 's/^global=//p' "$st"); if [ "$g" = 0 ]; then echo "Firewall is disabled. (State = 0)"; else echo "Firewall is enabled. (State = $g)"; fi ;;
  --getstealthmode) if [ "$(sed -n 's/^stealth=//p' "$st")" = 1 ]; then echo "Firewall stealth mode is on"; else echo "Firewall stealth mode is off"; fi ;;
  --listapps) echo "Total number of apps = $(grep -c '^app ' "$st") "; i=0
    grep '^app ' "$st" | while IFS= read -r l; do i=$((i+1)); r=${l##* }; a=${l#app }; a=${a% *}; echo "$i : $a "
      if [ "$r" = blocked ]; then echo "             (Block incoming connections)"; else echo "             (Allow incoming connections)"; fi; done ;;
  --add) mut; if has; then echo "The application is already a part of the firewall"; else echo "app $p blocked" >> "$st"; echo "The application at $p added to the firewall"; fi ;;
  --remove) mut; if has; then put ""; echo "The application at $p removed from the firewall"; else echo "The application at $p is not part of the firewall"; fi ;;
  --blockapp) mut; if has; then put blocked; echo "The application at $p is blocked"; else echo "The application at $p is not part of the firewall"; fi ;;
  --unblockapp) mut; if has; then put allowed; echo "The application at $p is permitted"; else echo "The application at $p is not part of the firewall"; fi ;;
  --set*) echo "fw-shim: FORBIDDEN $*" >> "$log"; exit 9 ;;
  *) echo "fw-shim: unknown $*" >> "$log"; exit 9 ;;
esac
EOF
chmod 755 "$FX/shims/"*
SFWX=$FX/shims/socketfilterfw
fwstate() { # $1 name, $2 global, $3 stealth, $4 node rule (none|allowed|blocked), $5 node path -> state file
  local s=$FX/fw/$1.state
  { echo "global=$2"; echo "stealth=$3"; echo "app /usr/sbin/sshd allowed"
    if [ "$4" != none ]; then echo "app $5 $4"; fi
    echo "app /Applications/Ghostty.app blocked"; } > "$s"
  echo "$s"
}
fwok() { # $1 state file, $2 global, $3 stealth: neither changed (never turned off)
  [ "$(sed -n 's/^global=//p' "$1")" = "$2" ] && [ "$(sed -n 's/^stealth=//p' "$1")" = "$3" ]
}
cp "$ROOT/tools/fleet/"* "$FX/tamper/"
printf '\n' >> "$FX/tamper/swarmhud-fleet.zsh"

mkfx() { # $1 Mac -> fixture home mirroring that Mac
  local m=$1 h=$FX/home-$1
  mkdir -p "$h/.ssh" "$h/.oh-my-zsh/custom/plugins/zsh-autosuggestions" "$h/.oh-my-zsh/custom/plugins/zsh-syntax-highlighting" "$h/.oh-my-zsh/custom/themes/powerlevel10k" \
    "$h/.config/fish" "$h/.config/ghostty" "$h/.config/atuin" "$h/.local/bin" "$h/.local/share/pipx" "$h/Library/Keychains" "$h/Library/Preferences"
  printf 'export ZSH="$HOME/.oh-my-zsh"\nZSH_THEME="powerlevel10k/powerlevel10k"\nplugins=(git zsh-autosuggestions zsh-syntax-highlighting)\nsource $ZSH/oh-my-zsh.sh\n[[ -f ~/.p10k.zsh ]] && source ~/.p10k.zsh\nexport PATH="$HOME/.local/bin:$PATH"\n' > "$h/.zshrc"
  printf 'eval "$(/opt/homebrew/bin/brew shellenv)"\n' > "$h/.zprofile"
  printf 'typeset -g POWERLEVEL9K_MODE=nerdfont-v3\n' > "$h/.p10k.zsh"
  printf 'echo oh-my-zsh fixture stub\n' > "$h/.oh-my-zsh/oh-my-zsh.sh"
  printf 'set -g fish_greeting\n' > "$h/.config/fish/config.fish"
  printf 'font-family = MesloLGS Nerd Font\n' > "$h/.config/ghostty/config"
  printf '#!/bin/sh\necho pipx-installed tool fixture\n' > "$h/.local/bin/pipx-tool"; chmod 755 "$h/.local/bin/pipx-tool"
  printf 'FIXTURE login keychain placeholder (never a real keychain)\n' > "$h/Library/Keychains/login.keychain-db"
  for k in AlphaPro AirHub AirClient; do printf 'ssh-ed25519 FIXTUREPUBLICKEY%s david@%s\n' "$k" "$k"; done > "$h/.ssh/admin_authorized_keys"
  printf 'Host botmachine botmachine.local\n  User david\n' > "$h/.ssh/config"
  printf 'botmachine.local ssh-ed25519 FIXTUREHOSTKEY\n' > "$h/.ssh/known_hosts"
  if [ "$m" = BotMachine ]; then
    cp "$h/.ssh/admin_authorized_keys" "$h/.ssh/authorized_keys"
  else
    printf 'FIXTURE PRIVATE KEY PLACEHOLDER for David-%s (not a key)\n' "$m" > "$h/.ssh/David-$m-id_ed25519"
    printf 'ssh-ed25519 FIXTUREPUBLICKEY%s david@%s\n' "$m" "$m" > "$h/.ssh/David-$m-id_ed25519.pub"
  fi
  chmod 700 "$h/.ssh"; chmod 600 "$h/.ssh/"*
  find "$h" -exec touch -h -t 202612010000 {} +
  echo "$h"
}
snap() { # stable listing: path, type, mode, size, sha / link target (mtimes excluded)
  (cd "$1" && find . -mindepth 1 | LC_ALL=C sort | while IFS= read -r p; do
    if [ -L "$p" ]; then echo "L $p -> $(readlink "$p")"
    elif [ -d "$p" ]; then echo "D $p $(stat -f %Lp "$p")"
    else echo "F $p $(stat -f %Lp "$p") $(shasum -a 256 "$p" | cut -d' ' -f1)"; fi
  done)
}
tmpcount() { ls -d /tmp/swarmhud-s8.* 2>/dev/null | wc -l | tr -d ' '; }
runb() { # $1 home, $2 host name, $3 block file, $4 stdin text, $5 log -> exit code
  local h=$1
  ( cd "$h" && printf '%s\n' "$4" | env -i HOME="$h" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" \
      FIXTURE_HOST="$2" FLEET_SRC="$ROOT/tools/fleet" TAMPER_SRC="$FX/tamper" SHIM_LOG="$FX/shim.log" SCP_TAMPER="${SCP_TAMPER:-0}" \
      SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FW_STATE" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
      /bin/zsh -f -c "$(cat "$3")" > "$5" 2>&1 )
}
shasum_of() { shasum -a 256 "$1" | cut -d' ' -f1; }
SIGNED=$FX/signed; mkdir -p "$SIGNED"
# S10 Pass 3: target/release/swarmhud now carries the S10 fleet CLI, so the reference is the frozen S9 payload swarmhud.
tar -xOzf "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" swarmhud-s8/bin/swarmhud > "$SIGNED/swarmhud"; codesign -dv "$SIGNED/swarmhud" 2>&1 | grep -qx "Identifier=com.davidrush.swarmhud.node" || echo "-- reference swarmhud is not signed com.davidrush.swarmhud.node"
NB=.local/share/swarmhud-s8/bin/swarmhud-s8-net
fwlogs() { : > "$FX/fw.log"; : > "$FX/sudo.log"; }
cnt() { grep -c -- "$1" "$2" 2>/dev/null | tr -d ' '; }
FW_STATE=$FX/fw/unused.state

T0=$(tmpcount)
for m in AlphaPro AirHub AirClient BotMachine; do
  echo "== fixture $m (firewall on, stealth on, no rule for the node binary)"
  U=$(echo "$m" | tr '[:lower:]' '[:upper:]')
  h=$(mkfx "$m"); host=$m
  IB=$FX/blocks/$m-install.zsh; UB=$FX/blocks/$m-undo.zsh; L=$FX/$m
  IP="INSTALL SWARMHUD S8 ON $U"; FP="ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U"
  UP="UNDO SWARMHUD S8 ON $U"; RP="REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U"
  FW_STATE=$(fwstate "$m-main" 1 1 none "$h/$NB"); cp "$FW_STATE" "$FW_STATE.orig"; fwlogs
  S0=$(snap "$h")
  runb "$h" "$host" "$IB" "install it please" "$L.wrong.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "approval phrase did not match: nothing changed" "$L.wrong.log" && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m install, wrong phrase: aborted (exit $rc), fixture and firewall unchanged"
  SCP_TAMPER=1 runb "$h" "$host" "$IB" "$IP" "$L.tamper.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "FAILED" "$L.tamper.log" && ! grep -qE '(^|> )approved$' "$L.tamper.log" && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "$m install, tampered download: sha256 pin stopped it before the installer ran (exit $rc), fixture unchanged"
  other=AirHub; [ "$m" = AirHub ] && other=AlphaPro
  runb "$h" "$other" "$IB" "$IP" "$L.host.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "not $m: nothing changed" "$L.host.log" && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "$m install on a Mac named $other: refused (exit $rc), fixture unchanged"
  if [ "$m" != BotMachine ]; then
    runb "$h" "$host" "$IB" "$IP"$'\n'"allow it" "$L.fwwrong.log"; rc=$?
    ok $([ $rc -ne 0 ] && grep -q "Firewall is enabled. (State = 1) / Firewall stealth mode is on" "$L.fwwrong.log" && grep -q "firewall approval phrase did not match: nothing changed" "$L.fwwrong.log" && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && [ ! -s "$FX/sudo.log" ] && echo 0 || echo 1) "$m install, right install phrase + wrong firewall phrase: refused (exit $rc) after showing the firewall state; fixture and firewall byte-exact, sudo never run"
  fi
  runb "$h" "$host" "$IB" "$IP"$'\n'"$FP" "$L.install.log"; rc=$?
  S1=$(snap "$h")
  added=$(diff <(echo "$S0") <(echo "$S1") | grep '^>' | grep -vE '^> [DFL] \./\.local/share/swarmhud-s8(/| |$)|^> [DFL] \./\.config/swarmhud(/| |$)|^> L \./\.local/bin/swarmhud -> ' | wc -l | tr -d ' ')
  removed=$(diff <(echo "$S0") <(echo "$S1") | grep -c '^<')
  same=0
  for f in .zshrc .zprofile .p10k.zsh .ssh/config .ssh/admin_authorized_keys Library/Keychains/login.keychain-db .local/bin/pipx-tool; do [ "$(echo "$S0" | grep " ./$f ")" = "$(echo "$S1" | grep " ./$f ")" ] || same=1; done
  conf=$h/.config/swarmhud/node-s8.conf
  diff <(echo "$S0") <(echo "$S1") > "$L.install.diff"; [ "$added$removed$same" = 000 ] || { echo "-- unexpected changes:"; grep -vE '^> [DFL] \./\.local/share/swarmhud-s8(/| |$)|^> [DFL] \./\.config/swarmhud(/| |$)|^> L \./\.local/bin/swarmhud -> ' "$L.install.diff" | head -8; }
  ok $([ $rc -eq 0 ] && grep -qE '(^|> )approved$' "$L.install.log" && [ "$added" = 0 ] && [ "$removed" = 0 ] && [ $same = 0 ] && echo 0 || echo 1) "$m install, exact phrase (added_other=$added removed=$removed protected_changed=$same): exit $rc; only ~/.local/share/swarmhud-s8, ~/.config/swarmhud, ~/.local/bin/swarmhud added; .zshrc/.ssh/keychain/pipx untouched"
  ok $([ "$(readlink "$h/.local/bin/swarmhud")" = "$h/.local/share/swarmhud-s8/bin/swarmhud" ] && grep -q "^mac=$m$" "$conf" && grep -q "^hud_f2=OFF$" "$conf" && (cd "$h/.local/share/swarmhud-s8" && shasum -a 256 -c SHA256SUMS >/dev/null) && [ "$(shasum_of "$h/.local/share/swarmhud-s8/bin/swarmhud")" = "$(shasum_of "$SIGNED/swarmhud")" ] && echo 0 || echo 1) "$m install result: symlink, node conf ($(grep -E '^(node|role)=' "$conf" | tr '\n' ' ')), binaries match SHA256SUMS and target/release signed with com.davidrush.swarmhud.node"
  sid=$(codesign -dv "$h/$NB" 2>&1 | sed -n 's/^Identifier=//p')
  ok $(codesign --verify --strict "$h/$NB" 2>/dev/null && [ "$sid" = com.davidrush.swarmhud.node ] && echo 0 || echo 1) "$m installed node binary: codesign --verify --strict ok, Identifier=$sid"
  if [ "$m" != BotMachine ]; then
    exp=$( { sed '$d' "$FW_STATE.orig"; echo "app $h/$NB allowed"; tail -1 "$FW_STATE.orig"; } )
    exp2=$( { cat "$FW_STATE.orig"; echo "app $h/$NB allowed"; } )
    got=$(cat "$FW_STATE")
    ok $( ( [ "$got" = "$exp2" ] || [ "$got" = "$exp" ] ) && fwok "$FW_STATE" 1 1 && [ "$(wc -l < "$FX/sudo.log" | tr -d ' ')" = 2 ] && grep -qxF "sudo-shim: $SFWX --add $h/$NB" "$FX/sudo.log" && grep -qxF "sudo-shim: $SFWX --unblockapp $h/$NB" "$FX/sudo.log" && grep -qxF "fw $h/$NB none" "$h/.local/share/swarmhud-s8/.install-manifest" && grep -q "re-runs this step" "$L.install.log" && echo 0 || echo 1) "$m firewall on, no prior rule: manifest recorded 'none' first; sudo socketfilterfw --add + --unblockapp on the node binary only ($(wc -l < "$FX/sudo.log" | tr -d ' ') sudo calls); firewall + stealth still on"
  fi
  runb "$h" "$host" "$IB" "$IP"$'\n'"$FP" "$L.again.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "already installed" "$L.again.log" && [ "$(snap "$h")" = "$S1" ] && echo 0 || echo 1) "$m install again: refused (already installed), nothing changed"
  cp "$FW_STATE" "$FW_STATE.installed"
  runb "$h" "$host" "$UB" "UNDO IT" "$L.undowrong.log"; rc=$?
  ok $([ $rc -ne 0 ] && grep -q "approval phrase did not match" "$L.undowrong.log" && [ "$(snap "$h")" = "$S1" ] && cmp -s "$FW_STATE" "$FW_STATE.installed" && echo 0 || echo 1) "$m undo, wrong phrase: aborted (exit $rc), install and firewall left as is"
  if [ "$m" != BotMachine ]; then
    runb "$h" "$host" "$UB" "$UP"$'\n'"remove it" "$L.undofwwrong.log"; rc=$?
    ok $([ $rc -ne 0 ] && grep -q "firewall undo phrase did not match: nothing changed" "$L.undofwwrong.log" && [ "$(snap "$h")" = "$S1" ] && cmp -s "$FW_STATE" "$FW_STATE.installed" && echo 0 || echo 1) "$m undo, right undo phrase + wrong firewall phrase: refused (exit $rc), install and firewall left as is"
  fi
  runb "$h" "$host" "$UB" "$UP"$'\n'"$RP" "$L.undo.log"; rc=$?
  ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && echo 0 || echo 1) "$m undo, exact phrase: exit $rc; fixture byte-identical to before the install"
  if [ "$m" != BotMachine ]; then
    ok $(cmp -s "$FW_STATE" "$FW_STATE.orig" && fwok "$FW_STATE" 1 1 && grep -qxF "sudo-shim: $SFWX --remove $h/$NB" "$FX/sudo.log" && echo 0 || echo 1) "$m undo: sudo socketfilterfw --remove on the node binary; firewall state file byte-exact ($(shasum_of "$FW_STATE" | cut -c1-12) = $(shasum_of "$FW_STATE.orig" | cut -c1-12)); firewall + stealth still on"
  fi
  runb "$h" "$host" "$UB" "$UP"$'\n'"$RP" "$L.undo2.log"; rc=$?
  ok $([ $rc -eq 0 ] && grep -q "nothing to undo" "$L.undo2.log" && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m undo again: nothing to undo, unchanged"
  if [ "$m" = BotMachine ]; then
    ok $([ ! -s "$FX/fw.log" ] && [ ! -s "$FX/sudo.log" ] && grep -q "not touched on BotMachine" "$L.install.log" && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "BotMachine: the firewall is never read or touched (socketfilterfw calls=$(wc -l < "$FX/fw.log" | tr -d ' '), sudo calls=$(wc -l < "$FX/sudo.log" | tr -d ' '))"
  else
    ok $([ "$(cnt 'FORBIDDEN\|mutation without sudo\|unknown' "$FX/fw.log")" = 0 ] && [ "$(cnt refused "$FX/sudo.log")" = 0 ] && echo 0 || echo 1) "$m: no forbidden socketfilterfw option, no change without sudo, sudo used only for socketfilterfw"
  fi
done

echo "== firewall cases on the real Mac fixtures: off, existing blocked rule, existing allowed rule"
for m in AlphaPro AirHub AirClient; do
  U=$(echo "$m" | tr '[:lower:]' '[:upper:]')
  IP="INSTALL SWARMHUD S8 ON $U"; FP="ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U"
  UP="UNDO SWARMHUD S8 ON $U"; RP="REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U"
  for c in off blocked allowed; do
    rm -rf "$FX/home-$m"; h=$(mkfx "$m"); L=$FX/$m-$c
    if [ $c = off ]; then FW_STATE=$(fwstate "$m-$c" 0 0 none "$h/$NB"); g=0; sm=0; else FW_STATE=$(fwstate "$m-$c" 1 1 $c "$h/$NB"); g=1; sm=1; fi
    cp "$FW_STATE" "$FW_STATE.orig"; fwlogs; S0=$(snap "$h")
    runb "$h" "$m" "$FX/blocks/$m-install.zsh" "$IP"$'\n'"$FP" "$L.install.log"; rc=$?
    case $c in
      off) ok $([ $rc -eq 0 ] && grep -q "Firewall is disabled. (State = 0)" "$L.install.log" && grep -q "Application Firewall is off, so the firewall step was skipped" "$L.install.log" && ! grep -q "^Type exactly:  ALLOW" "$L.install.log" && [ ! -s "$FX/sudo.log" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && fwok "$FW_STATE" 0 0 && grep -qx "fwskip off off" "$h/.local/share/swarmhud-s8/.install-manifest" && echo 0 || echo 1) "$m firewall OFF: install shows it, says it was skipped, no firewall phrase, sudo never run, firewall state byte-exact (still off; this script never turns it on or off)" ;;
      blocked) ok $([ $rc -eq 0 ] && grep -qxF "fw $h/$NB blocked" "$h/.local/share/swarmhud-s8/.install-manifest" && [ "$(wc -l < "$FX/sudo.log" | tr -d ' ')" = 1 ] && grep -qxF "sudo-shim: $SFWX --unblockapp $h/$NB" "$FX/sudo.log" && grep -qxF "app $h/$NB allowed" "$FW_STATE" && [ "$(wc -l < "$FW_STATE")" = "$(wc -l < "$FW_STATE.orig")" ] && fwok "$FW_STATE" 1 1 && echo 0 || echo 1) "$m firewall ON, existing BLOCKED rule: manifest recorded 'blocked'; one sudo --unblockapp (no --add); rule now allowed in place; firewall + stealth on" ;;
      allowed) ok $([ $rc -eq 0 ] && grep -qxF "fw $h/$NB allowed" "$h/.local/share/swarmhud-s8/.install-manifest" && grep -q "was already allowed; nothing changed" "$L.install.log" && ! grep -q "^Type exactly:  ALLOW" "$L.install.log" && [ ! -s "$FX/sudo.log" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m firewall ON, existing ALLOWED rule: manifest recorded 'allowed'; already allowed, so no firewall phrase and no sudo; state byte-exact" ;;
    esac
    runb "$h" "$m" "$FX/blocks/$m-undo.zsh" "$UP"$'\n'"$RP" "$L.undo.log"; rc=$?
    case $c in
      off) ok $([ $rc -eq 0 ] && grep -q "was off at install" "$L.undo.log" && [ ! -s "$FX/sudo.log" ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m firewall OFF undo: skipped and says so; fixture and firewall state byte-exact" ;;
      blocked) ok $([ $rc -eq 0 ] && grep -qxF "sudo-shim: $SFWX --blockapp $h/$NB" "$FX/sudo.log" && ! grep -q -- "--remove" "$FX/sudo.log" && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && fwok "$FW_STATE" 1 1 && echo 0 || echo 1) "$m firewall ON, existing BLOCKED rule undo: own phrase, sudo --blockapp restores 'blocked'; fixture and firewall state byte-exact" ;;
      allowed) ok $([ $rc -eq 0 ] && grep -q "already its prior state (allowed): firewall step skipped" "$L.undo.log" && ! grep -q "^Type exactly:  REMOVE" "$L.undo.log" && [ ! -s "$FX/sudo.log" ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m firewall ON, existing ALLOWED rule undo: rule left allowed (its prior state), no sudo; fixture and firewall state byte-exact" ;;
    esac
    ok $([ "$(cnt 'FORBIDDEN\|mutation without sudo\|unknown' "$FX/fw.log")" = 0 ] && [ "$(cnt refused "$FX/sudo.log")" = 0 ] && echo 0 || echo 1) "$m firewall $c: no forbidden socketfilterfw option, no change without sudo"
  done
done

echo "== firewall: sudo fails mid-install (wrong password), then undo restores"
m=AirHub; U=AIRHUB; rm -rf "$FX/home-$m"; h=$(mkfx "$m"); L=$FX/$m-sudofail
FW_STATE=$(fwstate "$m-sudofail" 1 1 none "$h/$NB"); cp "$FW_STATE" "$FW_STATE.orig"; fwlogs; S0=$(snap "$h")
printf '#!/bin/bash\necho "sudo-shim: $*" >> "$SUDO_LOG"\nfor a in "$@"; do [ "$a" = --unblockapp ] && { echo "Sorry, try again." >&2; exit 1; }; done\nshift; SUDO_SHIM_ACTIVE=1 exec "$SWARMHUD_FLEET_FIXTURE_FW" "$@"\n' > "$FX/sudo-fail"; chmod 755 "$FX/sudo-fail"
cp "$FX/shims/sudo" "$FX/sudo-ok"; cp "$FX/sudo-fail" "$FX/shims/sudo"
runb "$h" "$m" "$FX/blocks/$m-install.zsh" "INSTALL SWARMHUD S8 ON $U"$'\n'"ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U" "$L.install.log"; rc=$?
cp "$FX/sudo-ok" "$FX/shims/sudo"
ok $([ $rc -ne 0 ] && grep -qxF "fw $h/$NB none" "$h/.local/share/swarmhud-s8/.install-manifest" && fwok "$FW_STATE" 1 1 && echo 0 || echo 1) "$m sudo --unblockapp failed: install stopped (exit $rc) with the prior rule already in the manifest"
runb "$h" "$m" "$FX/blocks/$m-undo.zsh" "UNDO SWARMHUD S8 ON $U"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U" "$L.undo.log"; rc=$?
ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "$m undo after the failed sudo: removes the half-added rule; fixture and firewall state byte-exact"

echo "== fixture hook ignored outside the fixture homes (real socketfilterfw read-only; wrong phrase, nothing changes)"
NH=$FX/nothome/david; mkdir -p "$NH"; fwlogs
( cd "$NH" && printf 'no\n' | env -i HOME="$NH" USER=david LOGNAME=david TMPDIR=/tmp PATH="$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin" FIXTURE_HOST=AlphaPro \
    SWARMHUD_FLEET_FIXTURE_FW="$SFWX" FW_STATE="$FX/fw/none.state" FW_LOG="$FX/fw.log" SUDO_LOG="$FX/sudo.log" \
    /bin/zsh -f "$ROOT/tools/fleet/swarmhud-fleet.zsh" install AlphaPro "$ROOT/tools/fleet/swarmhud-s8-payload.tgz" > "$FX/hook.log" 2>&1 ); rc=$?
ok $([ $rc -ne 0 ] && [ ! -s "$FX/fw.log" ] && [ ! -s "$FX/sudo.log" ] && grep -q "approval phrase did not match: nothing changed" "$FX/hook.log" && [ -z "$(ls -A "$NH")" ] && echo 0 || echo 1) "SWARMHUD_FLEET_FIXTURE_FW is ignored when HOME is not a fixture home (shim calls=$(wc -l < "$FX/fw.log" | tr -d ' ')); the real firewall was only read: $(grep -m1 'firewall     Firewall' "$FX/hook.log" | sed 's/^ *firewall *//')"

echo "== edge fixture: AirClient with an existing ~/.config/swarmhud/node-s8.conf and ~/.local/bin/swarmhud"
rm -rf "$FX/home-AirClient"; h=$(mkfx AirClient); mv "$h" "$FX/home-AirClient-pre"; h=$FX/home-AirClient-pre
FW_STATE=$(fwstate AirClient-pre 1 1 none "$h/$NB"); cp "$FW_STATE" "$FW_STATE.orig"
mkdir -p "$h/.config/swarmhud"; printf 'old conf\n' > "$h/.config/swarmhud/node-s8.conf"; printf '#!/bin/sh\necho old\n' > "$h/.local/bin/swarmhud"; chmod 755 "$h/.local/bin/swarmhud"
S0=$(snap "$h")
runb "$h" AirClient "$FX/blocks/AirClient-install.zsh" "INSTALL SWARMHUD S8 ON AIRCLIENT"$'\n'"ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON AIRCLIENT" "$FX/pre.install.log"; rc=$?
ok $([ $rc -eq 0 ] && [ -f "$h/.local/share/swarmhud-s8-backup/node-s8.conf" ] && [ -f "$h/.local/share/swarmhud-s8-backup/swarmhud" ] && echo 0 || echo 1) "edge install: existing conf and swarmhud moved to ~/.local/share/swarmhud-s8-backup"
runb "$h" AirClient "$FX/blocks/AirClient-undo.zsh" "UNDO SWARMHUD S8 ON AIRCLIENT"$'\n'"REMOVE SWARMHUD S8 NODE FROM FIREWALL ON AIRCLIENT" "$FX/pre.undo.log"; rc=$?
ok $([ $rc -eq 0 ] && [ "$(snap "$h")" = "$S0" ] && cmp -s "$FW_STATE" "$FW_STATE.orig" && echo 0 || echo 1) "edge undo: originals restored, fixture and firewall state byte-identical"

ok $([ "$(tmpcount)" = "$T0" ] && echo 0 || echo 1) "no /tmp/swarmhud-s8.* download folder left behind ($(tmpcount) now, $T0 before)"
ok $(grep -q "stdin is not\|bad host\|bad path\|missing key" "$FX/shim.log" && echo 1 || echo 0) "scp shim: every fetch used david@botmachine.local, tools/fleet, the Mac's key, stdin /dev/null ($(grep -c 'scp-shim: david' "$FX/shim.log") fetches)"
rm -rf "$FX"
echo "FLEET_FIXTURE_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "FLEET_FIXTURES PASS"; else echo "FLEET_FIXTURES FAIL"; fi
exit $fail
