#!/usr/bin/python3
"""Write docs/S10_FLEET_PASTE_BLOCKS.md (DRAFTS) with the current sha256 pins of tools/fleet/swarmhud-fleet-s10.zsh,
tools/fleet/swarmhud-s10-payload.tgz, and runtimes/s10-engine-bundle/s10-engine-bundle.sha256.
Pass 14: optional GUI LaunchAgent auto-start (Enable/Status/Undo) + Pass 13 AirClient/AlphaPro Update/Install/Undo."""
import hashlib, os
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
def sha(p): return hashlib.sha256(open(os.path.join(root, p), "rb").read()).hexdigest()
S = sha("tools/fleet/swarmhud-fleet-s10.zsh"); PL = sha("tools/fleet/swarmhud-s10-payload.tgz"); EB = sha("runtimes/s10-engine-bundle/s10-engine-bundle.sha256")
SRC = '"$H:/Users/Shared/GrokProjects/swarmhud/tools/fleet/%s"'
ESRC = '"$H:/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle/%s"'
BT = chr(96)
def block(mac, mode, payload=False, bundle=False):
    L = ["( set -e -o pipefail", "cd ~", "H=david@botmachine", "H=$H.local", "K=~/.ssh/David-%s-id_ed25519" % mac,
         "D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)", "trap 'rm -rf \"$D\"' EXIT"]
    files = [("swarmhud-fleet-s10.zsh", S)] + ([("swarmhud-s10-payload.tgz", PL)] if payload else []) + ([("s10-engine-bundle.sha256", EB)] if bundle else [])
    for f, _ in files:
        L.append('scp -q -i "$K" -o IdentitiesOnly=yes %s "$D/%s" < /dev/null' % ((ESRC if f.endswith(".sha256") else SRC) % f, f))
    for f, h in files:
        L.append('print -r -- "%s  $D/%s" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for %s: nothing changed"; exit 1; }' % (h, f, f))
    args = (' "$D/swarmhud-s10-payload.tgz"' if payload else "") + (' "$D/s10-engine-bundle.sha256"' if bundle else "")
    L.append('/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" %s %s%s' % (mode, mac, args))
    L.append(")")
    return (BT * 3) + "zsh\n" + "\n".join(L) + "\n" + (BT * 3) + "\n"
def autoblock(mode, payload=False, bundle=False):
    # Pass 16: one block that runs unchanged on AlphaPro, AirHub, or AirClient. It detects this Mac from
    # LocalHostName, picks that Mac's ~/.ssh/David-<Mac>-id_ed25519 key, and fetches with BatchMode (never prompts).
    L = ["( set -e -o pipefail", "cd ~", "H=david@botmachine", "H=$H.local",
         "LH=$(scutil --get LocalHostName 2>/dev/null || hostname -s)",
         "MAC=",
         'case ${(L)LH} in',
         "  alphapro*) MAC=AlphaPro ;;",
         "  airhub*) MAC=AirHub ;;",
         "  airclient*) MAC=AirClient ;;",
         "esac",
         '[[ -n $MAC ]] || { print -r -- "STOP: this Mac is $LH, not AlphaPro, AirHub, or AirClient: nothing changed"; exit 1; }',
         "K=~/.ssh/David-$MAC-id_ed25519",
         '[[ -f $K ]] || { print -r -- "STOP: SSH key $K not found on $MAC: nothing changed"; exit 1; }',
         "D=$(mktemp -d /tmp/swarmhud-s10.XXXXXX)", "trap 'rm -rf \"$D\"' EXIT"]
    files = [("swarmhud-fleet-s10.zsh", S)] + ([("swarmhud-s10-payload.tgz", PL)] if payload else []) + ([("s10-engine-bundle.sha256", EB)] if bundle else [])
    for f, _ in files:
        L.append('scp -q -i "$K" -o IdentitiesOnly=yes -o BatchMode=yes %s "$D/%s" < /dev/null' % ((ESRC if f.endswith(".sha256") else SRC) % f, f))
    for f, h in files:
        L.append('print -r -- "%s  $D/%s" | shasum -a 256 -c - || { print -r -- "STOP: sha256 mismatch for %s: nothing changed"; exit 1; }' % (h, f, f))
    args = (' "$D/swarmhud-s10-payload.tgz"' if payload else "") + (' "$D/s10-engine-bundle.sha256"' if bundle else "")
    L.append('/bin/zsh -f "$D/swarmhud-fleet-s10.zsh" %s "$MAC"%s' % (mode, args))
    L.append(")")
    return (BT * 3) + "zsh\n" + "\n".join(L) + "\n" + (BT * 3) + "\n"
out = []
w = out.append
w("# SwarmHUD S10 fleet paste blocks (DRAFTS, S10 Pass 21.1: Multi-View GPU HUD + Smart Least-Loaded Routing, Signed Fleet Telemetry, Option C, right-pane HUD clipping polish)\n")
w("**DRAFTS: nothing here has been run on any real Mac.** Pass 12: Keychain CDHash re-provisioning + firewall rule refresh on update, plus non-loopback enrolled-peer allowlist for " + BT + "/swarm/status" + BT + " (fixes real-Mac " + BT + "Connection reset by peer" + BT + "), in-place consolidated Update + peer-table refresh block at top, distinct S10 signing ID (" + BT + "com.davidrush.swarmhud.s10.node" + BT + "), and simple " + BT + "[y/n]" + BT + " prompts.\n")
w("AlphaPro, AirHub and AirClient only; there is no BotMachine block (BotMachine is the build, test and sim host and the")
w("script refuses it). Paste the single **Update SwarmHUD S10 fleet** block (if S10 is already installed) or **Install")
w("SwarmHUD S10 fleet** block (from S9) in Ghostty on **AlphaPro** as david. It fetches SHA-pinned files from")
w("david@botmachine.local and drives AirHub (airhub.local) and AirClient (airclient.local)")
w("over ~/.ssh/David-AlphaPro-id_ed25519.\n")
w("Pins: tools/fleet/swarmhud-fleet-s10.zsh sha256 %s%s%s; tools/fleet/swarmhud-s10-payload.tgz sha256 %s%s%s;" % (BT, S, BT, BT, PL, BT))
w("runtimes/s10-engine-bundle/s10-engine-bundle.sha256 sha256 %s%s%s." % (BT, EB, BT))
w("The frozen S9 files are not fetched, used or changed.\n")
w("## Recommended: Consolidated Fleet Blocks (run on AirClient over Wi-Fi, or on AlphaPro)\n")
ANY = "AlphaPro, AirHub, or AirClient"
w("**Pass 16: paste these on any one of " + ANY + ".** Each block detects which Mac it is on from its LocalHostName, uses that Mac's own " + BT + "~/.ssh/David-<Mac>-id_ed25519" + BT + " key, and fetches from david@botmachine.local with " + BT + "-o BatchMode=yes" + BT + " (it stops instead of prompting).\n")
w("**Update SwarmHUD S10 fleet on any Mac**\n")
w(autoblock("fleet-update", payload=True))
w("Confirm Proceed? [y/n] with y. Use this if S10 is already installed. Updates swarmhud + swarmhud-s10-net in place on AlphaPro, AirHub, and AirClient (SHA + codesign verified, S10 firewall rule refreshed with sudo, S9 rule kept), cleans old CDHash-bound Keychain items and re-provisions fresh P-256 sealed fleet keys + live TB4/ETH/Wi-Fi fleet-s10-peers.txt (verifying 3/3 matching key-mac), and leaves S9, the 3.0 GB MLX engine, engine-s10.conf, and remote-admin-s10.conf untouched. Rolls back byte-exact on any failure.\n")
w("**Undo SwarmHUD S10 fleet update on any Mac**\n")
w(autoblock("fleet-undo-update"))
w("Confirm Proceed? [y/n] with y. Restores the exact pre-update S10 binaries, firewall rules, and peer table across AlphaPro, AirHub, and AirClient.\n")
w("**Install SwarmHUD S10 fleet on any Mac**\n")
w(autoblock("fleet-install", payload=True, bundle=True))
w("Confirm Proceed? [y/n] with y. Use this from S9. Enter sudo password when prompted on each Mac for the firewall rule, and login password when prompted to unlock Keychain over ssh -tt. After the AirClient engine installs, answer [y/n] for optional remote management on AirClient.\n")
w("**Undo SwarmHUD S10 fleet on any Mac**\n")
w(autoblock("fleet-undo"))
w("Confirm Proceed? [y/n] with y. Reverses engine, remote management, provisioning, and S10 -> S9 + firewall rules across AirClient, AirHub, and AlphaPro back to the exact 9:50 AM S9 state.\n")
w("## Recommended: Optional GUI LaunchAgent Auto-Start (no sudo, no binary/Keychain change)\n")
w("Installs " + BT + "~/Library/LaunchAgents/com.davidrush.swarmhud.node.plist" + BT + " (LimitLoadToSessionType=Aqua) across all 3 Macs so " + BT + "swarmhud-s10-net serve" + BT + " runs automatically in your logged-in GUI session (Keychain already unlocked; no SSH tabs needed). Swap " + BT + "AirClient" + BT + " for " + BT + "AlphaPro" + BT + " or " + BT + "AirHub" + BT + " if run from another Mac.\n")
w("**Enable SwarmHUD S10 Auto-Start on AirClient**\n")
w(block("AirClient", "fleet-autostart-install"))
w("Confirm Proceed? [y/n] with y. No sudo and no binary/Keychain changes; loads com.davidrush.swarmhud.node in gui/<uid> on all 3 Macs and verifies status (rolls back automatically on any failure).\n")
w("**Check SwarmHUD S10 Auto-Start status on AirClient**\n")
w(block("AirClient", "fleet-autostart-status"))
w("Read-only status check across AlphaPro, AirHub, and AirClient (no [y/n] prompt; reports plist, plutil, loaded, pid).\n")
w("**Undo SwarmHUD S10 Auto-Start on AirClient**\n")
w(block("AirClient", "fleet-autostart-undo"))
w("Confirm Proceed? [y/n] with y. Unloads and removes com.davidrush.swarmhud.node.plist and launchd logs across all 3 Macs; leaves S9, S10 binaries, Keychain, peer table, engine, and confs untouched.\n")
w("**Update SwarmHUD S10 fleet on AirClient**\n")
w(block("AirClient", "fleet-update", payload=True))
w("Confirm Proceed? [y/n] with y. Runs on AirClient over Wi-Fi using ~/.ssh/David-AirClient-id_ed25519 to update AirClient (local), AlphaPro (alphapro.local), and AirHub (airhub.local): refreshes S10 firewall rules (S9 kept), cleans old Keychain items and re-provisions fresh P-256 sealed fleet keys + live TB4/ETH/Wi-Fi peer table, verifies 3/3 matching key-mac with unpiped TTY, and leaves S9, the 3.0 GB MLX engine, engine-s10.conf, and remote-admin-s10.conf untouched.\n")
w("**Undo SwarmHUD S10 fleet update on AirClient**\n")
w(block("AirClient", "fleet-undo-update"))
w("Confirm Proceed? [y/n] with y. Restores the exact pre-update S10 binaries, firewall rules, and peer table across AirHub, AlphaPro, and AirClient from AirClient.\n")
w("**Update SwarmHUD S10 fleet on AlphaPro**\n")
w(block("AlphaPro", "fleet-update", payload=True))
w("Confirm Proceed? [y/n] with y. Updates swarmhud + swarmhud-s10-net in place on AlphaPro, AirHub, and AirClient (SHA + codesign verified, S10 firewall rule refreshed with sudo, S9 rule kept), cleans old CDHash-bound Keychain items and re-provisions fresh P-256 sealed fleet keys + live TB4/LAN fleet-s10-peers.txt (verifying 3/3 matching key-mac), and leaves S9, the 3.0 GB MLX engine, engine-s10.conf, and remote-admin-s10.conf untouched. Rolls back byte-exact on any failure.\n")
w("**Undo SwarmHUD S10 fleet update on AlphaPro**\n")
w(block("AlphaPro", "fleet-undo-update"))
w("Confirm Proceed? [y/n] with y. Restores the exact pre-update S10 binaries and fleet-s10-peers.txt across AirClient, AirHub, and AlphaPro.\n")
w("**Install SwarmHUD S10 fleet on AlphaPro**\n")
w(block("AlphaPro", "fleet-install", payload=True, bundle=True))
w("Confirm Proceed? [y/n] with y. Enter sudo password when prompted on each Mac for the firewall rule, and login password when prompted on AirHub/AirClient to unlock Keychain over ssh -tt. After the AirClient engine installs, answer [y/n] for optional remote management on AirClient.\n")
w("**Undo SwarmHUD S10 fleet on AlphaPro**\n")
w(block("AlphaPro", "fleet-undo"))
w("Confirm Proceed? [y/n] with y. Reverses engine, remote management, provisioning, and S10 -> S9 + firewall rules across AirClient, AirHub, and AlphaPro back to the exact 9:50 AM S9 state.\n")
w("## Notes\n")
w("- **Non-loopback /swarm/status**: swarmhud-s10-net serve uses status_http::serve_allowed with an allowlist built from every IP in fleet-s10-peers.txt (plus loopback); enrolled peers over Thunderbolt Bridge, Ethernet, or Wi-Fi get HTTP 200 signed JSON, and unknown IPs are dropped.")
w("- **Firewall rule**: S10 binaries (swarmhud, swarmhud-s10-net) are ad-hoc signed with com.davidrush.swarmhud.s10.node, distinct from S9 swarmhud-s8-net (com.davidrush.swarmhud.node), so macOS Application Firewall adds and removes S10 rules independently without disturbing S9.")
w("- **Option C (HUD)**: the HUD stays byte-identical to the locked unprovisioned S2/S9 screen in every live state; live status (STEADY, PATCHING, HEALED, FAULT, HOLD: NO DOCTOR, HOLD: NO WITNESS, self_heal=unavailable) appears only in swarmhud fleet status.")
w("- **Provisioning security**: P-256 ECIES sealed fleet key; only ciphertext crosses SSH. On AirHub/AirClient, ssh -tt runs security unlock-keychain ~/Library/Keychains/login.keychain-db inside the SSH session before swarmhud-s10-net writes/reads the Keychain item (zero hangs, zero -25308).")
w("- **Offline engine**: ~3.0 GB from BotMachine (Python 3.13.18, 40 pinned wheels, Qwen3.5-4B-MLX-4bit snapshot 32f3e8ecf6), no PyPI, no Hugging Face, no sudo, no launchd; stops cleanly under 10 GB free.\n")
w("## Per-Mac Recovery & Individual Blocks (optional)\n")
for i, mac in enumerate(["AlphaPro", "AirHub", "AirClient"], 1):
    w("### %s (node %d)\n" % (mac, i))
    w("**Upgrade SwarmHUD S9 to S10 on %s**\n" % mac); w(block(mac, "upgrade", True))
    w("Confirm Proceed? [y/n] with y (and enter sudo password if firewall is on).\n")
    w("**Provision S10 on %s**\n" % mac); w(block(mac, "provision"))
    w("Confirm Proceed? [y/n] with y.\n")
    w("**Undo S10 provisioning on %s**\n" % mac); w(block(mac, "undo-provision"))
    w("Confirm Proceed? [y/n] with y.\n")
    w("**Install S10 engine on %s**\n" % mac); w(block(mac, "install-engine", bundle=True))
    w("Check the size and free space shown (stops under 10 GB free), then confirm Proceed? [y/n] with y.\n")
    w("**Undo S10 engine install on %s**\n" % mac); w(block(mac, "undo-engine"))
    w("Confirm Proceed? [y/n] with y.\n")
    w("**Enable S10 remote management on %s**\n" % mac); w(block(mac, "enable"))
    w("Answer log sharing [y/n], then confirm Proceed? [y/n] with y.\n")
    w("**Undo S10 remote management on %s**\n" % mac); w(block(mac, "undo"))
    w("Confirm Proceed? [y/n] with y.\n")
    w("**Undo SwarmHUD S10 on %s**\n" % mac); w(block(mac, "undo-s10"))
    w("Confirm Proceed? [y/n] with y (and enter sudo password if firewall rule was added).\n")
open(os.path.join(root, "docs/S10_FLEET_PASTE_BLOCKS.md"), "w").write("\n".join(out))
print("docs/S10_FLEET_PASTE_BLOCKS.md script=%s payload=%s engine_bundle=%s" % (S[:12], PL[:12], EB[:12]))
