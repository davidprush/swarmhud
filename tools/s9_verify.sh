#!/bin/bash
# S9 live run: real OS processes (swarmhud-s8-net s9-node) on 127.0.0.1 loopback UDP, isolated temp keychain per
# scenario (created and deleted by s9-run), 1 / 2 (heal + missing-role hold) / 3 / 4 (Witness split) / 6 nodes.
# Progress: golden/verify/s9/progress.log; results: golden/verify/s9/summary.env.
set -u
cd "$(dirname "$0")/.."
V=golden/verify/s9; mkdir -p "$V"
echo "== S9 live run $(date '+%F %T %Z')" >> "$V/progress.log"
KC0=$(security list-keychains -d user | shasum | cut -c1-16); IF0=$(ifconfig -l | shasum | cut -c1-16)
nice -n 10 target/release/swarmhud-s8-net s9-run "$PWD/$V/live"; rc=$?
cp "$V/live/summary.env" "$V/summary.env" 2>/dev/null
KC1=$(security list-keychains -d user | shasum | cut -c1-16); IF1=$(ifconfig -l | shasum | cut -c1-16)
STRAY=$(pgrep -f "swarmhud-s8-net s9-node" | wc -l | tr -d ' ')
{ echo "keychain_unchanged=$([ "$KC0" = "$KC1" ] && echo yes || echo no)"; echo "interfaces_unchanged=$([ "$IF0" = "$IF1" ] && echo yes || echo no)"; echo "stray_s9_processes=$STRAY"; echo "S9_LIVE_RC=$rc"; } | tee -a "$V/summary.env" "$V/progress.log"
exit $rc
