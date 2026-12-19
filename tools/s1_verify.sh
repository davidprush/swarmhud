#!/bin/bash
# SwarmHUD S1 verification: build, tests (incl. golden snapshots), clippy, PNG renders, font coverage.
# Does NOT gate itself. Run it through the gate exactly once:
#   /Users/grokbot/bin/bm-gate swarmhud-s1 -- nice -n 10 tools/s1_verify.sh
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify; P=golden/png
mkdir -p "$V" "$P"
PY=tools/venv/bin/python3
FONT_PX=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
FONT_CZ=third_party/fonts/cozette/CozetteVector.ttf
st() { echo "$1=$2" >> "$V/summary.env"; }
: > "$V/summary.env"
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"; cargo --version | tee -a "$V/toolchain.txt"; cargo clippy --version | tee -a "$V/toolchain.txt"

echo "== cargo build --release"
cargo build --release 2>&1 | tee "$V/build.log" | tail -3; st build ${PIPESTATUS[0]}
echo "== cargo test"
cargo test 2>&1 | tee "$V/test.log" | grep -E "^test result|FAILED|panicked|^error"; st test ${PIPESTATUS[0]}
echo "== cargo clippy --all-targets -- -D warnings"
cargo clippy --all-targets -- -D warnings 2>&1 | tee "$V/clippy.log" | tail -3; st clippy ${PIPESTATUS[0]}
echo "== cargo clippy -- -D warnings (exact form from the brief)"
cargo clippy -- -D warnings 2>&1 | tee "$V/clippy_plain.log" | tail -2; st clippy_plain ${PIPESTATUS[0]}

echo "== renders"
BIN=target/release/swarmhud
rr=0
for t in huddy matrix fault; do
  $BIN --dump-json $t 128x40 > "$P/node01_${t}_128x40.json" || rr=1
  $PY tools/render_png.py "$P/node01_${t}_128x40.json" $FONT_PX 16 8 16 "$P/node01_${t}_128x40_pxplus-vga8x16.png" --baseline 12 || rr=1
  $PY tools/render_png.py "$P/node01_${t}_128x40.json" $FONT_CZ 13 6 13 "$P/node01_${t}_128x40_cozette.png" --baseline 10 || rr=1
done
# Cozette at the grid it would actually get in a 1024x672 Ghostty window (6x13 cells).
$BIN --dump-json huddy 170x50 > "$P/node01_huddy_170x50.json" || rr=1
$PY tools/render_png.py "$P/node01_huddy_170x50.json" $FONT_CZ 13 6 13 "$P/node01_huddy_170x50_cozette.png" --baseline 10 || rr=1
$PY tools/font_compare.py "$P/node01_huddy_128x40_pxplus-vga8x16.png" 8 16 "$P/node01_huddy_128x40_cozette.png" 6 13 80 3 24 \
  "$P/font_compare_chat_2x.png" "PxPlus IBM VGA 8x16 (VileR, CC BY-SA 4.0) - 8x16 cell, shown 2x" "Cozette 1.30.0 (MIT) - 6x13 cell, shown 2x" || rr=1
st renders $rr
echo "== glyph coverage"
for f in $FONT_PX $FONT_CZ third_party/fonts/cozette/cozette.otb; do $PY tools/render_png.py --coverage $f $P/node01_huddy_128x40.json; done | tee "$V/coverage.jsonl"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"
cat "$V/summary.env"
