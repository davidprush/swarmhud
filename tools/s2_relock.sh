#!/bin/bash
# Re-lock the S2 128x40 baseline after an approved change (here S3-RENAME-QWEN35). Keeps the previous lock in
# golden/s2_locked_prev_<tag>/ for reference, copies the current goldens in, rewrites MANIFEST.sha256 and checks it.
# usage: tools/s2_relock.sh TAG "NOTE"
set -eu
cd "$(dirname "$0")/../golden"
TAG=$1; NOTE=$2
SHA="sha256sum"; command -v sha256sum >/dev/null || SHA="shasum -a 256"
rm -rf "s2_locked_prev_$TAG"; cp -R s2_locked "s2_locked_prev_$TAG"
for t in huddy matrix fault; do for b in "" _basic; do for e in txt styles.txt; do
  f="node01_"$t"_128x40$b.$e"
  cp "$f" "s2_locked/$f"
  cp "idle/$f" "s2_locked/idle_$f"
done; done; done
cd s2_locked
printf '\nRE-LOCKED %s: %s\n' "$(date '+%Y-%m-%d %H:%M %Z')" "$NOTE" >> README.txt
ls node01_* idle_node01_* | sort | xargs $SHA > MANIFEST.sha256
$SHA -c MANIFEST.sha256 | grep -c ': OK$'
cat MANIFEST.sha256
