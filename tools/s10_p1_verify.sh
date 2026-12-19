#!/bin/bash
# S10 Pass 1 gate: frozen S9 pins, cargo test/clippy/doc, S2 + S9 lock manifests, S8/S9/S9-upgrade/S10 fleet fixtures.
# Never rebuilds or writes any frozen S9 file (no s8b_verify.sh, no payload build). Logs: golden/verify/s10/p1_*.
set -u
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH
V=golden/verify/s10; mkdir -p "$V"
S=$V/p1_summary.env; : > "$S"
FROZEN="tools/fleet/swarmhud-fleet.zsh tools/fleet/swarmhud-fleet-s8-ada72437.zsh tools/fleet/swarmhud-s8-payload.tgz docs/S9_FLEET_PASTE_BLOCKS.md"
PINS="42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983 ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930 76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3 17efcf92862d076f6da0a3d92e80432d536c6ae413a1195e84cbd3ba7fcec7b6"
frozen() { for f in $FROZEN; do shasum -a 256 "$f" | cut -d' ' -f1; done | tr '\n' ' ' | sed 's/ $//'; }
e() { echo "$1" | tee -a "$S"; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16); IF0=$(ifconfig -l | shasum | cut -c1-16)
e "frozen_before=$([ "$(frozen)" = "$PINS" ] && echo ok || echo CHANGED)"
nice -n 10 cargo test --workspace --offline > "$V/p1_test.log" 2>&1; e "cargo_test_rc=$?"
e "tests_passed=$(grep -o '[0-9]* passed' "$V/p1_test.log" | awk '{s+=$1} END {print s}')"
e "tests_failed=$(grep -o '[0-9]* failed' "$V/p1_test.log" | awk '{s+=$1} END {print s}')"
nice -n 10 cargo clippy --workspace --all-targets --offline -- -D warnings > "$V/p1_clippy.log" 2>&1; e "clippy_rc=$?"
nice -n 10 cargo doc --workspace --no-deps --offline > "$V/p1_doc.log" 2>&1; e "doc_rc=$?"
e "doc_warnings=$(grep -c '^warning' "$V/p1_doc.log")"
e "s2_manifest=$( (cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256) | grep -c ': OK$')/$(wc -l < golden/s2_locked/MANIFEST.sha256 | tr -d ' ')"
e "s2_manifest_sha=$(shasum -a 256 golden/s2_locked/MANIFEST.sha256 | cut -c1-16)"
e "s9_manifest=$( (cd golden/s9_locked && shasum -a 256 -c MANIFEST.sha256) | grep -c ': OK$')/$(wc -l < golden/s9_locked/MANIFEST.sha256 | tr -d ' ')"
e "s9_manifest_sha=$(shasum -a 256 golden/s9_locked/MANIFEST.sha256 | cut -c1-16)"
e "s2_lock_gate=$(grep -A40 'Running tests/s2_lock_gate.rs' "$V/p1_test.log" | grep -m1 'test result' | sed 's/.*ok\. //;s/;.*//')"
e "s9_lock_gate=$(grep -A40 'Running tests/s9_lock_gate.rs' "$V/p1_test.log" | grep -m1 'test result' | sed 's/.*ok\. //;s/;.*//')"
e "fit_tests=$(grep -A30 'Running tests/fit.rs' "$V/p1_test.log" | grep -m1 'test result' | sed 's/.*ok\. //;s/;.*//')"
e "remote_admin_tests=$(grep -A40 'Running tests/remote.rs' "$V/p1_test.log" | grep -m1 'test result' | sed 's/.*ok\. //;s/;.*//')"
for t in s8_fleet_fixture_test s9_fleet_fixture_test s9_upgrade_fixture_test s10_fleet_fixture_test; do
  nice -n 10 bash tools/$t.sh > "$V/p1_$t.log" 2>&1; rc=$?
  e "$t=rc$rc pass=$(grep -c '^PASS' "$V/p1_$t.log") fail=$(grep -c '^FAIL' "$V/p1_$t.log") $(tail -1 "$V/p1_$t.log")"
done
KC1=$(security list-keychains -d user | shasum | cut -c1-16); IF1=$(ifconfig -l | shasum | cut -c1-16)
e "frozen_after=$([ "$(frozen)" = "$PINS" ] && echo ok || echo CHANGED)"
e "keychain_unchanged=$([ "$KC0" = "$KC1" ] && echo yes || echo no)"
e "interfaces_unchanged=$([ "$IF0" = "$IF1" ] && echo yes || echo no)"
e "stray_processes=$(pgrep -fl 'swarmhud|mlx_lm|llama-server' | grep -v pgrep | wc -l | tr -d ' ')"
e "S10_P1_DONE $(date '+%F %T %Z')"
