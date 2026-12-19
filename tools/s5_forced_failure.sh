#!/bin/bash
# Pre-S5 proof that tools/s2_verify.sh now fails loudly: add a temporary failing test, run s2_verify, record its exit
# code, then remove the test (trap) and confirm the tree is clean again. Not self-gating; run it through bm-gate once:
#   /Users/grokbot/bin/bm-gate swarmhud-s5-forced -- nice -n 10 tools/s5_forced_failure.sh
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s5; mkdir -p "$V"
F=crates/proto/tests/s5_forced_failure.rs
OUT="$V/forced_failure.txt"
cleanup() { rm -f "$F"; }
trap cleanup EXIT INT TERM
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$OUT"
cat > "$F" <<'RS'
//! TEMPORARY (tools/s5_forced_failure.sh): a deliberately failing test; removed by the script's trap.
#[test]
fn s5_forced_failure_must_fail_s2_verify() {
    panic!("forced failure: s2_verify.sh must exit non-zero");
}
RS
echo "forced: added $F" | tee -a "$OUT"
tools/s2_verify.sh > "$V/forced_failure_s2.log" 2>&1
code=$?
echo "s2_verify_exit_code=$code" | tee -a "$OUT"
echo "-- log snippet" | tee -a "$OUT"
grep -E "panicked|forced failure|^test result: FAILED|^test=|^lock_gate=|^clippy|^build=|^renders=|S2_VERIFY" "$V/forced_failure_s2.log" | head -20 | tee -a "$OUT"
cleanup
trap - EXIT INT TERM
if [ -e "$F" ]; then echo "reverted=no" | tee -a "$OUT"; else echo "reverted=yes ($F removed)" | tee -a "$OUT"; fi
grep -rln "s5_forced_failure" crates | sed 's/^/leftover: /' | tee -a "$OUT"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$OUT"
[ "$code" -ne 0 ] && [ ! -e "$F" ]
