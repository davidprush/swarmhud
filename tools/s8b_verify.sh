#!/bin/bash
# S8b verification: everything tools/s8_verify.sh checks, plus the S8b additions:
#   - rustdoc warnings (cargo doc --no-deps --workspace) and the CLI help/usage tests (crates/*/tests/s8b_cli.rs)
#   - tools/s8_fleet_build.sh: ad-hoc signs every payload binary with Identifier=com.davidrush.swarmhud.node and
#     re-pins docs/S8_FLEET_PASTE_BLOCKS.md; the payload binaries are then checked with codesign --verify --strict and
#     codesign -dv
#   - the extended fleet fixtures (Application Firewall on / off / existing blocked / existing allowed rule, byte-exact
#     undo, own typed phrases, firewall and stealth never turned off, BotMachine never touches the firewall), all with
#     sudo and socketfilterfw as fixture shims (no sudo is ever run here; the real firewall is only read)
#   - the S8 3-process run (3 runs), release TUI idle CPU/RSS, then the full S7 gate (S7 -> S6 -> S5b -> S5 -> S4 -> S2)
#     and the global invariants (24/24 locked goldens, lock gate 4/4, interfaces and login keychain unchanged, no
#     leftover sockets, keyfiles or processes).
# Not self-gating; run it through bm-gate exactly once (plain slot):
#   /Users/grokbot/bin/bm-gate swarmhud-s8b -- nice -n 10 tools/s8b_verify.sh
# Network: read-only discovery of en5; sockets are bound to existing addresses only (no interface is changed).
# BotMachine's Application Firewall is left alone (read-only), so the 3 runs use the loopback pair (lo0a primary, lo0b
# fallback) unless swarmhud-s8-net is already allowed there; en5 runs move to the fleet stage.
# Keychain: one temporary keychain file per run inside golden/verify/s8b/net (never added to the search list, deleted at
# the end of the run); login.keychain-db is only stat'ed.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s8b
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

echo "== cargo doc --no-deps --workspace (rustdoc warnings)"
cargo doc --no-deps --workspace > "$V/doc.log" 2>&1; st doc "$?"
grep -c '^warning' "$V/doc.log" | sed 's/^/rustdoc_warnings=/' | tee -a "$V/summary.env"

echo "== fleet build: sign (com.davidrush.swarmhud.node) + re-pin docs/S8_FLEET_PASTE_BLOCKS.md"
tools/s8_fleet_build.sh > "$V/fleet_build.log" 2>&1; st fleet_build "$?"
cat "$V/fleet_build.log"
CS=tmp/s8b_codesign; rm -rf "$CS"; mkdir -p "$CS"; tar -xzf tools/fleet/swarmhud-s8-payload.tgz -C "$CS"
: > "$V/codesign.txt"; csok=0
for b in swarmhud swarmhud-discover swarmhud-s7-sim swarmhud-s8-net; do
  f=$CS/swarmhud-s8/bin/$b
  if codesign --verify --strict --verbose=2 "$f" >> "$V/codesign.txt" 2>&1; then vr=ok; else vr=FAIL; fi
  id=$(codesign -dv "$f" 2>&1 | sed -n 's/^Identifier=//p'); sig=$(codesign -dv "$f" 2>&1 | sed -n 's/^Signature=//p')
  echo "$b: verify --strict $vr; Identifier=$id; Signature=$sig" | tee -a "$V/codesign.txt"
  if [ $vr = ok ] && [ "$id" = com.davidrush.swarmhud.node ]; then csok=$((csok+1)); fi
done
rm -rf "$CS"; st codesign_ok "$csok"
grep -E '^(fleet_script_sha256|payload_sha256)=' "$V/fleet_build.log" | tee -a "$V/summary.env"

echo "== cargo clippy --workspace --all-targets -- -D warnings"
cargo clippy --workspace --all-targets -- -D warnings > "$V/clippy.log" 2>&1; st clippy "$?"; tail -1 "$V/clippy.log"
echo "== cargo test --workspace"
cargo test --workspace > "$V/test.log" 2>&1; st workspace_tests "$?"
grep -E "FAILED|panicked" "$V/test.log" | head -20
grep -E "^test result" "$V/test.log" | awk '{s+=$4; f+=$6} END {print "workspace_tests_passed=" s; print "workspace_tests_failed=" f}' | tee -a "$V/summary.env"
grep -E "^test (agents::tests::witness_reason_is_not_doubled|f4_witness_disagreement_rolls_back|tests::primary_address_and_link_names) " "$V/test.log"
c=$(grep -cE "^test (help_goes_to_stdout_with_exit_0|usage_errors_name_the_problem_and_exit_2|dump_size_is_optional_and_an_option_after_the_theme_is_not_swallowed|live_hud_without_a_tty_exits_1_with_a_clear_message|help_and_usage_errors|discover_help_and_usage_errors|sims_help_and_usage_errors) \.\.\. ok$" "$V/test.log"); st cli_tests_ok "$c"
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

echo "== fleet paste blocks: lint + fixtures (4 Macs install + undo; firewall on/off/existing blocked/existing allowed)"
tools/s8_fleet_fixture_test.sh > "$V/fleet_fixtures.log" 2>&1; st fleet_fixtures "$?"
grep -E "^FLEET_|^LINT_FAILED|^FAIL" "$V/fleet_fixtures.log"
grep -c "^PASS" "$V/fleet_fixtures.log" | sed 's/^/fleet_pass_lines=/' | tee -a "$V/summary.env"
grep -ciE "^PASS .*firewall" "$V/fleet_fixtures.log" | sed 's/^/fleet_firewall_pass_lines=/' | tee -a "$V/summary.env"
if [ -e tmp/s8fleet_fx ]; then st fleet_fixture_dir_removed no; else st fleet_fixture_dir_removed yes; fi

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
for k in stray_processes_before build doc rustdoc_warnings fleet_build clippy workspace_tests workspace_tests_failed s8_net fleet_fixtures idle_tui s7_verify leftover_sockets leftover_keyfiles stray_processes_after; do grep -q "^$k=0$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
grep -q '^S8_NET PASS runs=3 failed_checks=0$' "$V/net.log" || { echo "FAIL S8_NET"; fail=1; }
grep -q '^witness_hash_tests_ok=2$' "$V/summary.env" || { echo "FAIL witness_hash tests"; fail=1; }
grep -q '^cli_tests_ok=7$' "$V/summary.env" || { echo "FAIL cli tests"; fail=1; }
grep -q '^codesign_ok=4$' "$V/summary.env" || { echo "FAIL codesign"; fail=1; }
grep -q '^LINT_FAILED=0$' "$V/fleet_fixtures.log" || { echo "FAIL LINT_FAILED"; fail=1; }
grep -q '^FLEET_FIXTURES PASS$' "$V/fleet_fixtures.log" || { echo "FAIL FLEET_FIXTURES"; fail=1; }
grep -q '^S7_VERIFY=PASS$' golden/verify/s7/summary.env || { echo "FAIL S7_VERIFY"; fail=1; }
grep -q '^S6_VERIFY=PASS$' golden/verify/s6/summary.env || { echo "FAIL S6_VERIFY"; fail=1; }
grep -q '^manifest_ok_before=24$' "$V/summary.env" || { echo "FAIL manifest_before"; fail=1; }
grep -q '^manifest_ok=24$' "$V/summary.env" || { echo "FAIL manifest"; fail=1; }
grep -q '^lock_gate_ok=4$' "$V/summary.env" || { echo "FAIL lock_gate"; fail=1; }
grep -q '^en5_up=yes$' "$V/summary.env" || { echo "FAIL en5_up"; fail=1; }
for k in interfaces_unchanged keychain_unchanged s7bm_list_absent s7bm_list_absent_after fleet_fixture_dir_removed; do grep -q "^$k=yes$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
if [ $fail -eq 0 ]; then st S8B_VERIFY PASS; else st S8B_VERIFY FAIL; fi
if grep -q '^en5_allowed=yes$' "$V/summary.env"; then st S8_EN5 RAN; else st S8_EN5 BLOCKED_BY_MACOS_FIREWALL; fi
exit $fail
