#!/bin/bash
# S9-NET-LINE lock (approved by David 2026-12-17 07:49 ET): freeze the approved S9 NET-line renders (128x40, HUDdy, Matrix,
# Fault; --dump-json of the release binary) in golden/s9_locked with MANIFEST.sha256. golden/s2_locked is not touched.
# Pass 3: the missing-both line (S9-HOLD-IP-DROP fallback "NET: TB HOLD: NO DOCTOR OR WITNESS", approved 2026-12-17
# 08:25 ET) is locked too: 12 renders. The 3 missing-both PNGs (golden/png/s9/s9-<theme>-after-noboth.png) are locked in
# golden/s9_locked/png/ and listed in the same MANIFEST.sha256.
set -euo pipefail
cd "$(dirname "$0")/.."
L=golden/s9_locked; mkdir -p "$L"
for th in huddy matrix fault; do
  for c in local:local nodoctor:hold:doctor nowitness:hold:witness noboth:hold:both; do
    n=$(echo $c | cut -d: -f1); v=$(echo $c | cut -d: -f2-)
    target/release/swarmhud --dump-json $th 128x40 --s9-net $v > "$L/s9_$n-$th-128x40.json"
  done
done
mkdir -p "$L/png"; for th in huddy matrix fault; do cp "golden/png/s9/s9-$th-after-noboth.png" "$L/png/s9-$th-after-noboth.png"; done
(cd "$L" && shasum -a 256 s9_*.json png/*.png > MANIFEST.sha256 && cat MANIFEST.sha256 | wc -l | tr -d ' ')
