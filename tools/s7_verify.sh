#!/bin/bash
# S7 verification: release build, clippy, workspace tests, the live S7 end-to-end 3-node sim (swarmhud-s7-sim: the
# canonical incident plus the 6 failure paths, with GET /swarm/status JSON and step timings), idle CPU of the release
# TUI, then the full S6 gate (which runs S5b -> S5 -> S4 -> S2 with their real exit codes; each PASS line is logged).
# Not self-gating; run it through bm-gate exactly once (plain slot):
#   /Users/grokbot/bin/bm-gate swarmhud-s7 -- nice -n 10 tools/s7_verify.sh
# No keychain is opened (sim keys are per-scenario files deleted after each run; login.keychain-db is only stat'ed;
# the temp-keychain test stays off). The HUD is unchanged (F2 OFF / F3 [OFF]; SIM transcript untouched).
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
unset SWARMHUD_TEMP_KEYCHAIN
V=golden/verify/s7
mkdir -p "$V" tmp
: > "$V/summary.env"
st() { echo "$1=$2" | tee -a "$V/summary.env"; }
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"; cargo clippy --version | tee -a "$V/toolchain.txt"
LK="$HOME/Library/Keychains/login.keychain-db"
kc_state() { stat -f 'login.keychain-db size=%z mtime=%m inode=%i' "$LK"; echo "search list:"; security list-keychains -d user; echo "default:"; security default-keychain -d user; }
kc_state > "$V/keychain_before.txt" 2>&1; cat "$V/keychain_before.txt"
PROCS="swarmhud-s7-sim|swarmhud-failover-sim|swarmhud-link-sim|swarmhud-discover|target/release/swarmhud|tmp/s5b/contend_target|examples/s6_check"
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
grep -E "^test (f[0-9]|canonical)" "$V/test.log"

echo "== live S7 end-to-end 3-node sim (all scenarios) -> $V/sim"
rm -rf "$V/sim"
target/release/swarmhud-s7-sim run "$V/sim" > "$V/sim.log" 2>&1; st s7_sim "$?"
cat "$V/sim.log"
cp "$V/sim/heal/status.json" "$V/status_heal.json" 2>/dev/null
cp "$V/sim/disagree/status.json" "$V/status_disagree.json" 2>/dev/null
grep -h "HTTP listening" "$V"/sim/*/node02.s7 | awk '{print $5}' | sort -u > "$V/http_addrs.txt"
if grep -qv '^127\.0\.0\.1:' "$V/http_addrs.txt" || [ ! -s "$V/http_addrs.txt" ]; then st http_loopback_only no; else st http_loopback_only yes; fi
ls "$V"/sim/*/*.sock 2>/dev/null | wc -l | tr -d ' ' | sed 's/^/leftover_sockets=/' | tee -a "$V/summary.env"
ls "$V"/sim/*/swarm.keys 2>/dev/null | wc -l | tr -d ' ' | sed 's/^/leftover_keyfiles=/' | tee -a "$V/summary.env"

echo "== idle CPU of the release TUI (30 s)"
tools/idle_cpu.sh 30 > "$V/idle_tui.txt" 2>&1; st idle_tui "$?"
grep -E "avg_cpu_pct|rss_kib|still_running" "$V/idle_tui.txt"

echo "== regressions: full S6 gate (runs S6, S5b, S5, S4 and S2 with real exit codes)"
tools/s6_verify.sh > "$V/s6_verify.log" 2>&1; st s6_verify "$?"
grep -E "^S6_VERIFY=" golden/verify/s6/summary.env | sed 's/^/s6: /'
grep -E "^S5B_VERIFY=" golden/verify/s5b/summary.env | sed 's/^/s5b: /'
grep -E "^S5_VERIFY=" golden/verify/s5/summary.env | sed 's/^/s5: /'
grep -E "^S4_VERIFY=" golden/verify/s4/summary.env | sed 's/^/s4: /'
grep -E "S2_VERIFY" golden/verify/s5/s2_verify.log | tail -1 | sed 's/^/s2: /'
grep -E "^PASS 20/20|^  (failover|failback|recover)" golden/verify/s5b/contention_20.txt
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok=/' | tee -a "$V/summary.env"
grep -cE "^test .* ok$" golden/verify/s2/lock_gate.log | sed 's/^/lock_gate_ok=/' | tee -a "$V/summary.env"

kc_state > "$V/keychain_after.txt" 2>&1
if cmp -s "$V/keychain_before.txt" "$V/keychain_after.txt"; then st keychain_unchanged yes; else st keychain_unchanged no; diff "$V/keychain_before.txt" "$V/keychain_after.txt"; fi
pgrep -fl "$PROCS" > "$V/procs_after.txt"; st stray_processes_after "$(wc -l < "$V/procs_after.txt" | tr -d ' ')"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"

echo "== overall"
fail=0
for k in stray_processes_before build clippy workspace_tests workspace_tests_failed s7_sim idle_tui s6_verify leftover_sockets leftover_keyfiles stray_processes_after; do grep -q "^$k=0$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
grep -q '^S7_SIM PASS' "$V/sim.log" || { echo "FAIL S7_SIM"; fail=1; }
grep -q '^http_loopback_only=yes$' "$V/summary.env" || { echo "FAIL http_loopback_only"; fail=1; }
grep -q '^S6_VERIFY=PASS$' golden/verify/s6/summary.env || { echo "FAIL S6_VERIFY"; fail=1; }
grep -q '^manifest_ok_before=24$' "$V/summary.env" || { echo "FAIL manifest_before"; fail=1; }
grep -q '^manifest_ok=24$' "$V/summary.env" || { echo "FAIL manifest"; fail=1; }
grep -q '^lock_gate_ok=4$' "$V/summary.env" || { echo "FAIL lock_gate"; fail=1; }
grep -q '^keychain_unchanged=yes$' "$V/summary.env" || { echo "FAIL keychain"; fail=1; }
if [ $fail -eq 0 ]; then st S7_VERIFY PASS; else st S7_VERIFY FAIL; fi
exit $fail
