# SwarmHUD S9 fleet paste blocks (DRAFTS: nothing has been run on any real Mac)

S9 lets SwarmHUD run on any number of Macs with roles you choose. Blocks are for **AlphaPro, AirHub and AirClient
only**; BotMachine is the build, test and sim host and has no S9 block. Every block fetches its files from BotMachine,
checks the sha256 pins (a mismatch prints `STOP: sha256 mismatch` and changes nothing), then runs them with
`/bin/zsh -f`.

- Pins: `swarmhud-fleet.zsh` `42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983` (S9), `swarmhud-s8-payload.tgz` `76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3`, archived S8
  `tools/fleet/swarmhud-fleet-s8-ada72437.zsh` `ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930` (the S8 script your 7:00 AM S8 blocks pin).
- **Why the archive:** `tools/fleet/swarmhud-fleet.zsh` now holds the S9 modes, so your earlier S8 Undo blocks
  would fail their sha check. The archived copy is byte-identical to the S8 script and read-only.
- **Upgrade S8 to S9** (one block per Mac): checks the live S8 install against its own manifest and stops before any
  change if it is missing or differs; runs the S8 undo with the archived S8 script (phrases `UNDO SWARMHUD S8 ON <MAC>`
  and, if the firewall rule must be restored, `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON <MAC>`); then runs S9
  `install9` with the role chooser. If the S8 undo stops, S9 is not installed. If the S9 install stops, S8 is already
  removed: the Mac is clean (or S9 partly written, which the S9 Undo block removes), never a mix of S8 and S9.
- **Role chooser.** The Run S9 block asks for roles: one or more of `Owner`, `Doctor`, `Witness`,
  comma-separated; one Mac may hold several. Enter keeps the default (first run) or the current roles (re-run).
- **Changing roles** = paste the Run S9 block again (phrase `CHANGE SWARMHUD ROLES ON <MAC> TO <ROLES>`).
- **Undo S9** pops one layer: after a role change it restores the prior roles byte-exact; otherwise it removes S9.
- **Archived S8 Undo** removes an S8 install with the archived S8 script.
- Firewall phrases keep the `S8 NODE` wording on purpose: they name the node binary
  (`swarmhud-s8-net`), are shared by the S8 and S9 modes of the same script, and renaming them would change the
  pinned script and every documented phrase without changing behaviour.

## AlphaPro (S8: node 1 doctor; S9 default roles: Doctor)

**Upgrade S8 to S9 on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
B=$HOME/.local/share/swarmhud-s8
M=$B/.install-manifest
C=$HOME/.config/swarmhud/node-s8.conf
L=$HOME/.local/bin/swarmhud
N=$B/bin/swarmhud-s8-net
S=$B/SHA256SUMS
[[ -f $M ]] || { print -r -- "STOP: SwarmHUD S8 is not installed on AlphaPro (no $M): nothing changed"; exit 1; }
if grep -qx "stage s9" $M; then print -r -- "STOP: this Mac has SwarmHUD S9 installed, not S8: nothing changed"; exit 1; fi
[[ -f $S ]] || { print -r -- "STOP: $S is missing: nothing changed"; exit 1; }
( cd $B && shasum -a 256 -c SHA256SUMS > /dev/null ) || { print -r -- "STOP: installed S8 binaries do not match their SHA256SUMS: nothing changed"; exit 1; }
FC=$(awk -v c="file $C " 'index($0, c) == 1 { print $NF }' $M)
[[ -n $FC && -f $C && $(shasum -a 256 $C | cut -d' ' -f1) == "$FC" ]] || { print -r -- "STOP: $C is missing or differs from the S8 install manifest: nothing changed"; exit 1; }
grep -qx "mac=AlphaPro" $C || { print -r -- "STOP: $C is not the S8 config for AlphaPro: nothing changed"; exit 1; }
grep -qx "node=1" $C && grep -qx "role=doctor" $C || { print -r -- "STOP: $C does not record node 1 role doctor: nothing changed"; exit 1; }
[[ -L $L && $(readlink $L) == "$B/bin/swarmhud" ]] || { print -r -- "STOP: $L is not the S8 symlink: nothing changed"; exit 1; }
if grep -q "^fw " $M; then
  SFW=/usr/libexec/ApplicationFirewall/socketfilterfw
  if [[ -n ${SWARMHUD_FLEET_FIXTURE_FW:-} && $HOME == */tmp/s8fleet_fx/home-* ]]; then SFW=$SWARMHUD_FLEET_FIXTURE_FW; fi
  FWSTATE=$($SFW --listapps 2>&1) || { print -r -- "STOP: could not read the firewall rules: nothing changed"; exit 1; }
  print -r -- "$FWSTATE" | grep -qF " : $N" || { print -r -- "STOP: the firewall rule for $N recorded by the S8 install is missing: nothing changed"; exit 1; }
fi
print -r -- "S8 install on AlphaPro matches its manifest (binaries, node-s8.conf, symlink, firewall rule)"
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s8-ada72437.zsh" "$D/swarmhud-fleet-s8.zsh" < /dev/null
print -r -- "ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930  $D/swarmhud-fleet-s8.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for archived S8 swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s8.zsh" undo AlphaPro || { print -r -- "STOP: the S8 undo did not finish: S9 was not installed; this Mac is still S8 or as the S8 undo left it"; exit 1; }
if [[ -e $HOME/.local/share/swarmhud-s8 ]]; then print -r -- "STOP: S8 files are still present after the S8 undo: S9 was not installed"; exit 1; fi
print -r -- "S8 removed from AlphaPro"
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s8-payload.tgz" "$D/swarmhud-s8-payload.tgz" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: S8 was already removed, this Mac is clean (no S9 written)"; exit 1; }
print -r -- "76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3  $D/swarmhud-s8-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s8-payload.tgz: S8 was already removed, this Mac is clean (no S9 written)"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" install9 AlphaPro "$D/swarmhud-s8-payload.tgz" || { print -r -- "STOP: the S9 install did not finish; S8 was already removed, so run the S9 Undo on AlphaPro block if anything was written, then this block again"; exit 1; }
)
```

Typed approval phrases: `UNDO SWARMHUD S8 ON ALPHAPRO`, then (if the S8 rule must be restored) `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON ALPHAPRO`; roles; `INSTALL SWARMHUD S9 ON ALPHAPRO AS <ROLES>`; then (firewall on, no allow rule yet) `ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON ALPHAPRO`.

**Archived S8 Undo on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s8-ada72437.zsh" "$D/swarmhud-fleet-s8.zsh" < /dev/null
print -r -- "ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930  $D/swarmhud-fleet-s8.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for archived S8 swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s8.zsh" undo AlphaPro || { print -r -- "STOP: the S8 undo did not finish"; exit 1; }
)
```

Typed approval phrase: `UNDO SWARMHUD S8 ON ALPHAPRO` (firewall, if the S8 install added the rule: `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON ALPHAPRO`).

**Run S9 on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s8-payload.tgz" "$D/swarmhud-s8-payload.tgz" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: nothing changed"; exit 1; }
print -r -- "76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3  $D/swarmhud-s8-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s8-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" install9 AlphaPro "$D/swarmhud-s8-payload.tgz"
)
```

Typed approval phrase (first run): `INSTALL SWARMHUD S9 ON ALPHAPRO AS <ROLES>`, e.g. `INSTALL SWARMHUD S9 ON ALPHAPRO AS DOCTOR`.
Firewall (first run, firewall on and no allow rule yet): `ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON ALPHAPRO`.
Re-run (role change): `CHANGE SWARMHUD ROLES ON ALPHAPRO TO <ROLES>`.

**Undo S9 on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" undo9 AlphaPro
)
```

Typed approval phrase: `UNDO SWARMHUD ROLE CHANGE ON ALPHAPRO` (after a role change) or `UNDO SWARMHUD S9 ON ALPHAPRO` (removes S9).
Firewall: `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON ALPHAPRO` (only if the install added or changed the rule).

## AirHub (S8: node 2 witness; S9 default roles: Witness)

**Upgrade S8 to S9 on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
B=$HOME/.local/share/swarmhud-s8
M=$B/.install-manifest
C=$HOME/.config/swarmhud/node-s8.conf
L=$HOME/.local/bin/swarmhud
N=$B/bin/swarmhud-s8-net
S=$B/SHA256SUMS
[[ -f $M ]] || { print -r -- "STOP: SwarmHUD S8 is not installed on AirHub (no $M): nothing changed"; exit 1; }
if grep -qx "stage s9" $M; then print -r -- "STOP: this Mac has SwarmHUD S9 installed, not S8: nothing changed"; exit 1; fi
[[ -f $S ]] || { print -r -- "STOP: $S is missing: nothing changed"; exit 1; }
( cd $B && shasum -a 256 -c SHA256SUMS > /dev/null ) || { print -r -- "STOP: installed S8 binaries do not match their SHA256SUMS: nothing changed"; exit 1; }
FC=$(awk -v c="file $C " 'index($0, c) == 1 { print $NF }' $M)
[[ -n $FC && -f $C && $(shasum -a 256 $C | cut -d' ' -f1) == "$FC" ]] || { print -r -- "STOP: $C is missing or differs from the S8 install manifest: nothing changed"; exit 1; }
grep -qx "mac=AirHub" $C || { print -r -- "STOP: $C is not the S8 config for AirHub: nothing changed"; exit 1; }
grep -qx "node=2" $C && grep -qx "role=witness" $C || { print -r -- "STOP: $C does not record node 2 role witness: nothing changed"; exit 1; }
[[ -L $L && $(readlink $L) == "$B/bin/swarmhud" ]] || { print -r -- "STOP: $L is not the S8 symlink: nothing changed"; exit 1; }
if grep -q "^fw " $M; then
  SFW=/usr/libexec/ApplicationFirewall/socketfilterfw
  if [[ -n ${SWARMHUD_FLEET_FIXTURE_FW:-} && $HOME == */tmp/s8fleet_fx/home-* ]]; then SFW=$SWARMHUD_FLEET_FIXTURE_FW; fi
  FWSTATE=$($SFW --listapps 2>&1) || { print -r -- "STOP: could not read the firewall rules: nothing changed"; exit 1; }
  print -r -- "$FWSTATE" | grep -qF " : $N" || { print -r -- "STOP: the firewall rule for $N recorded by the S8 install is missing: nothing changed"; exit 1; }
fi
print -r -- "S8 install on AirHub matches its manifest (binaries, node-s8.conf, symlink, firewall rule)"
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s8-ada72437.zsh" "$D/swarmhud-fleet-s8.zsh" < /dev/null
print -r -- "ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930  $D/swarmhud-fleet-s8.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for archived S8 swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s8.zsh" undo AirHub || { print -r -- "STOP: the S8 undo did not finish: S9 was not installed; this Mac is still S8 or as the S8 undo left it"; exit 1; }
if [[ -e $HOME/.local/share/swarmhud-s8 ]]; then print -r -- "STOP: S8 files are still present after the S8 undo: S9 was not installed"; exit 1; fi
print -r -- "S8 removed from AirHub"
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s8-payload.tgz" "$D/swarmhud-s8-payload.tgz" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: S8 was already removed, this Mac is clean (no S9 written)"; exit 1; }
print -r -- "76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3  $D/swarmhud-s8-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s8-payload.tgz: S8 was already removed, this Mac is clean (no S9 written)"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" install9 AirHub "$D/swarmhud-s8-payload.tgz" || { print -r -- "STOP: the S9 install did not finish; S8 was already removed, so run the S9 Undo on AirHub block if anything was written, then this block again"; exit 1; }
)
```

Typed approval phrases: `UNDO SWARMHUD S8 ON AIRHUB`, then (if the S8 rule must be restored) `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON AIRHUB`; roles; `INSTALL SWARMHUD S9 ON AIRHUB AS <ROLES>`; then (firewall on, no allow rule yet) `ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON AIRHUB`.

**Archived S8 Undo on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s8-ada72437.zsh" "$D/swarmhud-fleet-s8.zsh" < /dev/null
print -r -- "ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930  $D/swarmhud-fleet-s8.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for archived S8 swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s8.zsh" undo AirHub || { print -r -- "STOP: the S8 undo did not finish"; exit 1; }
)
```

Typed approval phrase: `UNDO SWARMHUD S8 ON AIRHUB` (firewall, if the S8 install added the rule: `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON AIRHUB`).

**Run S9 on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s8-payload.tgz" "$D/swarmhud-s8-payload.tgz" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: nothing changed"; exit 1; }
print -r -- "76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3  $D/swarmhud-s8-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s8-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" install9 AirHub "$D/swarmhud-s8-payload.tgz"
)
```

Typed approval phrase (first run): `INSTALL SWARMHUD S9 ON AIRHUB AS <ROLES>`, e.g. `INSTALL SWARMHUD S9 ON AIRHUB AS WITNESS`.
Firewall (first run, firewall on and no allow rule yet): `ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON AIRHUB`.
Re-run (role change): `CHANGE SWARMHUD ROLES ON AIRHUB TO <ROLES>`.

**Undo S9 on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" undo9 AirHub
)
```

Typed approval phrase: `UNDO SWARMHUD ROLE CHANGE ON AIRHUB` (after a role change) or `UNDO SWARMHUD S9 ON AIRHUB` (removes S9).
Firewall: `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON AIRHUB` (only if the install added or changed the rule).

## AirClient (S8: node 3 owner; S9 default roles: Owner)

**Upgrade S8 to S9 on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
B=$HOME/.local/share/swarmhud-s8
M=$B/.install-manifest
C=$HOME/.config/swarmhud/node-s8.conf
L=$HOME/.local/bin/swarmhud
N=$B/bin/swarmhud-s8-net
S=$B/SHA256SUMS
[[ -f $M ]] || { print -r -- "STOP: SwarmHUD S8 is not installed on AirClient (no $M): nothing changed"; exit 1; }
if grep -qx "stage s9" $M; then print -r -- "STOP: this Mac has SwarmHUD S9 installed, not S8: nothing changed"; exit 1; fi
[[ -f $S ]] || { print -r -- "STOP: $S is missing: nothing changed"; exit 1; }
( cd $B && shasum -a 256 -c SHA256SUMS > /dev/null ) || { print -r -- "STOP: installed S8 binaries do not match their SHA256SUMS: nothing changed"; exit 1; }
FC=$(awk -v c="file $C " 'index($0, c) == 1 { print $NF }' $M)
[[ -n $FC && -f $C && $(shasum -a 256 $C | cut -d' ' -f1) == "$FC" ]] || { print -r -- "STOP: $C is missing or differs from the S8 install manifest: nothing changed"; exit 1; }
grep -qx "mac=AirClient" $C || { print -r -- "STOP: $C is not the S8 config for AirClient: nothing changed"; exit 1; }
grep -qx "node=3" $C && grep -qx "role=owner" $C || { print -r -- "STOP: $C does not record node 3 role owner: nothing changed"; exit 1; }
[[ -L $L && $(readlink $L) == "$B/bin/swarmhud" ]] || { print -r -- "STOP: $L is not the S8 symlink: nothing changed"; exit 1; }
if grep -q "^fw " $M; then
  SFW=/usr/libexec/ApplicationFirewall/socketfilterfw
  if [[ -n ${SWARMHUD_FLEET_FIXTURE_FW:-} && $HOME == */tmp/s8fleet_fx/home-* ]]; then SFW=$SWARMHUD_FLEET_FIXTURE_FW; fi
  FWSTATE=$($SFW --listapps 2>&1) || { print -r -- "STOP: could not read the firewall rules: nothing changed"; exit 1; }
  print -r -- "$FWSTATE" | grep -qF " : $N" || { print -r -- "STOP: the firewall rule for $N recorded by the S8 install is missing: nothing changed"; exit 1; }
fi
print -r -- "S8 install on AirClient matches its manifest (binaries, node-s8.conf, symlink, firewall rule)"
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s8-ada72437.zsh" "$D/swarmhud-fleet-s8.zsh" < /dev/null
print -r -- "ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930  $D/swarmhud-fleet-s8.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for archived S8 swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s8.zsh" undo AirClient || { print -r -- "STOP: the S8 undo did not finish: S9 was not installed; this Mac is still S8 or as the S8 undo left it"; exit 1; }
if [[ -e $HOME/.local/share/swarmhud-s8 ]]; then print -r -- "STOP: S8 files are still present after the S8 undo: S9 was not installed"; exit 1; fi
print -r -- "S8 removed from AirClient"
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s8-payload.tgz" "$D/swarmhud-s8-payload.tgz" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: S8 was already removed, this Mac is clean (no S9 written)"; exit 1; }
print -r -- "76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3  $D/swarmhud-s8-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s8-payload.tgz: S8 was already removed, this Mac is clean (no S9 written)"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" install9 AirClient "$D/swarmhud-s8-payload.tgz" || { print -r -- "STOP: the S9 install did not finish; S8 was already removed, so run the S9 Undo on AirClient block if anything was written, then this block again"; exit 1; }
)
```

Typed approval phrases: `UNDO SWARMHUD S8 ON AIRCLIENT`, then (if the S8 rule must be restored) `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON AIRCLIENT`; roles; `INSTALL SWARMHUD S9 ON AIRCLIENT AS <ROLES>`; then (firewall on, no allow rule yet) `ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON AIRCLIENT`.

**Archived S8 Undo on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s8-ada72437.zsh" "$D/swarmhud-fleet-s8.zsh" < /dev/null
print -r -- "ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930  $D/swarmhud-fleet-s8.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for archived S8 swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s8.zsh" undo AirClient || { print -r -- "STOP: the S8 undo did not finish"; exit 1; }
)
```

Typed approval phrase: `UNDO SWARMHUD S8 ON AIRCLIENT` (firewall, if the S8 install added the rule: `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON AIRCLIENT`).

**Run S9 on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s8-payload.tgz" "$D/swarmhud-s8-payload.tgz" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: nothing changed"; exit 1; }
print -r -- "76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3  $D/swarmhud-s8-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s8-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" install9 AirClient "$D/swarmhud-s8-payload.tgz"
)
```

Typed approval phrase (first run): `INSTALL SWARMHUD S9 ON AIRCLIENT AS <ROLES>`, e.g. `INSTALL SWARMHUD S9 ON AIRCLIENT AS OWNER`.
Firewall (first run, firewall on and no allow rule yet): `ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON AIRCLIENT`.
Re-run (role change): `CHANGE SWARMHUD ROLES ON AIRCLIENT TO <ROLES>`.

**Undo S9 on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s9.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet.zsh" "$D/swarmhud-fleet.zsh" < /dev/null
print -r -- "42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983  $D/swarmhud-fleet.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet.zsh" undo9 AirClient
)
```

Typed approval phrase: `UNDO SWARMHUD ROLE CHANGE ON AIRCLIENT` (after a role change) or `UNDO SWARMHUD S9 ON AIRCLIENT` (removes S9).
Firewall: `REMOVE SWARMHUD S8 NODE FROM FIREWALL ON AIRCLIENT` (only if the install added or changed the rule).

