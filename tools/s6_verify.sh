#!/bin/bash
# S6 verification: release build, clippy, workspace tests, the S6 repair tests and measurements (s6_check: loop kill
# latency, memory cap, 2501+2501 vector time, persistence across restart, tamper refusal), idle CPU of the release
# TUI and of an idle process holding a loaded slot, the LOCKED F2/F3 proposal mockups, then the full S5b gate (which
# runs S5, S4 and S2 with their real exit codes). Not self-gating; run it through bm-gate exactly once (plain slot):
#   /Users/grokbot/bin/bm-gate swarmhud-s6 -- nice -n 10 tools/s6_verify.sh
# No keychain is opened (keys come from isolated in-memory stores; login.keychain-db is only stat'ed; the temp-keychain
# test stays off). The production HUD is unchanged: the app still uses UnimplementedSlot.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
unset SWARMHUD_TEMP_KEYCHAIN
V=golden/verify/s6
mkdir -p "$V" tmp
: > "$V/summary.env"
st() { echo "$1=$2" | tee -a "$V/summary.env"; }
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"; cargo clippy --version | tee -a "$V/toolchain.txt"
LK="$HOME/Library/Keychains/login.keychain-db"
kc_state() { stat -f 'login.keychain-db size=%z mtime=%m inode=%i' "$LK"; echo "search list:"; security list-keychains -d user; echo "default:"; security default-keychain -d user; }
kc_state > "$V/keychain_before.txt" 2>&1; cat "$V/keychain_before.txt"
PROCS="swarmhud-failover-sim|swarmhud-link-sim|swarmhud-discover|target/release/swarmhud|tmp/s5b/contend_target|examples/s6_check"
pgrep -fl "$PROCS" > "$V/procs_before.txt"; st stray_processes_before "$(wc -l < "$V/procs_before.txt" | tr -d ' ')"
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok_before=/' | tee -a "$V/summary.env"

echo "== cargo build --release --workspace"
cargo build --release --workspace > "$V/build.log" 2>&1; st build "$?"; tail -1 "$V/build.log"
echo "== cargo clippy --workspace --all-targets -- -D warnings"
cargo clippy --workspace --all-targets -- -D warnings > "$V/clippy.log" 2>&1; st clippy "$?"; tail -1 "$V/clippy.log"
echo "== cargo test --workspace"
cargo test --workspace > "$V/test.log" 2>&1; st workspace_tests "$?"
grep -E "FAILED|panicked" "$V/test.log" | head -20
grep -E "^test result" "$V/test.log" | awk '{s+=$4; f+=$6} END {print "workspace_tests_passed=" s; print "workspace_tests_failed=" f}' | tee -a "$V/summary.env"

echo "== S6 repair tests (release, with measurements)"
cargo test --release -p swarmhud-repair -- --nocapture --test-threads 1 > "$V/repair_tests.log" 2>&1; st repair_tests "$?"
grep -E "^test |^S6 |^test result" "$V/repair_tests.log"
grep -E "^test result" "$V/repair_tests.log" | awk '{s+=$4; f+=$6} END {print "repair_tests_passed=" s; print "repair_tests_failed=" f}' | tee -a "$V/summary.env"

echo "== S6 measurements (s6_check, 20 s idle phase with a loaded slot)"
cargo build --release -p swarmhud-repair --example s6_check > "$V/s6_check_build.log" 2>&1
CK=target/release/examples/s6_check
rm -rf tmp/s6check
$CK tmp/s6check 20 > "$V/s6_check.txt" 2>&1 &
CPID=$!
for i in $(seq 1 100); do grep -q '^IDLE start' "$V/s6_check.txt" && break; sleep 0.2; done
tosec() { awk -F'[:.]' '{ if (NF==3) print $1*60+$2+$3/100; else print $1*3600+$2*60+$3+$4/100 }'; }
sleep 2; t0=$(ps -o time= -p $CPID | tr -d ' ' | tosec); sleep 15; t1=$(ps -o time= -p $CPID | tr -d ' ' | tosec)
wait $CPID; st s6_check "$?"
awk -v a=$t0 -v b=$t1 'BEGIN { printf "slot_idle_cpu_s=%.2f slot_idle_cpu_pct=%.3f\n", b-a, 100*(b-a)/15 }' | tee -a "$V/s6_check.txt"
cat "$V/s6_check.txt"
CRC=$(sed -nE 's/^install canonical -> bank ([AB]) gen ([0-9]+) crc32 ([0-9a-f]{8}).*/\3/p' "$V/s6_check.txt")
st canonical_crc32 "$CRC"

echo "== idle CPU of the release TUI (30 s)"
tools/idle_cpu.sh 30 > "$V/idle_tui.txt" 2>&1; st idle_tui "$?"
grep -E "avg_cpu_pct|rss_kib|still_running" "$V/idle_tui.txt"

echo "== LOCKED F2/F3 proposal mockups (not applied) -> golden/png/s6"
tools/s6_mockups.sh "$CRC" 1 A > "$V/mockups.log" 2>&1; st mockups "$?"
cat "$V/mockups.log"
# Proof that the production HUD is unchanged: the F2/F3 'before' captures still show the locked S1/S3 states.
grep -q "sandboxed app slot: not active yet (S6)" golden/verify/s6/mockups/f3_before.ansi && st f3_before_locked_text yes || st f3_before_locked_text no

echo "== regressions: full S5b gate (runs S5, S4 and S2 with real exit codes)"
tools/s5b_verify.sh > "$V/s5b_verify.log" 2>&1; st s5b_verify "$?"
grep -E "^(S5B_VERIFY|s5_verify|contention|manifest_ok|lock_gate_ok|keychain_unchanged|workspace_tests_passed)=|^PASS |^FAIL" "$V/s5b_verify.log"
grep -E "^S5_VERIFY=" golden/verify/s5/summary.env 2>/dev/null | sed 's/^/s5: /'
grep -E "^S4_VERIFY=" golden/verify/s4/summary.env 2>/dev/null | sed 's/^/s4: /'
grep -E "S2_VERIFY" golden/verify/s5/s2_verify.log 2>/dev/null | tail -1 | sed 's/^/s2: /'
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok=/' | tee -a "$V/summary.env"
grep -cE "^test .* ok$" golden/verify/s2/lock_gate.log | sed 's/^/lock_gate_ok=/' | tee -a "$V/summary.env"

kc_state > "$V/keychain_after.txt" 2>&1
if cmp -s "$V/keychain_before.txt" "$V/keychain_after.txt"; then st keychain_unchanged yes; else st keychain_unchanged no; diff "$V/keychain_before.txt" "$V/keychain_after.txt"; fi
pgrep -fl "$PROCS" > "$V/procs_after.txt"; st stray_processes_after "$(wc -l < "$V/procs_after.txt" | tr -d ' ')"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"

echo "== overall"
fail=0
for k in stray_processes_before build clippy workspace_tests workspace_tests_failed repair_tests repair_tests_failed s6_check idle_tui mockups s5b_verify stray_processes_after; do grep -q "^$k=0$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
grep -q '^S6_CHECK PASS$' "$V/s6_check.txt" || { echo "FAIL S6_CHECK"; fail=1; }
grep -q '^f3_before_locked_text=yes$' "$V/summary.env" || { echo "FAIL f3_before_locked_text"; fail=1; }
grep -q '^manifest_ok_before=24$' "$V/summary.env" || { echo "FAIL manifest_before"; fail=1; }
grep -q '^manifest_ok=24$' "$V/summary.env" || { echo "FAIL manifest"; fail=1; }
grep -q '^lock_gate_ok=4$' "$V/summary.env" || { echo "FAIL lock_gate"; fail=1; }
grep -q '^keychain_unchanged=yes$' "$V/summary.env" || { echo "FAIL keychain"; fail=1; }
if [ $fail -eq 0 ]; then st S6_VERIFY PASS; else st S6_VERIFY FAIL; fi
exit $fail
