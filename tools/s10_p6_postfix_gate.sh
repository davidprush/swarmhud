#!/bin/bash
# S10 Pass 6 post-fix gate (after the SIGTERM cleanup fix): rebuilds the payload + doc pins, then re-runs every check
# the change can touch. Appends to golden/verify/s10/p6_summary.env.
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH
V=golden/verify/s10; S=$V/p6_summary.env
e() { echo "$*" | tee -a "$S"; }
e "== p6 post-fix gate $(date '+%F %T %Z') (SIGTERM/SIGHUP cleanup of s10-live-state.json)"
bash tools/s10_fleet_build.sh > $V/p6_build_payload.log 2>&1; e "p6_payload_build_rc=$? $(tail -1 $V/p6_build_payload.log)"
python3 tools/s10_fleet_doc.py > /dev/null; e "p6_doc=$(shasum -a 256 docs/S10_FLEET_PASTE_BLOCKS.md | cut -d' ' -f1) script=$(shasum -a 256 tools/fleet/swarmhud-fleet-s10.zsh | cut -d' ' -f1) payload=$(shasum -a 256 tools/fleet/swarmhud-s10-payload.tgz | cut -d' ' -f1)"
nice -n 10 zsh -f tools/s10_p5_prov_engine_test.sh > $V/p6_prov_engine.out 2>&1; e "p6_postfix_prov_engine=rc$? $(tail -1 $V/p6_prov_engine.out) $(grep FAIL $V/p5_prov_engine.log | tr '\n' ' ')"
nice -n 10 bash tools/s10_p6_fleet_e2e.sh > $V/p6_e2e.log 2>&1; e "p6_postfix_e2e=rc$? $(grep -h 'S10_P6_E2E_CHECKS=' $V/p6_e2e.log) $(tail -1 $V/p6_e2e.log)"
grep -E "^S1_|^S2_" $V/p6_e2e.log | tee -a "$S"
nice -n 10 bash tools/s10_p6_render.sh > $V/p6_render.log 2>&1; e "p6_postfix_render=rc$? $(tail -1 $V/p6_render.log) $(grep -c '^PASS' $V/p6_render.log)/15 pass"
nice -n 10 bash tools/s10_fleet_fixture_test.sh > $V/p6_s10_fleet_fixture_test.log 2>&1; e "p6_postfix_s10_fleet_fixture_test=rc$? $(grep -h 'CHECKS=' $V/p6_s10_fleet_fixture_test.log) lint=$(sed -n '/== lint/,/LINT_FAILED/p' $V/p6_s10_fleet_fixture_test.log | grep -c '^PASS')/$(sed -n '/== lint/,/LINT_FAILED/p' $V/p6_s10_fleet_fixture_test.log | grep -c '^PASS\|^FAIL')"
PX=$(mktemp -d /tmp/s10px6.XXXXXX); tar -xzf tools/fleet/swarmhud-s10-payload.tgz -C $PX
rm -rf $V/live $V/cli; nice -n 10 $PX/swarmhud-s10/bin/swarmhud-s10-net run "$PWD/$V/live" > $V/p6_live.log 2>&1; e "p6_postfix_s10_live=rc$? $(grep -h '^S10_NET' $V/live/summary.env | tr '\n' ' ')"
nice -n 10 $PX/swarmhud-s10/bin/swarmhud-s10-net cli "$PWD/$V/cli" $PX/swarmhud-s10/bin/swarmhud > $V/p6_cli.log 2>&1; e "p6_postfix_s10_cli=rc$? $(tr '\n' ' ' < $V/cli/summary.env)"
D=0; for th in huddy matrix fault; do cmp -s <($PX/swarmhud-s10/bin/swarmhud --dump-json $th 128x40) golden/verify/s9/mockups/$th-before.json && D=$((D+1)); done; e "p6_postfix_payload_swarmhud_default_dump_equals_locked=$D/3"
rm -rf $PX
nice -n 10 bash tools/s9_hud_render_check.sh > $V/p6_hud_render_postfix.log 2>&1; e "p6_postfix_hud_render=rc$? $(tail -1 $V/p6_hud_render_postfix.log)"
nice -n 10 cargo test --offline --no-fail-fast --workspace > $V/p6_test_postfix.log 2>&1; e "p6_postfix_cargo_test=rc$? passed=$(grep -o '[0-9]* passed' $V/p6_test_postfix.log | awk '{s+=$1} END {print s}') failed=$(grep -o '[0-9]* failed' $V/p6_test_postfix.log | awk '{s+=$1} END {print s}') $(grep -h ' FAILED$' $V/p6_test_postfix.log | tr '\n' ' ')"
e "p6_s5_failover_solo=$(grep -c 'test result: ok' $V/p6_s5_failover_solo.log)/3"
nice -n 10 cargo clippy --workspace --all-targets --offline -- -D warnings > $V/p6_clippy_postfix.log 2>&1; e "p6_postfix_clippy_rc=$?"
FR=ok; for p in "tools/fleet/swarmhud-fleet.zsh 42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983" "tools/fleet/swarmhud-fleet-s8-ada72437.zsh ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930" "tools/fleet/swarmhud-s8-payload.tgz 76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3" "docs/S9_FLEET_PASTE_BLOCKS.md 17efcf92862d076f6da0a3d92e80432d536c6ae413a1195e84cbd3ba7fcec7b6"; do set -- $p; [ "$(shasum -a 256 $1 | cut -d' ' -f1)" = "$2" ] || FR=BAD; done
e "p6_frozen_end=$FR tools_fleet_subdirs=$(find tools/fleet -mindepth 1 -type d | wc -l | tr -d ' ') stray=$(( $(pgrep -f 'swarmhud-s10-net (serve|node)' | wc -l) + $(pgrep -x swarmhud | wc -l) )) sockets=$(lsof -nP -iUDP -iTCP 2>/dev/null | grep -c swarmhud) tmp_kc=$(ls -d /tmp/s10px* /tmp/s10-ssh-probe* 2>/dev/null | wc -l | tr -d ' ')"
e "P6_POSTFIX_DONE $(date '+%F %T %Z')"
