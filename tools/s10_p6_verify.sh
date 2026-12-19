#!/bin/bash
# S10 Pass 6 gate (was Pass 3): S10 payload checks, live multi-process S10 run (1/2/3/4/6 nodes) and live 3-node 'swarmhud fleet'
# CLI test, both on the binaries extracted from tools/fleet/swarmhud-s10-payload.tgz, + full drift gate. Never rebuilds
# or writes any frozen S9 file. Logs: golden/verify/s10/p6_*; summary p6_summary.env.
set -u
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH
V=golden/verify/s10; mkdir -p "$V"
S=$V/p6_summary.env; : > "$S"
FROZEN="tools/fleet/swarmhud-fleet.zsh tools/fleet/swarmhud-fleet-s8-ada72437.zsh tools/fleet/swarmhud-s8-payload.tgz docs/S9_FLEET_PASTE_BLOCKS.md"
PINS="42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983 ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930 76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3 17efcf92862d076f6da0a3d92e80432d536c6ae413a1195e84cbd3ba7fcec7b6"
frozen() { for f in $FROZEN; do shasum -a 256 "$f" | cut -d' ' -f1; done | tr '\n' ' ' | sed 's/ $//'; }
e() { echo "$1" | tee -a "$S"; }
res() { grep -A60 "Running tests/$1.rs" "$V/p6_test.log" | grep -m1 'test result' | sed 's/.*ok\. //;s/;.*//'; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16); IF0=$(ifconfig -l | shasum | cut -c1-16)
e "frozen_before=$([ "$(frozen)" = "$PINS" ] && echo ok || echo CHANGED)"
H0=$(shasum -a 256 target/release/swarmhud-s8-net | cut -c1-16)
nice -n 10 cargo build --release --workspace --offline > "$V/p6_build.log" 2>&1; e "release_build_rc=$?"
e "s8net_build_unchanged_by_s10=$([ "$H0" = "$(shasum -a 256 target/release/swarmhud-s8-net | cut -c1-16)" ] && echo yes || echo rebuilt)"
e "app_depends_on_s10_crates=$(cargo tree -p swarmhud --offline -e normal 2>/dev/null | grep -c 'swarmhud-fit\|swarmhud-remote-admin') (expected 0: swarmhud delegates to swarmhud-s10-net)"
PL=tools/fleet/swarmhud-s10-payload.tgz
PXD=$(mktemp -d /tmp/s10px.XXXXXX); tar -xzf $PL -C "$PXD"; PX=$PXD/swarmhud-s10
e "s10_payload_sha256=$(shasum -a 256 $PL | cut -d' ' -f1) files=$(tar -tzf $PL | grep -vc '/$')"
e "s10_payload_sums=$( (cd "$PX" && shasum -a 256 -c SHA256SUMS) | grep -c ': OK$')/3"
SIG=0; for b in swarmhud swarmhud-s10-net swarmhud-s8-net; do codesign -dv "$PX/bin/$b" 2>&1 | grep -qx 'Identifier=com.davidrush.swarmhud.node' && codesign --verify "$PX/bin/$b" 2>/dev/null && SIG=$((SIG+1)); done
e "s10_payload_codesign_identifier_ok=$SIG/3"
S9X=$(mktemp -d /tmp/s9px.XXXXXX); tar -xzf tools/fleet/swarmhud-s8-payload.tgz -C "$S9X"
e "s10_payload_s8net_byte_identical_to_s9=$(cmp -s "$S9X/swarmhud-s8/bin/swarmhud-s8-net" "$PX/bin/swarmhud-s8-net" && echo yes || echo no)"; rm -rf "$S9X"
TH=$(sed -n 's/^for th in \([^;]*\);.*/\1/p' tools/s9_hud_render_check.sh | head -1); [ -n "$TH" ] || TH=breeze
D=0; T=0; for th in $TH; do T=$((T+1)); cmp -s <("$PX/bin/swarmhud" --dump-json $th 128x40 2>&1) <(target/release/swarmhud --dump-json $th 128x40 2>&1) && D=$((D+1)); done
e "payload_swarmhud_default_dump_equals_release=$D/$T"
nice -n 10 "$PX/bin/swarmhud-s10-net" run "$PWD/$V/live" > "$V/p6_live.log" 2>&1; e "s10_live_rc=$? (payload swarmhud-s10-net)"
cat "$V/live/summary.env" >> "$S" 2>/dev/null; cat "$V/live/summary.env" 2>/dev/null
nice -n 10 "$PX/bin/swarmhud-s10-net" cli "$PWD/$V/cli" "$PX/bin/swarmhud" > "$V/p6_cli.log" 2>&1; e "s10_cli_rc=$? (payload swarmhud + swarmhud-s10-net, 3 nodes)"
cat "$V/cli/summary.env" >> "$S" 2>/dev/null; cat "$V/cli/summary.env" 2>/dev/null
rm -rf "$PXD"
nice -n 10 cargo test --workspace --offline > "$V/p6_test.log" 2>&1; e "cargo_test_rc=$?"
e "tests_passed=$(grep -o '[0-9]* passed' "$V/p6_test.log" | awk '{s+=$1} END {print s}') tests_failed=$(grep -o '[0-9]* failed' "$V/p6_test.log" | awk '{s+=$1} END {print s}')"
e "fit_tests=$(res fit) remote_admin_tests=$(res remote) wire_tests=$(res wire) s2_lock_gate=$(res s2_lock_gate) s9_lock_gate=$(res s9_lock_gate)"
nice -n 10 cargo clippy --workspace --all-targets --offline -- -D warnings > "$V/p6_clippy.log" 2>&1; e "clippy_rc=$?"
nice -n 10 cargo doc --workspace --no-deps --offline > "$V/p6_doc.log" 2>&1; e "doc_rc=$? doc_warnings=$(grep -c '^warning' "$V/p6_doc.log")"
e "s2_manifest=$( (cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256) | grep -c ': OK$')/$(wc -l < golden/s2_locked/MANIFEST.sha256 | tr -d ' ') sha=$(shasum -a 256 golden/s2_locked/MANIFEST.sha256 | cut -c1-16)"
e "s9_manifest=$( (cd golden/s9_locked && shasum -a 256 -c MANIFEST.sha256) | grep -c ': OK$')/$(wc -l < golden/s9_locked/MANIFEST.sha256 | tr -d ' ') sha=$(shasum -a 256 golden/s9_locked/MANIFEST.sha256 | cut -c1-16)"
nice -n 10 bash tools/s9_hud_render_check.sh > "$V/p6_hud_render.log" 2>&1; e "hud_render_rc=$? $(tail -1 "$V/p6_hud_render.log") defaults_unchanged=$(grep -c 'PASS .* default (no --s9-net) == locked default dump' "$V/p6_hud_render.log")/3"
nice -n 10 bash tools/s9_verify.sh > "$V/p6_s9_verify.log" 2>&1; e "s9_verify_rc=$? $(grep -h '^S9_NET=\|S9_NET_FAILED' golden/verify/s9/summary.env | tr '\n' ' ') live_checks=$(grep -c '^  PASS' "$V/p6_s9_verify.log")/$(grep -c '^  PASS\|^  FAIL' "$V/p6_s9_verify.log")"
for t in s8_fleet_fixture_test s9_fleet_fixture_test s9_upgrade_fixture_test s10_fleet_fixture_test; do
  nice -n 10 bash tools/$t.sh > "$V/p6_$t.log" 2>&1; rc=$?
  e "$t=rc$rc $(grep -h 'CHECKS=' "$V/p6_$t.log") $(tail -1 "$V/p6_$t.log")"
done
e "s10_fixture_lint=$(sed -n '/== lint/,/LINT_FAILED/p' "$V/p6_s10_fleet_fixture_test.log" | grep -c '^PASS')/$(sed -n '/== lint/,/LINT_FAILED/p' "$V/p6_s10_fleet_fixture_test.log" | grep -c '^PASS\|^FAIL')"
nice -n 10 bash tools/s10_p5_fleet_e2e.sh > "$V/p6_e2e.log" 2>&1; e "s10_p5_e2e=rc$? $(grep -h 'S10_P5_E2E_CHECKS=' "$V/p6_e2e.log") $(tail -1 "$V/p6_e2e.log")"
nice -n 10 bash tools/s10_p6_fleet_e2e.sh > "$V/p6_e2e_gate.log" 2>&1; e "s10_p6_e2e=rc$? $(grep -h 'S10_P6_E2E_CHECKS=' "$V/p6_e2e_gate.log") $(tail -1 "$V/p6_e2e_gate.log")"
nice -n 10 bash tools/s10_p6_render.sh > "$V/p6_render_gate.log" 2>&1; e "s10_p6_render=rc$? $(tail -1 "$V/p6_render_gate.log")"
nice -n 10 zsh -f tools/s10_p5_prov_engine_test.sh > "$V/p6_prov_engine.out" 2>&1; e "s10_p5_prov_engine=rc$? $(tail -1 "$V/p6_prov_engine.out")"
KC1=$(security list-keychains -d user | shasum | cut -c1-16); IF1=$(ifconfig -l | shasum | cut -c1-16)
e "frozen_after=$([ "$(frozen)" = "$PINS" ] && echo ok || echo CHANGED)"
e "s10_pins script=$(shasum -a 256 tools/fleet/swarmhud-fleet-s10.zsh | cut -d' ' -f1) doc=$(shasum -a 256 docs/S10_FLEET_PASTE_BLOCKS.md | cut -d' ' -f1)"
e "keychain_unchanged=$([ "$KC0" = "$KC1" ] && echo yes || echo no) interfaces_unchanged=$([ "$IF0" = "$IF1" ] && echo yes || echo no)"
e "temp_keychains_left=$(find $V/live $V/cli golden/verify/s9 -name 'swarmhud-kc-*' 2>/dev/null | wc -l | tr -d ' ') tmp_left=$(ls -d /tmp/s10px.* /tmp/s9px.* /tmp/swarmhud-s10.* 2>/dev/null | wc -l | tr -d ' ')"
e "s10_sockets_left=$(lsof -nP -a -i4 -c swarmhud 2>/dev/null | grep -c . ) stray_processes=$(pgrep -l 'swarmhud|mlx_lm|llama-server' | wc -l | tr -d ' ')"
e "S10_P6_DONE $(date '+%F %T %Z')"
