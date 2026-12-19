#!/bin/bash
# S5b verification: clippy + workspace tests, live read-only interface discovery on this Mac, 20 consecutive contended
# failover simulations in unique preserved folders, the S5-NET-CRC-DROP NET row renders, then the full S5 gate (which
# runs S4 and S2 with their real exit codes). Not self-gating; run it through bm-gate exactly once (plain slot):
#   /Users/grokbot/bin/bm-gate swarmhud-s5b -- nice -n 10 tools/s5b_verify.sh
# Read-only rules: discovery only reads (getifaddrs, SystemConfiguration getters, SIOCGIFMEDIA get); no interface is
# changed. No keychain is opened (login.keychain-db is only stat'ed; the temp-keychain test stays off).
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
unset SWARMHUD_TEMP_KEYCHAIN
V=golden/verify/s5b; P=golden/png/s5b
mkdir -p "$V" "$P" "$V/ref"
: > "$V/summary.env"
st() { echo "$1=$2" | tee -a "$V/summary.env"; }
date '+started %Y-%m-%d %H:%M:%S %Z' | tee "$V/when.txt"
rustc --version | tee "$V/toolchain.txt"; cargo clippy --version | tee -a "$V/toolchain.txt"
LK="$HOME/Library/Keychains/login.keychain-db"
kc_state() { stat -f 'login.keychain-db size=%z mtime=%m inode=%i' "$LK"; echo "search list:"; security list-keychains -d user; echo "default:"; security default-keychain -d user; }
kc_state > "$V/keychain_before.txt" 2>&1; cat "$V/keychain_before.txt"
PROCS="swarmhud-failover-sim|swarmhud-link-sim|swarmhud-discover|target/release/swarmhud|tmp/s5b/contend_target"
pgrep -fl "$PROCS" > "$V/procs_before.txt"; st stray_processes_before "$(wc -l < "$V/procs_before.txt" | tr -d ' ')"
ifconfig -a > "$V/ifconfig_before.txt" 2>&1

echo "== cargo clippy --workspace --all-targets -- -D warnings"
cargo clippy --workspace --all-targets -- -D warnings > "$V/clippy.log" 2>&1; st clippy "$?"
tail -2 "$V/clippy.log"
echo "== cargo test --workspace"
cargo test --workspace > "$V/test.log" 2>&1; st workspace_tests "$?"
grep -E "^test result|FAILED|panicked" "$V/test.log" | grep -vE "ok. 0 passed" | head -40
grep -E "^test result" "$V/test.log" | awk '{s+=$4; f+=$6} END {print "workspace_tests_passed=" s; print "workspace_tests_failed=" f}' | tee -a "$V/summary.env"
cargo build --release 2>&1 | tail -1

echo "== live read-only interface discovery (this host)"
target/release/swarmhud-discover --watch 5 > "$V/discovery.txt" 2>&1; st discovery "$?"
cat "$V/discovery.txt"
ifconfig -a > "$V/ifconfig_after.txt" 2>&1
# Read-only proof: the interface table is the same after discovery (addresses, flags, status; counters excluded).
norm() { grep -vE "^\s*(nd6 options|ether|media|status)" "$1" | grep -E "^[a-z]|flags=|inet6? " | sed -E 's/ (scopeid|secured|dynamic|autoconf|temporary)[^ ]*//g'; }
if diff <(norm "$V/ifconfig_before.txt") <(norm "$V/ifconfig_after.txt") > "$V/ifconfig_diff.txt"; then st interfaces_unchanged yes; else st interfaces_unchanged no; cat "$V/ifconfig_diff.txt"; fi

echo "== S5-NET-CRC-DROP renders -> $P (compared with the S5 renders and the approved mockups)"
BIN=target/release/swarmhud; PY=tools/venv/bin/python3
FONT_PX=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
for f in net_tb net_offline net_eth net_wifi; do [ -f "$V/ref/s5_$f.png" ] || cp "golden/png/s5/$f.png" "$V/ref/s5_$f.png"; done
for k in eth wifi; do [ -f "$V/ref/proposal_net_$k.png" ] || cp "golden/png/s5_proposal/net_$k.proposal.png" "$V/ref/proposal_net_$k.png"; done
rr=0
for k in tb eth wifi offline; do
  $BIN --dump-json huddy 128x40 --link $k > "$P/net_$k.json" || rr=1
  $BIN --dump-text huddy 128x40 --link $k > "$P/net_$k.txt" || rr=1
  $PY tools/render_png.py "$P/net_$k.json" $FONT_PX 16 8 16 "$P/net_$k.png" --baseline 12 > /dev/null || rr=1
  echo "net_$k: $(grep -o 'NET: [^│]*' "$P/net_$k.txt" | sed 's/ *$//')"
done
st renders $rr
$PY - "$P" "$V/ref" <<'PY' | tee "$V/render_compare.txt"
import sys, hashlib
from PIL import Image, ImageChops
p, ref = sys.argv[1], sys.argv[2]
def same_pixels(a, b):
    A, B = Image.open(a).convert("RGB"), Image.open(b).convert("RGB")
    return A.size == B.size and ImageChops.difference(A, B).getbbox() is None
def sha(f): return hashlib.sha256(open(f, "rb").read()).hexdigest()[:16]
ok = True
for k in ("tb", "offline"):
    a, b = f"{p}/net_{k}.png", f"{ref}/s5_net_{k}.png"
    r = sha(a) == sha(b); ok &= r
    print(f"net_{k}.png byte-identical to S5 render: {'yes' if r else 'NO'} ({sha(a)} vs {sha(b)})")
for k in ("eth", "wifi"):
    a, b = f"{p}/net_{k}.png", f"{ref}/proposal_net_{k}.png"
    r = same_pixels(a, b); ok &= r
    print(f"net_{k}.png pixel-identical to approved mockup proposal_net_{k}.png: {'yes' if r else 'NO'}")
print("render_compare_ok=" + ("1" if ok else "0"))
PY
grep -h '^render_compare_ok=' "$V/render_compare.txt" >> "$V/summary.env"

echo "== 20 consecutive contended failover simulations (unique folders under $V/runs/)"
tools/s5b_contention.sh 20 > "$V/contention.log" 2>&1; st contention "$?"
cat "$V/contention_20.txt"

echo "== full S5 verification (runs S4 and S2 with real exit codes)"
tools/s5_verify.sh > "$V/s5_verify.log" 2>&1; st s5_verify "$?"
grep -E "^(S5_VERIFY|s4_verify|S4_VERIFY|s2_verify|lock_gate_ok|manifest_ok|keychain_unchanged|sim_checks_pass|sim_checks_fail)=|^FAIL" "$V/s5_verify.log"
grep -E "^S4_VERIFY=|^keychain_unchanged=" golden/verify/s4/summary.env | sed 's/^/s4: /'
tail -9 golden/verify/s5/s2_verify.log | grep -E "=|S2_VERIFY"
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$') | sed 's/^/manifest_ok=/' | tee -a "$V/summary.env"
grep -cE "^test .* ok$" golden/verify/s2/lock_gate.log | sed 's/^/lock_gate_ok=/' | tee -a "$V/summary.env"

kc_state > "$V/keychain_after.txt" 2>&1
if cmp -s "$V/keychain_before.txt" "$V/keychain_after.txt"; then st keychain_unchanged yes; else st keychain_unchanged no; diff "$V/keychain_before.txt" "$V/keychain_after.txt"; fi
pgrep -fl "$PROCS" > "$V/procs_after.txt"; st stray_processes_after "$(wc -l < "$V/procs_after.txt" | tr -d ' ')"
date '+finished %Y-%m-%d %H:%M:%S %Z' | tee -a "$V/when.txt"

echo "== overall"
fail=0
for k in stray_processes_before clippy workspace_tests workspace_tests_failed discovery renders contention s5_verify stray_processes_after; do grep -q "^$k=0$" "$V/summary.env" || { echo "FAIL $k"; fail=1; }; done
grep -q '^interfaces_unchanged=yes$' "$V/summary.env" || { echo "FAIL interfaces_unchanged"; fail=1; }
grep -q '^render_compare_ok=1$' "$V/summary.env" || { echo "FAIL render_compare"; fail=1; }
grep -q '^PASS 20/20$' "$V/contention_20.txt" || { echo "FAIL contention 20/20"; fail=1; }
grep -q '^manifest_ok=24$' "$V/summary.env" || { echo "FAIL manifest"; fail=1; }
grep -q '^lock_gate_ok=4$' "$V/summary.env" || { echo "FAIL lock_gate"; fail=1; }
grep -q '^keychain_unchanged=yes$' "$V/summary.env" || { echo "FAIL keychain"; fail=1; }
if [ $fail -eq 0 ]; then st S5B_VERIFY PASS; else st S5B_VERIFY FAIL; fi
exit $fail
