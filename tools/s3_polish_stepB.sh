#!/bin/bash
# S3 polish step B: re-lock (backup golden/s2_locked_prev_s3polish), mark S3-KV-LABEL / S3-POLISH-* relocked, full
# tools/s2_verify.sh, engine drives (MLX + llama.cpp stream and after-stream), PTY click-through, after renders.
# Not self-gating: run through bm-gate once.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s3_polish; mkdir -p $V
echo "== re-lock"
tools/s2_relock.sh s3polish "S3-KV-LABEL + S3-POLISH-1 (David approved 7:16 PM / 7:17 PM ET, Dec 16)" | tee $V/relock.log
tools/venv/bin/python3 - <<'PY'
import re
p='golden/approved_changes.toml'
s=open(p).read()
out=[]; cur=None
for blk in s.split('[[change]]'):
    m=re.search(r'id = "([^"]+)"', blk)
    if m and (m.group(1)=='S3-KV-LABEL' or m.group(1).startswith('S3-POLISH-')) and 'relocked' not in blk:
        blk=blk.replace('date = "2026-12-16"\n','date = "2026-12-16"\nrelocked = "2026-12-16"\n',1)
    out.append(blk)
open(p,'w').write('[[change]]'.join(out))
print(open(p).read().count('relocked = "2026-12-16"'), 'relocked entries')
PY
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$' | sed 's/^/manifest_ok=/') | tee -a $V/relock.log
echo "== s2_verify"
tools/s2_verify.sh > $V/s2_verify.log 2>&1; echo "s2_verify exit=$?"; tail -12 $V/s2_verify.log
echo "== engine drives"
for k in mlx llamacpp; do tools/s3_tui_drive.sh $k > $V/drive_$k.log 2>&1; echo "drive $k exit=$?"; grep -E "server up|frames=" $V/drive_$k.log; done
echo "== click-through"
tools/s3_pty_clickthrough.sh > $V/clickthrough.log 2>&1; echo "clickthrough exit=$?"; tail -3 $V/clickthrough.log
echo "== after renders"
tools/s3_polish_shots.sh after 2>&1 | tail -2
for k in mlx llamacpp; do for s in midstream after; do
  cp golden/png/s3/node01_huddy_128x40_tui_${k}_${s}_pxplus-vga8x16.png golden/png/s3_polish/after/node01_huddy_128x40_tui_${k}_${s}_kvfix_pxplus-vga8x16.png 2>/dev/null
done; done
cp golden/verify/s3/tui_mlx/frame_999_after.txt $V/tui_mlx_after.txt; cp golden/verify/s3/tui_llamacpp/frame_999_after.txt $V/tui_llamacpp_after.txt
echo "== leftovers"; pgrep -fl "llama-server|mlx_lm|target/release/swarmhud" || echo "no engine or swarmhud processes left"
