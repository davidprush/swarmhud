#!/bin/bash
# S5 verification: multi-link choice, bounded failover, failback with hysteresis on the 3-node simulation (all links
# simulated with Unix-domain sockets: no NIC changes, no TCP/UDP ports), the SecItem keychain backend tests, the HUD NET
# line renders, then the full S4 and S2 gates. Not self-gating; run it through bm-gate exactly once (plain slot):
#   /Users/grokbot/bin/bm-gate swarmhud-s5 -- nice -n 10 tools/s5_verify.sh
# Keychain rule: nothing here opens a keychain. The login keychain file is only stat'ed, and the user search list and
# default are listed, before and after. The real temp-keychain test stays off (SWARMHUD_TEMP_KEYCHAIN is unset).
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
unset SWARMHUD_TEMP_KEYCHAIN
V=golden/verify/s5; P=golden/png/s5; PP=golden/png/s5_proposal
mkdir -p "$V" "$P" "$PP" tmp/s5
: > "$V/summary.env"
st() { echo "$1=$2" | tee -a "$V/summary.env"; }
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"
LK="$HOME/Library/Keychains/login.keychain-db"
kc_state() { stat -f 'login.keychain-db size=%z mtime=%m inode=%i' "$LK"; echo "search list:"; security list-keychains -d user; echo "default:"; security default-keychain -d user; }
kc_state > "$V/keychain_before.txt" 2>&1; cat "$V/keychain_before.txt"
PROCS="swarmhud-failover-sim|swarmhud-link-sim|target/release/swarmhud"
pgrep -fl "$PROCS" > "$V/procs_before.txt"; st stray_processes_before "$(wc -l < "$V/procs_before.txt" | tr -d ' ')"

echo "== no key material on any argv: no security CLI password paths left in the sources"
grep -rnE 'add-generic-password|find-generic-password|"-w"' crates --include=*.rs | grep -v "^crates/signing/tests/keychain_isolation.rs:" > "$V/argv_key_sites.txt"
st argv_key_sites "$(wc -l < "$V/argv_key_sites.txt" | tr -d ' ')"
grep -rn "Command::new" crates/signing --include=*.rs | tee "$V/signing_spawn_sites.txt"

echo "== S5 tests (release)"
cargo build --release -p swarmhud-transport -p swarmhud 2>&1 | tail -1
t=0
cargo test --release -p swarmhud-signing 2>&1 | tee "$V/test_signing.log" | grep -E "^test |^test result|panicked|^error"; [ "${PIPESTATUS[0]}" -eq 0 ] || t=1
cargo test --release -p swarmhud-transport --test s5_failover 2>&1 | tee "$V/test_s5_failover.log" | grep -E "^test |^test result|panicked|^error"; [ "${PIPESTATUS[0]}" -eq 0 ] || t=1
cargo test --release -p swarmhud --test s5_link 2>&1 | tee "$V/test_s5_link.log" | grep -E "^test |^test result|panicked|^error"; [ "${PIPESTATUS[0]}" -eq 0 ] || t=1
st s5_tests $t
cat "$V"/test_signing.log "$V"/test_s5_failover.log "$V"/test_s5_link.log | grep -cE "^test .* ok$" | sed 's/^/s5_tests_ok=/' | tee -a "$V/summary.env"

echo "== failover simulation: 3 nodes x TB/ETH/WIFI simulated links (unique folder under golden/verify/s5/runs/)"
SIM="golden/verify/s5/runs/$(date +%Y%m%d-%H%M%S)-$$"   # S5b: unique, preserved per run
target/release/swarmhud-failover-sim run "$SIM" > "$V/sim_summary.txt" 2>&1; st sim "$?"
sleep 1
echo "run folder: $SIM"; head -1 "$V/sim_summary.txt"; grep '^TIMINGS' "$V/sim_summary.txt"; grep '^FAIL' "$V/sim_summary.txt"
grep -c '^PASS' "$V/sim_summary.txt" | sed 's/^/sim_checks_pass=/' | tee -a "$V/summary.env"
grep -c '^FAIL' "$V/sim_summary.txt" | sed 's/^/sim_checks_fail=/' | tee -a "$V/summary.env"
rm -rf "$V/sim_logs"; mkdir -p "$V/sim_logs"; cp "$SIM"/* "$V/sim_logs/" 2>/dev/null
for n in 1 2 3; do echo "-- node0$n.links (SWITCH/HUD/RESEND)"; grep -E " SWITCH | HUD | RESEND " "$SIM/node0$n.links" | tr '\n' ';' | cut -c1-1500; echo; tail -1 "$SIM/node0$n.events"; done

echo "== HUD NET line renders (existing tokens only) -> $P"
BIN=target/release/swarmhud; PY=tools/venv/bin/python3
FONT_PX=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
rr=0
render() { $BIN --dump-json huddy 128x40 "$@" > "$P/$NAME.json" || rr=1; $BIN --dump-text huddy 128x40 "$@" > "$P/$NAME.txt" || rr=1
  $PY tools/render_png.py "$P/$NAME.json" $FONT_PX 16 8 16 "$P/$NAME.png" --baseline 12 > /dev/null || rr=1
  echo "$NAME: $(grep -o 'NET: [^│]*' "$P/$NAME.txt" | sed 's/ *$//')"; }
for k in tb eth wifi offline; do NAME=net_$k; render --link $k; done
# The node 1 sequence from the simulation: each frame uses the link log up to that HUD change.
L="$SIM/node01.links"; seq_ok=1; i=0
for pair in 01_tb:TB 02_failover_eth:ETH 03_failover_wifi:WIFI 04_all_down:OFFLINE 05_recover_wifi:WIFI 06_failback_eth:ETH 07_failback_tb:TB; do
  name=${pair%%:*}; want=${pair##*:}; i=$((i+1))
  n=$(awk -v k="$i" '$1>=12000 && $2=="HUD" {c++; if (c==k) {print NR; exit}}' "$L")
  if [ -z "$n" ]; then echo "missing HUD change $i ($want)"; seq_ok=0; continue; fi
  head -n "$n" "$L" > "tmp/s5/$name.links"
  got=$(tail -1 "tmp/s5/$name.links" | awk '{print $3}'); [ "$got" = "$want" ] || { echo "HUD change $i is $got, want $want"; seq_ok=0; }
  echo -n "(t=$(tail -1 "tmp/s5/$name.links" | awk '{print $1}')ms) "; NAME=s5_$name; render --link-log "tmp/s5/$name.links"
done
st hud_sequence_ok $seq_ok
st renders $rr
echo "== S5 proposal mockups (approved 2026-12-16 21:17 ET as S5-NET-CRC-DROP; kept as the reference) -> $PP"
for k in eth wifi; do
  K=$(echo $k | tr a-z A-Z)
  $PY tools/s5_net_proposal.py "$P/net_tb.json" "$P/net_$k.json" "$K" "$PP/net_$k.proposal.json" && $PY tools/render_png.py "$PP/net_$k.proposal.json" $FONT_PX 16 8 16 "$PP/net_$k.proposal.png" --baseline 12 > /dev/null
done

echo "== full S4 verification (includes an S2 run)"
tools/s4_verify.sh > "$V/s4_verify.log" 2>&1; st s4_verify "$?"
grep -E "^S4_VERIFY|^FAIL" "$V/s4_verify.log"
echo "== full S2 verification (real exit code)"
tools/s2_verify.sh > "$V/s2_verify.log" 2>&1; st s2_verify "$?"
tail -12 "$V/s2_verify.log"
grep -E "^test result" golden/verify/s2/lock_gate.log | tee "$V/lock_gate_result.txt"
grep -cE "^test .* ok$" golden/verify/s2/lock_gate.log | sed 's/^/lock_gate_ok=/' | tee -a "$V/summary.env"
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok=/' | tee -a "$V/summary.env"

kc_state > "$V/keychain_after.txt" 2>&1
if cmp -s "$V/keychain_before.txt" "$V/keychain_after.txt"; then st keychain_unchanged yes; else st keychain_unchanged no; diff "$V/keychain_before.txt" "$V/keychain_after.txt"; fi
pgrep -fl "$PROCS" > "$V/procs_after.txt"; st stray_processes_after "$(wc -l < "$V/procs_after.txt" | tr -d ' ')"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"

echo "== overall"
fail=0
for k in stray_processes_before argv_key_sites s5_tests sim sim_checks_fail renders s4_verify s2_verify stray_processes_after; do grep -q "^$k=0$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
grep -q '^hud_sequence_ok=1$' "$V/summary.env" || { echo "FAIL hud_sequence"; fail=1; }
grep -q '^lock_gate_ok=4$' "$V/summary.env" || { echo "FAIL lock_gate"; fail=1; }
grep -q '^manifest_ok=24$' "$V/summary.env" || { echo "FAIL manifest"; fail=1; }
grep -q '^keychain_unchanged=yes$' "$V/summary.env" || { echo "FAIL keychain"; fail=1; }
if [ $fail -eq 0 ]; then st S5_VERIFY PASS; else st S5_VERIFY FAIL; fi
exit $fail
