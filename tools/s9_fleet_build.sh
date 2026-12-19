#!/bin/bash
# S9 (pass 4): render docs/S9_FLEET_PASTE_BLOCKS.md for AlphaPro, AirHub and AirClient only (never BotMachine):
# Upgrade S8->S9, Archived S8 Undo, Run S9 / role change, Undo S9 (12 blocks). Every block starts with
# '( set -e -o pipefail', 'cd ~', 'H=david@botmachine', 'H=$H.local', fetches sha-pinned files with scp ... < /dev/null,
# stops with an explicit STOP message on a sha mismatch, and runs scripts with /bin/zsh -f. No block contains a line
# starting with '#' or an exclamation mark. Pins: current tools/fleet files, the archived S8 script
# tools/fleet/swarmhud-fleet-s8-ada72437.zsh. Drafts only: nothing here contacts any other Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
F=tools/fleet
A8=swarmhud-fleet-s8-ada72437.zsh
SF=$(shasum -a 256 "$F/swarmhud-fleet.zsh" | cut -d' ' -f1)
SP=$(shasum -a 256 "$F/swarmhud-s8-payload.tgz" | cut -d' ' -f1)
SA=$(shasum -a 256 "$F/$A8" | cut -d' ' -f1)
[ "$SA" = ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930 ] || { echo "archived S8 script sha is $SA, expected ada724375e48..." >&2; exit 1; }
R=/Users/Shared/GrokProjects/swarmhud/tools/fleet
DOC=docs/S9_FLEET_PASTE_BLOCKS.md
Q=$(printf '\x60')
BT="$Q$Q$Q"
def() { case "$1" in AlphaPro) echo Doctor;; AirHub) echo Witness;; AirClient) echo Owner;; esac; }
up() { echo "$1" | tr '[:lower:]' '[:upper:]'; }
head_() { local m=$1
  echo "${BT}zsh"
  echo '( set -e -o pipefail'
  echo 'cd ~'
  echo 'H=david@botmachine'
  echo 'H=$H.local'
  echo "K=~/.ssh/David-$m-id_ed25519"
  echo 'D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)'
  echo "trap 'rm -rf \"\$D\"' EXIT"
}
get() { echo "scp -q -i \"\$K\" -o IdentitiesOnly=yes \"\$H:$R/$1\" \"\$D/$2\" < /dev/null"; }
pin() { echo "print -r -- \"$1  \$D/$2\" | shasum -a 256 -c - || { print -r -- \"STOP: sha256 mismatch for $3: nothing changed\"; exit 1; }"; }
tail_() { echo ')'; echo "$BT"; }
manifest_check() { local m=$1 n=$2 r=$3
cat <<EOF
B=\$HOME/.local/share/swarmhud-s8
M=\$B/.install-manifest
C=\$HOME/.config/swarmhud/node-s8.conf
L=\$HOME/.local/bin/swarmhud
N=\$B/bin/swarmhud-s8-net
S=\$B/SHA256SUMS
[[ -f \$M ]] || { print -r -- "STOP: SwarmHUD S8 is not installed on $m (no \$M): nothing changed"; exit 1; }
if grep -qx "stage s9" \$M; then print -r -- "STOP: this Mac has SwarmHUD S9 installed, not S8: nothing changed"; exit 1; fi
[[ -f \$S ]] || { print -r -- "STOP: \$S is missing: nothing changed"; exit 1; }
( cd \$B && shasum -a 256 -c SHA256SUMS > /dev/null ) || { print -r -- "STOP: installed S8 binaries do not match their SHA256SUMS: nothing changed"; exit 1; }
FC=\$(awk -v c="file \$C " 'index(\$0, c) == 1 { print \$NF }' \$M)
[[ -n \$FC && -f \$C && \$(shasum -a 256 \$C | cut -d' ' -f1) == "\$FC" ]] || { print -r -- "STOP: \$C is missing or differs from the S8 install manifest: nothing changed"; exit 1; }
grep -qx "mac=$m" \$C || { print -r -- "STOP: \$C is not the S8 config for $m: nothing changed"; exit 1; }
grep -qx "node=$n" \$C && grep -qx "role=$r" \$C || { print -r -- "STOP: \$C does not record node $n role $r: nothing changed"; exit 1; }
[[ -L \$L && \$(readlink \$L) == "\$B/bin/swarmhud" ]] || { print -r -- "STOP: \$L is not the S8 symlink: nothing changed"; exit 1; }
if grep -q "^fw " \$M; then
  SFW=/usr/libexec/ApplicationFirewall/socketfilterfw
  if [[ -n \${SWARMHUD_FLEET_FIXTURE_FW:-} && \$HOME == */tmp/s8fleet_fx/home-* ]]; then SFW=\$SWARMHUD_FLEET_FIXTURE_FW; fi
  FWSTATE=\$(\$SFW --listapps 2>&1) || { print -r -- "STOP: could not read the firewall rules: nothing changed"; exit 1; }
  print -r -- "\$FWSTATE" | grep -qF " : \$N" || { print -r -- "STOP: the firewall rule for \$N recorded by the S8 install is missing: nothing changed"; exit 1; }
fi
print -r -- "S8 install on $m matches its manifest (binaries, node-s8.conf, symlink, firewall rule)"
EOF
}
block_upgrade() { local m=$1 n=$2 r=$3
  head_ $m
  manifest_check $m $n $r
  get $A8 swarmhud-fleet-s8.zsh
  pin $SA swarmhud-fleet-s8.zsh "archived S8 swarmhud-fleet.zsh"
  echo "/bin/zsh -f \"\$D/swarmhud-fleet-s8.zsh\" undo $m || { print -r -- \"STOP: the S8 undo did not finish: S9 was not installed; this Mac is still S8 or as the S8 undo left it\"; exit 1; }"
  echo "if [[ -e \$HOME/.local/share/swarmhud-s8 ]]; then print -r -- \"STOP: S8 files are still present after the S8 undo: S9 was not installed\"; exit 1; fi"
  echo "print -r -- \"S8 removed from $m\""
  get swarmhud-fleet.zsh swarmhud-fleet.zsh
  get swarmhud-s8-payload.tgz swarmhud-s8-payload.tgz
  echo "print -r -- \"$SF  \$D/swarmhud-fleet.zsh\" | shasum -a 256 -c - || { print -r -- \"STOP: sha256 mismatch for swarmhud-fleet.zsh: S8 was already removed, this Mac is clean (no S9 written)\"; exit 1; }"
  echo "print -r -- \"$SP  \$D/swarmhud-s8-payload.tgz\" | shasum -a 256 -c - || { print -r -- \"STOP: sha256 mismatch for swarmhud-s8-payload.tgz: S8 was already removed, this Mac is clean (no S9 written)\"; exit 1; }"
  echo "/bin/zsh -f \"\$D/swarmhud-fleet.zsh\" install9 $m \"\$D/swarmhud-s8-payload.tgz\" || { print -r -- \"STOP: the S9 install did not finish; S8 was already removed, so run the S9 Undo on $m block if anything was written, then this block again\"; exit 1; }"
  tail_
}
block_archundo() { local m=$1
  head_ $m
  get $A8 swarmhud-fleet-s8.zsh
  pin $SA swarmhud-fleet-s8.zsh "archived S8 swarmhud-fleet.zsh"
  echo "/bin/zsh -f \"\$D/swarmhud-fleet-s8.zsh\" undo $m || { print -r -- \"STOP: the S8 undo did not finish\"; exit 1; }"
  tail_
}
block_s9() { local m=$1 mode=$2
  head_ $m
  get swarmhud-fleet.zsh swarmhud-fleet.zsh
  if [ "$mode" = install9 ]; then get swarmhud-s8-payload.tgz swarmhud-s8-payload.tgz; fi
  pin $SF swarmhud-fleet.zsh "swarmhud-fleet.zsh"
  if [ "$mode" = install9 ]; then pin $SP swarmhud-s8-payload.tgz "swarmhud-s8-payload.tgz"; fi
  if [ "$mode" = install9 ]; then echo "/bin/zsh -f \"\$D/swarmhud-fleet.zsh\" install9 $m \"\$D/swarmhud-s8-payload.tgz\""; else echo "/bin/zsh -f \"\$D/swarmhud-fleet.zsh\" undo9 $m"; fi
  tail_
}
node() { case "$1" in AlphaPro) echo "1 doctor";; AirHub) echo "2 witness";; AirClient) echo "3 owner";; esac; }
{
cat <<EOF
# SwarmHUD S9 fleet paste blocks (DRAFTS: nothing has been run on any real Mac)

S9 lets SwarmHUD run on any number of Macs with roles you choose. Blocks are for **AlphaPro, AirHub and AirClient
only**; BotMachine is the build, test and sim host and has no S9 block. Every block fetches its files from BotMachine,
checks the sha256 pins (a mismatch prints ${Q}STOP: sha256 mismatch${Q} and changes nothing), then runs them with
${Q}/bin/zsh -f${Q}.

- Pins: ${Q}swarmhud-fleet.zsh${Q} ${Q}$SF${Q} (S9), ${Q}swarmhud-s8-payload.tgz${Q} ${Q}$SP${Q}, archived S8
  ${Q}tools/fleet/swarmhud-fleet-s8-ada72437.zsh${Q} ${Q}$SA${Q} (the S8 script your 7:00 AM S8 blocks pin).
- **Why the archive:** ${Q}tools/fleet/swarmhud-fleet.zsh${Q} now holds the S9 modes, so your earlier S8 Undo blocks
  would fail their sha check. The archived copy is byte-identical to the S8 script and read-only.
- **Upgrade S8 to S9** (one block per Mac): checks the live S8 install against its own manifest and stops before any
  change if it is missing or differs; runs the S8 undo with the archived S8 script (phrases ${Q}UNDO SWARMHUD S8 ON <MAC>${Q}
  and, if the firewall rule must be restored, ${Q}REMOVE SWARMHUD S8 NODE FROM FIREWALL ON <MAC>${Q}); then runs S9
  ${Q}install9${Q} with the role chooser. If the S8 undo stops, S9 is not installed. If the S9 install stops, S8 is already
  removed: the Mac is clean (or S9 partly written, which the S9 Undo block removes), never a mix of S8 and S9.
- **Role chooser.** The Run S9 block asks for roles: one or more of ${Q}Owner${Q}, ${Q}Doctor${Q}, ${Q}Witness${Q},
  comma-separated; one Mac may hold several. Enter keeps the default (first run) or the current roles (re-run).
- **Changing roles** = paste the Run S9 block again (phrase ${Q}CHANGE SWARMHUD ROLES ON <MAC> TO <ROLES>${Q}).
- **Undo S9** pops one layer: after a role change it restores the prior roles byte-exact; otherwise it removes S9.
- **Archived S8 Undo** removes an S8 install with the archived S8 script.
- Firewall phrases keep the ${Q}S8 NODE${Q} wording on purpose: they name the node binary
  (${Q}swarmhud-s8-net${Q}), are shared by the S8 and S9 modes of the same script, and renaming them would change the
  pinned script and every documented phrase without changing behaviour.

EOF
for m in AlphaPro AirHub AirClient; do
  U=$(up "$m"); NR=$(node "$m"); N=${NR%% *}; RL=${NR##* }
  echo "## $m (S8: node $N $RL; S9 default roles: $(def "$m"))"
  echo
  echo "**Upgrade S8 to S9 on $m**"
  echo
  block_upgrade "$m" "$N" "$RL"
  echo
  echo "Typed approval phrases: ${Q}UNDO SWARMHUD S8 ON $U${Q}, then (if the S8 rule must be restored) ${Q}REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U${Q}; roles; ${Q}INSTALL SWARMHUD S9 ON $U AS <ROLES>${Q}; then (firewall on, no allow rule yet) ${Q}ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U${Q}."
  echo
  echo "**Archived S8 Undo on $m**"
  echo
  block_archundo "$m"
  echo
  echo "Typed approval phrase: ${Q}UNDO SWARMHUD S8 ON $U${Q} (firewall, if the S8 install added the rule: ${Q}REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U${Q})."
  echo
  echo "**Run S9 on $m**"
  echo
  block_s9 "$m" install9
  echo
  echo "Typed approval phrase (first run): ${Q}INSTALL SWARMHUD S9 ON $U AS <ROLES>${Q}, e.g. ${Q}INSTALL SWARMHUD S9 ON $U AS $(up "$(def "$m")")${Q}."
  echo "Firewall (first run, firewall on and no allow rule yet): ${Q}ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $U${Q}."
  echo "Re-run (role change): ${Q}CHANGE SWARMHUD ROLES ON $U TO <ROLES>${Q}."
  echo
  echo "**Undo S9 on $m**"
  echo
  block_s9 "$m" undo9
  echo
  echo "Typed approval phrase: ${Q}UNDO SWARMHUD ROLE CHANGE ON $U${Q} (after a role change) or ${Q}UNDO SWARMHUD S9 ON $U${Q} (removes S9)."
  echo "Firewall: ${Q}REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $U${Q} (only if the install added or changed the rule)."
  echo
done
} > "$DOC"
echo "s9_doc_sha256=$(shasum -a 256 "$DOC" | cut -d' ' -f1)"
echo "fleet_script_sha256=$SF"
echo "payload_sha256=$SP"
echo "archived_s8_script_sha256=$SA"
