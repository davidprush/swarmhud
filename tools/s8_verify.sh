#!/bin/bash
# S8 verification: release build, clippy, workspace tests (incl. the witness-hash fix), the S8 3-process real-socket
# run (3 consecutive runs with timings, real SecItem test keychain, real GET /swarm/status, heal + failover), the
# fleet paste-block lint + fixture tests (4 Macs, install + undo), idle CPU/RSS of the release TUI, then the full S7
# gate (which chains S6 -> S5b -> S5 -> S4 -> S2 with real exit codes) and the global invariants.
# Not self-gating; run it through bm-gate exactly once (plain slot):
#   /Users/grokbot/bin/bm-gate swarmhud-s8 -- nice -n 10 tools/s8_verify.sh
# Network: read-only discovery of en5; sockets are bound to existing addresses only (no interface is changed).
# If the macOS Application Firewall is on and swarmhud-s8-net is not in its allow list, inbound en5 flows of this
# unsigned binary are held for a user decision, so the 3 runs use the loopback pair (lo0a primary, lo0b fallback) and
# en5 is reported as blocked; with the binary allowed they run on en5 (primary) + lo0 (fallback).
# Keychain: one temporary keychain file per run inside golden/verify/s8/net (SecKeychainCreate, never added to the
# search list, deleted at the end of the run); login.keychain-db is only stat'ed.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s8
mkdir -p "$V" tmp
: > "$V/summary.env"
st() { echo "$1=$2" | tee -a "$V/summary.env"; }
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"; cargo clippy --version | tee -a "$V/toolchain.txt"
LK="$HOME/Library/Keychains/login.keychain-db"
kc_state() { stat -f 'login.keychain-db size=%z mtime=%m inode=%i' "$LK"; echo "search list:"; security list-keychains -d user; echo "default:"; security default-keychain -d user; }
kc_state > "$V/keychain_before.txt" 2>&1; cat "$V/keychain_before.txt"
ifconfig -a > "$V/ifconfig_before.txt" 2>&1
norm() { grep -vE "^\s*(nd6 options|ether|media|status)" "$1" | grep -E "^[a-z]|flags=|inet6? " | sed -E 's/ (scopeid|secured|dynamic|autoconf|temporary)[^ ]*//g'; }
PROCS="swarmhud-s8-net|swarmhud-s7-sim|swarmhud-failover-sim|swarmhud-link-sim|swarmhud-discover|target/release/swarmhud|tmp/s5b/contend_target|examples/s6_check"
pgrep -fl "$PROCS" > "$V/procs_before.txt"; st stray_processes_before "$(wc -l < "$V/procs_before.txt" | tr -d ' ')"
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok_before=/' | tee -a "$V/summary.env"
if [ -e tmp/s7bm_list.tgz ]; then st s7bm_list_absent no; else st s7bm_list_absent yes; fi

echo "== read-only en5 check (swarmhud-discover + ipconfig getifaddr)"
cargo build --release --workspace > "$V/build.log" 2>&1; st build "$?"; tail -1 "$V/build.log"
target/release/swarmhud-discover > "$V/discover.txt" 2>&1
EN5=$(ipconfig getifaddr en5 2>/dev/null || true)
grep -E "^ *en5|KIND ETH|LINKS" "$V/discover.txt" | head -5
if [ -n "$EN5" ] && grep -q "en5" "$V/discover.txt" && ifconfig en5 | grep -q "status: active"; then st en5_up yes; else st en5_up no; fi
st en5_ipv4 "${EN5:-none}"

echo "== cargo clippy --workspace --all-targets -- -D warnings"
cargo clippy --workspace --all-targets -- -D warnings > "$V/clippy.log" 2>&1; st clippy "$?"; tail -1 "$V/clippy.log"
echo "== cargo test --workspace"
cargo test --workspace > "$V/test.log" 2>&1; st workspace_tests "$?"
grep -E "FAILED|panicked" "$V/test.log" | head -20
grep -E "^test result" "$V/test.log" | awk '{s+=$4; f+=$6} END {print "workspace_tests_passed=" s; print "workspace_tests_failed=" f}' | tee -a "$V/summary.env"
grep -E "^test (agents::tests::witness_reason_is_not_doubled|f4_witness_disagreement_rolls_back|tests::primary_address_and_link_names) " "$V/test.log"
c=$(grep -cE "^test (agents::tests::witness_reason_is_not_doubled|f4_witness_disagreement_rolls_back) \.\.\. ok$" "$V/test.log"); st witness_hash_tests_ok "$c"

echo "== macOS Application Firewall (read-only)"
FW=/usr/libexec/ApplicationFirewall/socketfilterfw
$FW --getglobalstate > "$V/alf.txt" 2>&1; $FW --getstealthmode >> "$V/alf.txt" 2>&1
$FW --listapps 2>/dev/null | grep -A1 "swarmhud-s8-net" >> "$V/alf.txt" || true
cat "$V/alf.txt"
if grep -q "State = 0" "$V/alf.txt" || grep -A1 "swarmhud-s8-net" "$V/alf.txt" | grep -q "Allow incoming"; then st en5_allowed yes; else st en5_allowed no; fi
if grep -q '^en5_allowed=yes$' "$V/summary.env" && grep -q '^en5_up=yes$' "$V/summary.env"; then PRIMARY=$EN5; st net_mode "en5+lo0"; else PRIMARY=127.0.0.1; st net_mode "lo0a+lo0b (en5 held by the macOS firewall)"; fi

echo "== S8 real 3-process run x3 (primary $PRIMARY) -> $V/net"
rm -rf "$V/net"
target/release/swarmhud-s8-net run "$PWD/$V/net" 3 "$PRIMARY" > "$V/net.log" 2>&1; st s8_net "$?"
cat "$V/net.log"
cp "$V/net/run1/status.json" "$V/status_run1.json" 2>/dev/null
cat "$V"/net/run*/keychain_proof.txt > "$V/keychain_proof.txt" 2>/dev/null
lsof -nP -i4 -c swarmhud 2>/dev/null | grep -c swarmhud | sed 's/^/leftover_sockets=/' | tee -a "$V/summary.env"
find "$V/net" \( -name "*.keychain*" -o -name "swarm.keys" -o -name "swarmhud-kc-*" \) | wc -l | tr -d ' ' | sed 's/^/leftover_keyfiles=/' | tee -a "$V/summary.env"

echo "== fleet paste blocks: lint + fixtures (AlphaPro, AirHub, AirClient, BotMachine; install + undo)"
tools/s8_fleet_fixture_test.sh > "$V/fleet_fixtures.log" 2>&1; st fleet_fixtures "$?"
grep -E "^FLEET_|^LINT_FAILED|^FAIL" "$V/fleet_fixtures.log"
grep -c "^PASS" "$V/fleet_fixtures.log" | sed 's/^/fleet_pass_lines=/' | tee -a "$V/summary.env"

echo "== idle CPU of the release TUI (30 s)"
tools/idle_cpu.sh 30 > "$V/idle_tui.txt" 2>&1; st idle_tui "$?"
grep -E "avg_cpu_pct|rss_kib|still_running" "$V/idle_tui.txt"

echo "== regressions: full S7 gate (runs S7, S6, S5b, S5, S4 and S2 with real exit codes)"
tools/s7_verify.sh > "$V/s7_verify.log" 2>&1; st s7_verify "$?"
grep -E "^S7_VERIFY=" golden/verify/s7/summary.env | sed 's/^/s7: /'
grep -E "^S6_VERIFY=" golden/verify/s6/summary.env | sed 's/^/s6: /'
grep -E "^S5B_VERIFY=" golden/verify/s5b/summary.env | sed 's/^/s5b: /'
grep -E "^S5_VERIFY=" golden/verify/s5/summary.env | sed 's/^/s5: /'
grep -E "^S4_VERIFY=" golden/verify/s4/summary.env | sed 's/^/s4: /'
grep -E "S2_VERIFY" golden/verify/s5/s2_verify.log | tail -1 | sed 's/^/s2: /'
grep -E "^S7_SIM" golden/verify/s7/sim.log
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok=/' | tee -a "$V/summary.env"
grep -cE "^test .* ok$" golden/verify/s2/lock_gate.log | sed 's/^/lock_gate_ok=/' | tee -a "$V/summary.env"
if [ -e tmp/s7bm_list.tgz ]; then st s7bm_list_absent_after no; else st s7bm_list_absent_after yes; fi

ifconfig -a > "$V/ifconfig_after.txt" 2>&1
if diff <(norm "$V/ifconfig_before.txt") <(norm "$V/ifconfig_after.txt") > "$V/ifconfig_diff.txt"; then st interfaces_unchanged yes; else st interfaces_unchanged no; cat "$V/ifconfig_diff.txt"; fi
kc_state > "$V/keychain_after.txt" 2>&1
if cmp -s "$V/keychain_before.txt" "$V/keychain_after.txt"; then st keychain_unchanged yes; else st keychain_unchanged no; diff "$V/keychain_before.txt" "$V/keychain_after.txt"; fi
pgrep -fl "$PROCS" > "$V/procs_after.txt"; st stray_processes_after "$(wc -l < "$V/procs_after.txt" | tr -d ' ')"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"

echo "== overall"
fail=0
for k in stray_processes_before build clippy workspace_tests workspace_tests_failed s8_net fleet_fixtures idle_tui s7_verify leftover_sockets leftover_keyfiles stray_processes_after; do grep -q "^$k=0$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
grep -q '^S8_NET PASS runs=3 failed_checks=0$' "$V/net.log" || { echo "FAIL S8_NET"; fail=1; }
grep -q '^witness_hash_tests_ok=2$' "$V/summary.env" || { echo "FAIL witness_hash tests"; fail=1; }
grep -q '^FLEET_FIXTURES PASS$' "$V/fleet_fixtures.log" || { echo "FAIL FLEET_FIXTURES"; fail=1; }
grep -q '^S7_VERIFY=PASS$' golden/verify/s7/summary.env || { echo "FAIL S7_VERIFY"; fail=1; }
grep -q '^S6_VERIFY=PASS$' golden/verify/s6/summary.env || { echo "FAIL S6_VERIFY"; fail=1; }
grep -q '^manifest_ok_before=24$' "$V/summary.env" || { echo "FAIL manifest_before"; fail=1; }
grep -q '^manifest_ok=24$' "$V/summary.env" || { echo "FAIL manifest"; fail=1; }
grep -q '^lock_gate_ok=4$' "$V/summary.env" || { echo "FAIL lock_gate"; fail=1; }
grep -q '^en5_up=yes$' "$V/summary.env" || { echo "FAIL en5_up"; fail=1; }
for k in interfaces_unchanged keychain_unchanged s7bm_list_absent s7bm_list_absent_after; do grep -q "^$k=yes$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
if [ $fail -eq 0 ]; then st S8_VERIFY PASS; else st S8_VERIFY FAIL; fi
if grep -q '^en5_allowed=yes$' "$V/summary.env"; then st S8_EN5 RAN; else st S8_EN5 BLOCKED_BY_MACOS_FIREWALL; fi
exit $fail
