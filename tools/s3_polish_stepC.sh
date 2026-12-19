#!/bin/bash
# S3 polish step C (final): full tools/s2_verify.sh on the re-locked baseline (0 diff), engine drives (MLX +
# llama.cpp), PTY click-through, after renders, leftovers check. Not self-gating: run through bm-gate once.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s3_polish; mkdir -p $V
echo "== s2_verify"
tools/s2_verify.sh > $V/s2_verify_final.log 2>&1; echo "s2_verify exit=$?"; grep -E "^test result|unapproved" golden/verify/s2/lock_gate.log; tail -9 $V/s2_verify_final.log
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$' | sed 's/^/manifest_ok=/')
echo "== engine drives"
for k in mlx llamacpp; do tools/s3_tui_drive.sh $k > $V/drive_$k.log 2>&1; echo "drive $k exit=$?"; grep -E "frames=" $V/drive_$k.log; done
echo "== click-through"
tools/s3_pty_clickthrough.sh > $V/clickthrough.log 2>&1; echo "clickthrough exit=$?"; tail -1 $V/clickthrough.log
echo "== after renders"
tools/s3_polish_shots.sh after 2>&1 | tail -2
for k in mlx llamacpp; do for s in midstream after; do
  cp golden/png/s3/node01_huddy_128x40_tui_${k}_${s}_pxplus-vga8x16.png golden/png/s3_polish/after/node01_huddy_128x40_tui_${k}_${s}_kvfix_pxplus-vga8x16.png 2>/dev/null
done; done
cp golden/verify/s3/tui_mlx/frame_999_after.txt $V/tui_mlx_after.txt; cp golden/verify/s3/tui_llamacpp/frame_999_after.txt $V/tui_llamacpp_after.txt
echo "== leftovers"; pgrep -fl "llama-server|mlx_lm|target/release/swarmhud" || echo "no engine or swarmhud processes left"
