# SwarmHUD S10 fleet paste blocks (DRAFTS, S10 Pass 21.1: Multi-View GPU HUD + Smart Least-Loaded Routing, Signed Fleet Telemetry, Option C, right-pane HUD clipping polish)

**DRAFTS: nothing here has been run on any real Mac.** Pass 12: Keychain CDHash re-provisioning + firewall rule refresh on update, plus non-loopback enrolled-peer allowlist for `/swarm/status` (fixes real-Mac `Connection reset by peer`), in-place consolidated Update + peer-table refresh block at top, distinct S10 signing ID (`com.davidrush.swarmhud.s10.node`), and simple `[y/n]` prompts.

AlphaPro, AirHub and AirClient only; there is no BotMachine block (BotMachine is the build, test and sim host and the
script refuses it). Paste the single **Update SwarmHUD S10 fleet** block (if S10 is already installed) or **Install
SwarmHUD S10 fleet** block (from S9) in Ghostty on **AlphaPro** as david. It fetches SHA-pinned files from
david@botmachine.local and drives AirHub (airhub.local) and AirClient (airclient.local)
over ~/.ssh/David-AlphaPro-id_ed25519.

Pins: tools/fleet/swarmhud-fleet-s10.zsh sha256 `eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482`; tools/fleet/swarmhud-s10-payload.tgz sha256 `d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69`;
runtimes/s10-engine-bundle/s10-engine-bundle.sha256 sha256 `3d71fcaf4567cc453103b551be1a0c792d37d5267bb715130de870f401d00457`.
The frozen S9 files are not fetched, used or changed.

## Recommended: Consolidated Fleet Blocks (run on AirClient over Wi-Fi, or on AlphaPro)

**Pass 16: paste these on any one of AlphaPro, AirHub, or AirClient.** Each block detects which Mac it is on from its LocalHostName, uses that Mac's own `~/.ssh/David-<Mac>-id_ed25519` key, and fetches from david@botmachine.local with `-o BatchMode=yes` (it stops instead of prompting).

**Update SwarmHUD S10 fleet on any Mac**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
LH=$(scutil --get LocalHostName 2>/dev/null || hostname -s)
MAC=
case ${(L)LH} in
  alphapro*) MAC=AlphaPro ;;
  airhub*) MAC=AirHub ;;
  airclient*) MAC=AirClient ;;
esac
[[ -n $MAC ]] || { print -r -- "STOP: this Mac is $LH, not AlphaPro, AirHub, or AirClient: nothing changed"; exit 1; }
K=~/.ssh/David-$MAC-id_ed25519
[[ -f $K ]] || { print -r -- "STOP: SSH key $K not found on $MAC: nothing changed"; exit 1; }
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-update "$MAC" "$D/swarmhud-s10-payload.tgz"
)
```

Confirm Proceed? [y/n] with y. Use this if S10 is already installed. Updates swarmhud + swarmhud-s10-net in place on AlphaPro, AirHub, and AirClient (SHA + codesign verified, S10 firewall rule refreshed with sudo, S9 rule kept), cleans old CDHash-bound Keychain items and re-provisions fresh P-256 sealed fleet keys + live TB4/ETH/Wi-Fi fleet-s10-peers.txt (verifying 3/3 matching key-mac), and leaves S9, the 3.0 GB MLX engine, engine-s10.conf, and remote-admin-s10.conf untouched. Rolls back byte-exact on any failure.

**Undo SwarmHUD S10 fleet update on any Mac**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
LH=$(scutil --get LocalHostName 2>/dev/null || hostname -s)
MAC=
case ${(L)LH} in
  alphapro*) MAC=AlphaPro ;;
  airhub*) MAC=AirHub ;;
  airclient*) MAC=AirClient ;;
esac
[[ -n $MAC ]] || { print -r -- "STOP: this Mac is $LH, not AlphaPro, AirHub, or AirClient: nothing changed"; exit 1; }
K=~/.ssh/David-$MAC-id_ed25519
[[ -f $K ]] || { print -r -- "STOP: SSH key $K not found on $MAC: nothing changed"; exit 1; }
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-undo-update "$MAC"
)
```

Confirm Proceed? [y/n] with y. Restores the exact pre-update S10 binaries, firewall rules, and peer table across AlphaPro, AirHub, and AirClient.

**Install SwarmHUD S10 fleet on any Mac**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
LH=$(scutil --get LocalHostName 2>/dev/null || hostname -s)
MAC=
case ${(L)LH} in
  alphapro*) MAC=AlphaPro ;;
  airhub*) MAC=AirHub ;;
  airclient*) MAC=AirClient ;;
esac
[[ -n $MAC ]] || { print -r -- "STOP: this Mac is $LH, not AlphaPro, AirHub, or AirClient: nothing changed"; exit 1; }
K=~/.ssh/David-$MAC-id_ed25519
[[ -f $K ]] || { print -r -- "STOP: SSH key $K not found on $MAC: nothing changed"; exit 1; }
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes "$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" "$D/s10-engine-bundle.sha256" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
print -r -- "3d71fcaf4567cc453103b551be1a0c792d37d5267bb715130de870f401d00457  $D/s10-engine-bundle.sha256" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for s10-engine-bundle.sha256: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-install "$MAC" "$D/swarmhud-s10-payload.tgz" "$D/s10-engine-bundle.sha256"
)
```

Confirm Proceed? [y/n] with y. Use this from S9. Enter sudo password when prompted on each Mac for the firewall rule, and login password when prompted to unlock Keychain over ssh -tt. After the AirClient engine installs, answer [y/n] for optional remote management on AirClient.

**Undo SwarmHUD S10 fleet on any Mac**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
LH=$(scutil --get LocalHostName 2>/dev/null || hostname -s)
MAC=
case ${(L)LH} in
  alphapro*) MAC=AlphaPro ;;
  airhub*) MAC=AirHub ;;
  airclient*) MAC=AirClient ;;
esac
[[ -n $MAC ]] || { print -r -- "STOP: this Mac is $LH, not AlphaPro, AirHub, or AirClient: nothing changed"; exit 1; }
K=~/.ssh/David-$MAC-id_ed25519
[[ -f $K ]] || { print -r -- "STOP: SSH key $K not found on $MAC: nothing changed"; exit 1; }
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-undo "$MAC"
)
```

Confirm Proceed? [y/n] with y. Reverses engine, remote management, provisioning, and S10 -> S9 + firewall rules across AirClient, AirHub, and AlphaPro back to the exact 9:50 AM S9 state.

## Recommended: Optional GUI LaunchAgent Auto-Start (no sudo, no binary/Keychain change)

Installs `~/Library/LaunchAgents/com.davidrush.swarmhud.node.plist` (LimitLoadToSessionType=Aqua) across all 3 Macs so `swarmhud-s10-net serve` runs automatically in your logged-in GUI session (Keychain already unlocked; no SSH tabs needed). Swap `AirClient` for `AlphaPro` or `AirHub` if run from another Mac.

**Enable SwarmHUD S10 Auto-Start on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-autostart-install AirClient
)
```

Confirm Proceed? [y/n] with y. No sudo and no binary/Keychain changes; loads com.davidrush.swarmhud.node in gui/<uid> on all 3 Macs and verifies status (rolls back automatically on any failure).

**Check SwarmHUD S10 Auto-Start status on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-autostart-status AirClient
)
```

Read-only status check across AlphaPro, AirHub, and AirClient (no [y/n] prompt; reports plist, plutil, loaded, pid).

**Undo SwarmHUD S10 Auto-Start on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-autostart-undo AirClient
)
```

Confirm Proceed? [y/n] with y. Unloads and removes com.davidrush.swarmhud.node.plist and launchd logs across all 3 Macs; leaves S9, S10 binaries, Keychain, peer table, engine, and confs untouched.

**Update SwarmHUD S10 fleet on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-update AirClient "$D/swarmhud-s10-payload.tgz"
)
```

Confirm Proceed? [y/n] with y. Runs on AirClient over Wi-Fi using ~/.ssh/David-AirClient-id_ed25519 to update AirClient (local), AlphaPro (alphapro.local), and AirHub (airhub.local): refreshes S10 firewall rules (S9 kept), cleans old Keychain items and re-provisions fresh P-256 sealed fleet keys + live TB4/ETH/Wi-Fi peer table, verifies 3/3 matching key-mac with unpiped TTY, and leaves S9, the 3.0 GB MLX engine, engine-s10.conf, and remote-admin-s10.conf untouched.

**Undo SwarmHUD S10 fleet update on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-undo-update AirClient
)
```

Confirm Proceed? [y/n] with y. Restores the exact pre-update S10 binaries, firewall rules, and peer table across AirHub, AlphaPro, and AirClient from AirClient.

**Update SwarmHUD S10 fleet on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-update AlphaPro "$D/swarmhud-s10-payload.tgz"
)
```

Confirm Proceed? [y/n] with y. Updates swarmhud + swarmhud-s10-net in place on AlphaPro, AirHub, and AirClient (SHA + codesign verified, S10 firewall rule refreshed with sudo, S9 rule kept), cleans old CDHash-bound Keychain items and re-provisions fresh P-256 sealed fleet keys + live TB4/LAN fleet-s10-peers.txt (verifying 3/3 matching key-mac), and leaves S9, the 3.0 GB MLX engine, engine-s10.conf, and remote-admin-s10.conf untouched. Rolls back byte-exact on any failure.

**Undo SwarmHUD S10 fleet update on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-undo-update AlphaPro
)
```

Confirm Proceed? [y/n] with y. Restores the exact pre-update S10 binaries and fleet-s10-peers.txt across AirClient, AirHub, and AlphaPro.

**Install SwarmHUD S10 fleet on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" "$D/s10-engine-bundle.sha256" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
print -r -- "3d71fcaf4567cc453103b551be1a0c792d37d5267bb715130de870f401d00457  $D/s10-engine-bundle.sha256" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for s10-engine-bundle.sha256: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-install AlphaPro "$D/swarmhud-s10-payload.tgz" "$D/s10-engine-bundle.sha256"
)
```

Confirm Proceed? [y/n] with y. Enter sudo password when prompted on each Mac for the firewall rule, and login password when prompted on AirHub/AirClient to unlock Keychain over ssh -tt. After the AirClient engine installs, answer [y/n] for optional remote management on AirClient.

**Undo SwarmHUD S10 fleet on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" fleet-undo AlphaPro
)
```

Confirm Proceed? [y/n] with y. Reverses engine, remote management, provisioning, and S10 -> S9 + firewall rules across AirClient, AirHub, and AlphaPro back to the exact 9:50 AM S9 state.

## Notes

- **Non-loopback /swarm/status**: swarmhud-s10-net serve uses status_http::serve_allowed with an allowlist built from every IP in fleet-s10-peers.txt (plus loopback); enrolled peers over Thunderbolt Bridge, Ethernet, or Wi-Fi get HTTP 200 signed JSON, and unknown IPs are dropped.
- **Firewall rule**: S10 binaries (swarmhud, swarmhud-s10-net) are ad-hoc signed with com.davidrush.swarmhud.s10.node, distinct from S9 swarmhud-s8-net (com.davidrush.swarmhud.node), so macOS Application Firewall adds and removes S10 rules independently without disturbing S9.
- **Option C (HUD)**: the HUD stays byte-identical to the locked unprovisioned S2/S9 screen in every live state; live status (STEADY, PATCHING, HEALED, FAULT, HOLD: NO DOCTOR, HOLD: NO WITNESS, self_heal=unavailable) appears only in swarmhud fleet status.
- **Provisioning security**: P-256 ECIES sealed fleet key; only ciphertext crosses SSH. On AirHub/AirClient, ssh -tt runs security unlock-keychain ~/Library/Keychains/login.keychain-db inside the SSH session before swarmhud-s10-net writes/reads the Keychain item (zero hangs, zero -25308).
- **Offline engine**: ~3.0 GB from BotMachine (Python 3.13.18, 40 pinned wheels, Qwen3.5-4B-MLX-4bit snapshot 32f3e8ecf6), no PyPI, no Hugging Face, no sudo, no launchd; stops cleanly under 10 GB free.

## Per-Mac Recovery & Individual Blocks (optional)

### AlphaPro (node 1)

**Upgrade SwarmHUD S9 to S10 on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" upgrade AlphaPro "$D/swarmhud-s10-payload.tgz"
)
```

Confirm Proceed? [y/n] with y (and enter sudo password if firewall is on).

**Provision S10 on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" provision AlphaPro
)
```

Confirm Proceed? [y/n] with y.

**Undo S10 provisioning on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-provision AlphaPro
)
```

Confirm Proceed? [y/n] with y.

**Install S10 engine on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" "$D/s10-engine-bundle.sha256" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "3d71fcaf4567cc453103b551be1a0c792d37d5267bb715130de870f401d00457  $D/s10-engine-bundle.sha256" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for s10-engine-bundle.sha256: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" install-engine AlphaPro "$D/s10-engine-bundle.sha256"
)
```

Check the size and free space shown (stops under 10 GB free), then confirm Proceed? [y/n] with y.

**Undo S10 engine install on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-engine AlphaPro
)
```

Confirm Proceed? [y/n] with y.

**Enable S10 remote management on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" enable AlphaPro
)
```

Answer log sharing [y/n], then confirm Proceed? [y/n] with y.

**Undo S10 remote management on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo AlphaPro
)
```

Confirm Proceed? [y/n] with y.

**Undo SwarmHUD S10 on AlphaPro**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AlphaPro-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-s10 AlphaPro
)
```

Confirm Proceed? [y/n] with y (and enter sudo password if firewall rule was added).

### AirHub (node 2)

**Upgrade SwarmHUD S9 to S10 on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" upgrade AirHub "$D/swarmhud-s10-payload.tgz"
)
```

Confirm Proceed? [y/n] with y (and enter sudo password if firewall is on).

**Provision S10 on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" provision AirHub
)
```

Confirm Proceed? [y/n] with y.

**Undo S10 provisioning on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-provision AirHub
)
```

Confirm Proceed? [y/n] with y.

**Install S10 engine on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" "$D/s10-engine-bundle.sha256" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "3d71fcaf4567cc453103b551be1a0c792d37d5267bb715130de870f401d00457  $D/s10-engine-bundle.sha256" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for s10-engine-bundle.sha256: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" install-engine AirHub "$D/s10-engine-bundle.sha256"
)
```

Check the size and free space shown (stops under 10 GB free), then confirm Proceed? [y/n] with y.

**Undo S10 engine install on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-engine AirHub
)
```

Confirm Proceed? [y/n] with y.

**Enable S10 remote management on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" enable AirHub
)
```

Answer log sharing [y/n], then confirm Proceed? [y/n] with y.

**Undo S10 remote management on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo AirHub
)
```

Confirm Proceed? [y/n] with y.

**Undo SwarmHUD S10 on AirHub**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirHub-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-s10 AirHub
)
```

Confirm Proceed? [y/n] with y (and enter sudo password if firewall rule was added).

### AirClient (node 3)

**Upgrade SwarmHUD S9 to S10 on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-s10-payload.tgz" "$D/swarmhud-s10-payload.tgz" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "d92758090609a2cf65f7bef70326df991cca97b8fcebbc38a218be5dc7107b69  $D/swarmhud-s10-payload.tgz" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-s10-payload.tgz: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" upgrade AirClient "$D/swarmhud-s10-payload.tgz"
)
```

Confirm Proceed? [y/n] with y (and enter sudo password if firewall is on).

**Provision S10 on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" provision AirClient
)
```

Confirm Proceed? [y/n] with y.

**Undo S10 provisioning on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-provision AirClient
)
```

Confirm Proceed? [y/n] with y.

**Install S10 engine on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/s10-engine-bundle.sha256" "$D/s10-engine-bundle.sha256" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
print -r -- "3d71fcaf4567cc453103b551be1a0c792d37d5267bb715130de870f401d00457  $D/s10-engine-bundle.sha256" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for s10-engine-bundle.sha256: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" install-engine AirClient "$D/s10-engine-bundle.sha256"
)
```

Check the size and free space shown (stops under 10 GB free), then confirm Proceed? [y/n] with y.

**Undo S10 engine install on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-engine AirClient
)
```

Confirm Proceed? [y/n] with y.

**Enable S10 remote management on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" enable AirClient
)
```

Answer log sharing [y/n], then confirm Proceed? [y/n] with y.

**Undo S10 remote management on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo AirClient
)
```

Confirm Proceed? [y/n] with y.

**Undo SwarmHUD S10 on AirClient**

```zsh
( set -e -o pipefail
cd ~
H=david@botmachine
H=$H.local
K=~/.ssh/David-AirClient-id_ed25519
D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)
trap 'rm -rf "$D"' EXIT
scp -q -i "$K" -o IdentitiesOnly=yes "$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/swarmhud-fleet-s10.zsh" "$D/swarmhud-fleet-s10.zsh" < /dev/null
print -r -- "eed63117a1679a5efb34881482d72ef963543c30ccdc571039a4c4aaf3f72482  $D/swarmhud-fleet-s10.zsh" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for swarmhud-fleet-s10.zsh: nothing changed"; exit 1; }
/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" undo-s10 AirClient
)
```

Confirm Proceed? [y/n] with y (and enter sudo password if firewall rule was added).
