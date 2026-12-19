#!/bin/bash
# SwarmHUD S2 verification: release build, all tests (golden + S2 source rules), clippy -D warnings,
# PxPlus/Cozette PNG renders (full and basic glyphs), PxPlus glyph coverage of every dump.
# Exits non-zero if build, test, lock gate, either clippy run or the renders failed.
# Does NOT gate itself. Run it through the gate exactly once:
#   /Users/grokbot/bin/bm-gate swarmhud-s2 -- nice -n 10 tools/s2_verify.sh
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s2; P=golden/png/s2
mkdir -p "$V" "$P" "$P/idle"
PY=tools/venv/bin/python3
FONT_PX=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
FONT_CZ=third_party/fonts/cozette/CozetteVector.ttf
FX=golden/fixtures/botmachine_telemetry.txt
st() { echo "$1=$2" >> "$V/summary.env"; }
: > "$V/summary.env"
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"; cargo --version | tee -a "$V/toolchain.txt"; cargo clippy --version | tee -a "$V/toolchain.txt"

echo "== cargo build --release"
cargo build --release 2>&1 | tee "$V/build.log" | tail -3; st build ${PIPESTATUS[0]}
echo "== cargo test --release"
cargo test --release 2>&1 | tee "$V/test.log" | grep -E "^test result|FAILED|panicked|^error"; st test ${PIPESTATUS[0]}
grep -cE "^test .* ok$" "$V/test.log" | sed 's/^/tests_ok=/' | tee -a "$V/summary.env"
echo "== S2 lock gate (golden/s2_locked + golden/approved_changes.toml)"
cargo test --release -p swarmhud --test s2_lock_gate 2>&1 | tee "$V/lock_gate.log" | grep -E "^test |test result|unapproved"; st lock_gate ${PIPESTATUS[0]}
echo "== cargo clippy --all-targets -- -D warnings"
cargo clippy --release --all-targets -- -D warnings 2>&1 | tee "$V/clippy.log" | tail -3; st clippy ${PIPESTATUS[0]}
echo "== cargo clippy -- -D warnings"
cargo clippy --release -- -D warnings 2>&1 | tee "$V/clippy_plain.log" | tail -2; st clippy_plain ${PIPESTATUS[0]}

echo "== renders"
BIN=target/release/swarmhud
rr=0
for t in huddy matrix fault; do
  for g in full basic; do
    n=node01_${t}_128x40_$g
    $BIN --dump-json $t 128x40 --fixture $FX --glyphs $g > "$P/$n.json" || rr=1
    $PY tools/render_png.py "$P/$n.json" $FONT_PX 16 8 16 "$P/${n}_pxplus-vga8x16.png" --baseline 12 || rr=1
  done
done
# Idle goldens (recorded idle telemetry).
for t in huddy matrix fault; do
  for g in full basic; do
    n=node01_${t}_128x40_$g
    $BIN --dump-json $t 128x40 --fixture golden/fixtures/botmachine_telemetry_idle.txt --glyphs $g > "$P/idle/$n.json" || rr=1
    $PY tools/render_png.py "$P/idle/$n.json" $FONT_PX 16 8 16 "$P/idle/${n}_pxplus-vga8x16.png" --baseline 12 || rr=1
  done
done
# Optional alternate font (Cozette), full glyphs, HUDdy only.
$PY tools/render_png.py "$P/node01_huddy_128x40_full.json" $FONT_CZ 13 6 13 "$P/node01_huddy_128x40_full_cozette.png" --baseline 10 || rr=1
# Every source unavailable (no telemetry, no simulations): what "--" looks like.
$BIN --dump-json huddy 128x40 --telemetry none --no-sim > "$P/node01_huddy_128x40_unavailable.json" || rr=1
$PY tools/render_png.py "$P/node01_huddy_128x40_unavailable.json" $FONT_PX 16 8 16 "$P/node01_huddy_128x40_unavailable_pxplus-vga8x16.png" --baseline 12 || rr=1
$BIN --telemetry-json > "$V/live_snapshot.json" || rr=1
# Crop of the GPU HUD panel (cols 80-127, rows 3-38 of 128x40 at 8x16 px), shown 2x.
$PY - "$P/node01_huddy_128x40_full_pxplus-vga8x16.png" "$P/node01_huddy_128x40_full_pxplus-vga8x16_gpu-panel-crop-2x.png" <<'PY' || rr=1
import sys
from PIL import Image
im = Image.open(sys.argv[1])
c = im.crop((80 * 8, 3 * 16, 128 * 8, 39 * 16))
c.resize((c.width * 2, c.height * 2), Image.NEAREST).save(sys.argv[2])
print("crop", c.size, "->", sys.argv[2])
PY
st renders $rr
echo "== PxPlus glyph coverage (basic must have zero missing)"
for g in full basic; do
  for t in huddy matrix fault; do
    echo -n "$g $t "; $PY tools/render_png.py --coverage $FONT_PX "$P/node01_${t}_128x40_$g.json"
  done
done | tee "$V/coverage_pxplus.txt"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"
cat "$V/summary.env"
# Exit status (pre-S5 hardening): non-zero when any step failed or did not record a result.
fail=0
for k in build test lock_gate clippy clippy_plain renders; do
  grep -q "^$k=0$" "$V/summary.env" || { echo "S2_VERIFY step failed: $k ($(grep "^$k=" "$V/summary.env" || echo "$k=missing"))"; fail=1; }
done
if [ $fail -eq 0 ]; then echo "S2_VERIFY PASS"; else echo "S2_VERIFY FAIL"; fi
exit $fail
