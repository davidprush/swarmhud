#!/bin/bash
# S4 verification: signed messaging over one link (proto + signing + transport), the live 3-node simulation, and the
# full S2 gate. Not self-gating; run it through bm-gate exactly once (plain slot):
#   /Users/grokbot/bin/bm-gate swarmhud-s4 -- nice -n 10 tools/s4_verify.sh
# Keychain rule: no test reads or writes a real keychain. This script only records the login keychain file's metadata
# (stat; the file is never opened) and the user keychain search list / default before and after, and compares them.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s4; mkdir -p "$V" tmp/s4
: > "$V/summary.env"
st() { echo "$1=$2" | tee -a "$V/summary.env"; }
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"
LK="$HOME/Library/Keychains/login.keychain-db"
kc_state() { stat -f 'login.keychain-db size=%z mtime=%m inode=%i' "$LK"; echo "search list:"; security list-keychains -d user; echo "default:"; security default-keychain -d user; }
kc_state > "$V/keychain_before.txt" 2>&1
cat "$V/keychain_before.txt"

echo "== production Keychain store is not used by any test or binary (except the should_panic guard test)"
grep -rn "user_default()" crates --include=*.rs | grep -v "^crates/signing/src/keychain.rs:" | grep -v "fn user_keychain_store_refuses_to_exist_in_tests" > "$V/user_default_uses.txt"
st user_default_uses_outside_store "$(wc -l < "$V/user_default_uses.txt" | tr -d ' ')"
grep -rln "TempKeychain::create\|create-keychain" crates --include=*.rs | tee "$V/temp_keychain_sites.txt"

echo "== S4 crates: tests (proto, signing, transport)"
cargo build --release -p swarmhud-transport 2>&1 | tail -1
cargo test --release -p swarmhud-proto -p swarmhud-signing -p swarmhud-transport 2>&1 | tee "$V/s4_tests.log" | grep -E "^test |^test result|panicked|^error"; st s4_tests "${PIPESTATUS[0]}"
grep -cE "^test .* ok$" "$V/s4_tests.log" | sed 's/^/s4_tests_ok=/' | tee -a "$V/summary.env"

echo "== live 3-node simulation over one link (Unix-domain switch in tmp/s4/sim_run; no TCP/UDP ports)"
SIM="golden/verify/s4/runs/$(date +%Y%m%d-%H%M%S)-$$"   # S5b: unique, preserved per run
pgrep -fl swarmhud-link-sim > "$V/procs_before.txt"; st sim_processes_before "$(wc -l < "$V/procs_before.txt" | tr -d ' ')"
target/release/swarmhud-link-sim run "$SIM" 7000 > "$V/sim_summary.txt" 2>&1; st sim "$?"
sleep 1
pgrep -fl swarmhud-link-sim > "$V/procs_after.txt"; st sim_processes_left "$(wc -l < "$V/procs_after.txt" | tr -d ' ')"
rm -rf "$V/sim_logs"; mkdir -p "$V/sim_logs"
cp "$SIM"/node0?.log "$SIM"/node0?.events "$SIM"/attack.log "$SIM"/hub.out "$SIM"/summary.txt "$V/sim_logs/"
ls "$SIM" | tr '\n' ' '; echo
head -1 "$V/sim_summary.txt"; grep -c '^PASS' "$V/sim_summary.txt" | sed 's/^/sim_checks_pass=/' | tee -a "$V/summary.env"; grep '^FAIL' "$V/sim_summary.txt"
for n in 1 2 3; do echo "-- node0$n.log"; grep -v "^SW STAT" "$SIM/node0$n.log"; grep "^SW STAT" "$SIM/node0$n.log" | tail -1; done
cat "$SIM/hub.out"

echo "== full S2 verification"
tools/s2_verify.sh > "$V/s2_verify.log" 2>&1; st s2_verify "$?"
tail -14 "$V/s2_verify.log"
grep -E "^test result|unapproved" golden/verify/s2/lock_gate.log
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok=/' | tee -a "$V/summary.env"

kc_state > "$V/keychain_after.txt" 2>&1
if cmp -s "$V/keychain_before.txt" "$V/keychain_after.txt"; then st keychain_unchanged yes; else st keychain_unchanged no; diff "$V/keychain_before.txt" "$V/keychain_after.txt"; fi
pgrep -fl "swarmhud-link-sim|target/release/swarmhud" || echo "no SwarmHUD processes left"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"

echo "== overall"
fail=0
for k in user_default_uses_outside_store s4_tests sim sim_processes_left s2_verify; do grep -q "^$k=0$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
for k in build test lock_gate clippy clippy_plain renders; do grep -q "^$k=0$" golden/verify/s2/summary.env || { echo "FAIL s2 $k"; fail=1; }; done
grep -q '^manifest_ok=24$' "$V/summary.env" || { echo "FAIL manifest"; fail=1; }
grep -q '^keychain_unchanged=yes$' "$V/summary.env" || { echo "FAIL keychain"; fail=1; }
if [ $fail -eq 0 ]; then st S4_VERIFY PASS; else st S4_VERIFY FAIL; fi
exit $fail
