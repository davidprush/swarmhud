#!/bin/bash
# S10 Pass 5b gate (was Pass 3): S10 payload checks, live multi-process S10 run (1/2/3/4/6 nodes) and live 3-node 'swarmhud fleet'
# CLI test, both on the binaries extracted from tools/fleet/swarmhud-s10-payload.tgz, + full drift gate. Never rebuilds
# or writes any frozen S9 file. Logs: golden/verify/s10/p5b_*; summary p5b_summary.env.
set -u
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH
V=golden/verify/s10; mkdir -p "$V"
S=$V/p5b_summary.env; : > "$S"
FROZEN="tools/fleet/swarmhud-fleet.zsh tools/fleet/swarmhud-fleet-s8-ada72437.zsh tools/fleet/swarmhud-s8-payload.tgz docs/S9_FLEET_PASTE_BLOCKS.md"
PINS="42d19d4ca71ac603e1e41562d892edb20b8fff2b44dc404a2276180dd3fd4983 ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930 76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3 17efcf92862d076f6da0a3d92e80432d536c6ae413a1195e84cbd3ba7fcec7b6"
frozen() { for f in $FROZEN; do shasum -a 256 "$f" | cut -d' ' -f1; done | tr '\n' ' ' | sed 's/ $//'; }
e() { echo "$1" | tee -a "$S"; }
res() { grep -A60 "Running tests/$1.rs" "$V/p5b_test.log" | grep -m1 'test result' | sed 's/.*ok\. //;s/;.*//'; }
KC0=$(security list-keychains -d user | shasum | cut -c1-16); IF0=$(ifconfig -l | shasum | cut -c1-16)
e "frozen_before=$([ "$(frozen)" = "$PINS" ] && echo ok || echo CHANGED)"
H0=$(shasum -a 256 target/release/swarmhud-s8-net | cut -c1-16)
nice -n 10 cargo build --release --workspace --offline > "$V/p5b_build.log" 2>&1; e "release_build_rc=$?"
e "s8net_build_unchanged_by_s10=$([ "$H0" = "$(shasum -a 256 target/release/swarmhud-s8-net | cut -c1-16)" ] && echo yes || echo rebuilt)"
e "app_depends_on_s10_crates=$(cargo tree -p swarmhud --offline -e normal 2>/dev/null | grep -c 'swarmhud-fit\|swarmhud-remote-admin') (expected 0: swarmhud delegates to swarmhud-s10-net)"
PL=tools/fleet/swarmhud-s10-payload.tgz
PXD=$(mktemp -d /tmp/s10px.XXXXXX); tar -xzf $PL -C "$PXD"; PX=$PXD/swarmhud-s10
e "s10_payload_sha256=$(shasum -a 256 $PL | cut -d' ' -f1) files=$(tar -tzf $PL | grep -vc '/$')"
e "s10_payload_sums=$( (cd "$PX" && shasum -a 256 -c SHA256SUMS) | grep -c ': OK$')/3"
SIG=0
for b in swarmhud swarmhud-s10-net swarmhud-s8-net; do
  want=com.davidrush.swarmhud.s10.node; [ "$b" = swarmhud-s8-net ] && want=com.davidrush.swarmhud.node
  CS=$(codesign -dv "$PX/bin/$b" 2>&1 || true)
  printf '%s
' "$CS" | grep -qx "Identifier=$want" && codesign --verify "$PX/bin/$b" 2>/dev/null && SIG=$((SIG+1))
done
ID10=$(codesign -dv "$PX/bin/swarmhud-s10-net" 2>&1 | sed -n 's/^Identifier=//p' | head -1)
ID9=$(codesign -dv "$PX/bin/swarmhud-s8-net" 2>&1 | sed -n 's/^Identifier=//p' | head -1)
e "s10_payload_codesign_identifier_ok=$SIG/3"
e "firewall_bundleid_distinct=$([ -n "$ID10" ] && [ -n "$ID9" ] && [ "$ID10" != "$ID9" ] && echo PASS || echo FAIL) (s10=$ID10 s9=$ID9)"

# Pass 9b: mandatory UNMOCKED payload codesign check. Extracts the actual delivered tools/fleet/swarmhud-s10-payload.tgz
# into a clean temp dir and runs the EXACT payload codesign loop copied from tools/fleet/swarmhud-fleet-s10.zsh, under
# /bin/zsh -f with the script's own options (emulate -L zsh; set -e -u -o pipefail), REPS times. Pass 9's own check above
# runs under bash without pipefail, so it could not see the zsh pipefail+SIGPIPE false "not signed" failure.
# Also fails if the script still pipes codesign into grep -q (the Pass 9b bug pattern). Usage: payload_codesign_check <tgz> [reps]
payload_codesign_check() {
  local pl=$1 reps=$2 d blk i res okc=0 strict=0 b race=0 last=""
  [ -n "$reps" ] || reps=100
  d=$(mktemp -d /tmp/s10pcs.XXXXXX)
  tar -xzf "$pl" -C "$d" 2>/dev/null || { rm -rf "$d"; echo "FAIL 0/3 extract"; return; }
  blk=$(awk '/^  for b in swarmhud swarmhud-s10-net swarmhud-s8-net; do$/{f=1} f{print} f&&/^  done$/{exit}' tools/fleet/swarmhud-fleet-s10.zsh)
  [ -n "$blk" ] || { rm -rf "$d"; echo "FAIL 0/3 no-check-block-in-script"; return; }
  printf '%s\n' "$blk" | grep -v '^[[:space:]]*#' | grep -Eq 'codesign[^|]*\|[[:space:]]*grep[^|]*-[a-zA-Z]*q' && race=1
  for i in $(seq 1 "$reps"); do
    res=$(/bin/zsh -f -c "emulate -L zsh; set -e -u -o pipefail; P=$d/swarmhud-s10; IDENT=com.davidrush.swarmhud.s10.node; IDENT_S9=com.davidrush.swarmhud.node
die() { print \"DIE \$1\"; exit \$2; }
$blk
print LOOP_OK" 2>&1)
    if [ "$res" = LOOP_OK ]; then okc=$((okc+1)); else last=$res; fi
  done
  for b in swarmhud swarmhud-s10-net swarmhud-s8-net; do /usr/bin/codesign --verify --strict "$d/swarmhud-s10/bin/$b" 2>/dev/null && strict=$((strict+1)); done
  rm -rf "$d"
  if [ "$okc" = "$reps" ] && [ "$strict" = 3 ] && [ "$race" = 0 ]; then echo "PASS $strict/3 exact_loop_ok=$okc/$reps"
  else echo "FAIL $strict/3 exact_loop_ok=$okc/$reps race_pattern=$race last=$last"; fi
}
PCR=$(payload_codesign_check $PL 100)
e "payload_codesign=$(echo "$PCR" | awk '{print $1}') checked=$(echo "$PCR" | awk '{print $2}') $(echo "$PCR" | cut -d' ' -f3-) (/usr/bin/codesign, exact swarmhud-fleet-s10.zsh loop under zsh -f pipefail, strict verify)"
S9X=$(mktemp -d /tmp/s9px.XXXXXX); tar -xzf tools/fleet/swarmhud-s8-payload.tgz -C "$S9X"
e "s10_payload_s8net_byte_identical_to_s9=$(cmp -s "$S9X/swarmhud-s8/bin/swarmhud-s8-net" "$PX/bin/swarmhud-s8-net" && echo yes || echo no)"; rm -rf "$S9X"
TH=$(sed -n 's/^for th in \([^;]*\);.*/\1/p' tools/s9_hud_render_check.sh | head -1); [ -n "$TH" ] || TH=breeze
D=0; T=0; for th in $TH; do T=$((T+1)); cmp -s <("$PX/bin/swarmhud" --dump-json $th 128x40 2>&1) <(target/release/swarmhud --dump-json $th 128x40 2>&1) && D=$((D+1)); done
e "payload_swarmhud_default_dump_equals_release=$D/$T"
nice -n 10 "$PX/bin/swarmhud-s10-net" run "$PWD/$V/live" > "$V/p5b_live.log" 2>&1; e "s10_live_rc=$? (payload swarmhud-s10-net)"
cat "$V/live/summary.env" >> "$S" 2>/dev/null; cat "$V/live/summary.env" 2>/dev/null
nice -n 10 "$PX/bin/swarmhud-s10-net" cli "$PWD/$V/cli" "$PX/bin/swarmhud" > "$V/p5b_cli.log" 2>&1; e "s10_cli_rc=$? (payload swarmhud + swarmhud-s10-net, 3 nodes)"
cat "$V/cli/summary.env" >> "$S" 2>/dev/null; cat "$V/cli/summary.env" 2>/dev/null
rm -rf "$PXD"
nice -n 10 cargo test --workspace --offline > "$V/p5b_test.log" 2>&1; e "cargo_test_rc=$?"
e "tests_passed=$(grep -o '[0-9]* passed' "$V/p5b_test.log" | awk '{s+=$1} END {print s}') tests_failed=$(grep -o '[0-9]* failed' "$V/p5b_test.log" | awk '{s+=$1} END {print s}')"
e "fit_tests=$(res fit) remote_admin_tests=$(res remote) wire_tests=$(res wire) s2_lock_gate=$(res s2_lock_gate) s9_lock_gate=$(res s9_lock_gate)"
nl_ok=1
grep -q "test status_http::tests::non_loopback_enrolled_peers_get_200_and_disallowed_peers_are_dropped ... ok" "$V/p5b_test.log" || nl_ok=0
grep -q "test status_http::tests::serve_allowed_serves_real_tcp_and_stops_cleanly ... ok" "$V/p5b_test.log" || nl_ok=0
awk '/^fn serve\(/,/^}/' crates/remote-admin/src/bin/swarmhud-s10-net.rs | grep -Eq "status_http::serve_allowed\(|wire::serve_s10_http\(" || nl_ok=0
awk '/^fn serve\(/,/^}/' crates/remote-admin/src/bin/swarmhud-s10-net.rs | grep -q "status_http::serve(" && nl_ok=0
e "status_http_non_loopback=$([ "$nl_ok" = 1 ] && echo PASS || echo FAIL)"
nice -n 10 cargo clippy --workspace --all-targets --offline -- -D warnings > "$V/p5b_clippy.log" 2>&1; e "clippy_rc=$?"
nice -n 10 cargo doc --workspace --no-deps --offline > "$V/p5b_doc.log" 2>&1; e "doc_rc=$? doc_warnings=$(grep -c '^warning' "$V/p5b_doc.log")"
e "s2_manifest=$( (cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256) | grep -c ': OK$')/$(wc -l < golden/s2_locked/MANIFEST.sha256 | tr -d ' ') sha=$(shasum -a 256 golden/s2_locked/MANIFEST.sha256 | cut -c1-16)"
e "s9_manifest=$( (cd golden/s9_locked && shasum -a 256 -c MANIFEST.sha256) | grep -c ': OK$')/$(wc -l < golden/s9_locked/MANIFEST.sha256 | tr -d ' ') sha=$(shasum -a 256 golden/s9_locked/MANIFEST.sha256 | cut -c1-16)"
nice -n 10 bash tools/s9_hud_render_check.sh > "$V/p5b_hud_render.log" 2>&1; e "hud_render_rc=$? $(tail -1 "$V/p5b_hud_render.log") defaults_unchanged=$(grep -c 'PASS .* default (no --s9-net) == locked default dump' "$V/p5b_hud_render.log")/3"
nice -n 10 bash tools/s9_verify.sh > "$V/p5b_s9_verify.log" 2>&1; e "s9_verify_rc=$? $(grep -h '^S9_NET=\|S9_NET_FAILED' golden/verify/s9/summary.env | tr '\n' ' ') live_checks=$(grep -c '^  PASS' "$V/p5b_s9_verify.log")/$(grep -c '^  PASS\|^  FAIL' "$V/p5b_s9_verify.log")"
for t in s8_fleet_fixture_test s9_fleet_fixture_test s9_upgrade_fixture_test s10_fleet_fixture_test; do
  nice -n 10 bash tools/$t.sh > "$V/p5b_$t.log" 2>&1; rc=$?
  e "$t=rc$rc $(grep -h 'CHECKS=' "$V/p5b_$t.log") $(tail -1 "$V/p5b_$t.log")"
done
e "s10_fixture_lint=$(sed -n '/== lint/,/LINT_FAILED/p' "$V/p5b_s10_fleet_fixture_test.log" | grep -c '^PASS')/$(sed -n '/== lint/,/LINT_FAILED/p' "$V/p5b_s10_fleet_fixture_test.log" | grep -c '^PASS\|^FAIL')"
nice -n 10 bash tools/s10_p5_fleet_e2e.sh > "$V/p5b_e2e.log" 2>&1; e "s10_p5_e2e=rc$? $(grep -h 'S10_P5_E2E_CHECKS=' "$V/p5b_e2e.log") $(tail -1 "$V/p5b_e2e.log")"
nice -n 10 zsh -f tools/s10_p5_prov_engine_test.sh > "$V/p5b_prov_engine.out" 2>&1; e "s10_p5_prov_engine=rc$? $(tail -1 "$V/p5b_prov_engine.out")"
nice -n 10 zsh -f tools/s10_p8b_engine_install_test.sh > "$V/p5b_p8b_engine.out" 2>&1; e "s10_p8b_engine_install=rc$? $(grep -h S10_P8B_ENGINE_CHECKS= "$V/p5b_p8b_engine.out")"
nice -n 10 bash tools/s10_p9_optionc_check.sh > "$V/p9_optionc.log" 2>&1; e "s10_p9_optionc=rc$? $(grep -h S10_P9_OPTIONC_CHECKS= "$V/p9_optionc.log")"
nice -n 10 bash tools/s10_p11_fleet_update_e2e.sh > "$V/p11_update_e2e.log" 2>&1; e "s10_p11_update_e2e=rc$? $(grep -h S10_P11_UPDATE_E2E_CHECKS= "$V/p11_update_e2e.log")"
nice -n 10 bash tools/s10_p12_cdhash_keychain_test.sh > "$V/p12_cdhash.log" 2>&1; p12rc=$?; e "keychain_cdhash_reprovision=$([ "$p12rc" = 0 ] && echo PASS || echo FAIL) $(grep -h S10_P12_CDHASH_CHECKS= "$V/p12_cdhash.log")"
nice -n 10 bash tools/s10_p13_wifi_resilience_e2e.sh > "$V/p13_wifi.log" 2>&1; e "s10_p13_wifi_resilience=rc$? $(grep -h S10_P13_WIFI_E2E_CHECKS= "$V/p13_wifi.log")"
nice -n 10 bash tools/s10_p14_autostart_e2e.sh > "$V/p14_autostart.log" 2>&1; e "s10_p14_autostart=rc$? $(grep -h S10_P14_AUTOSTART_CHECKS= "$V/p14_autostart.log")"
nice -n 10 bash tools/s10_p14_engine_selfheal_e2e.sh > "$V/p14_selfheal.log" 2>&1; e "s10_p14_engine_selfheal=rc$? $(grep -h S10_P14_SELFHEAL_CHECKS= "$V/p14_selfheal.log")"
nice -n 10 bash tools/s10_p15_self_confirm_e2e.sh > "$V/p15_self.log" 2>&1; e "s10_p15_self_confirm=rc$? $(grep -h S10_P15_SELF_CHECKS= "$V/p15_self.log")"
nice -n 10 bash tools/s10_p15_la_update_e2e.sh > "$V/p15_la_update.log" 2>&1; e "s10_p15_la_update=rc$? $(grep -h S10_P15_LA_UPDATE_CHECKS= "$V/p15_la_update.log")"
nice -n 10 bash tools/s10_p16_hud_ux_e2e.sh > "$V/p16_hud_ux.log" 2>&1; e "s10_p16_hud_ux=rc$? $(grep -h S10_P16_HUD_UX_CHECKS= "$V/p16_hud_ux.log")"
nice -n 10 bash tools/s10_p18_onboarding_routing_e2e.sh > "$V/p18_onboarding_routing.log" 2>&1; e "s10_p18_onboarding_routing=rc$? $(grep -h P18_E2E_CHECKS= "$V/p18_onboarding_routing.log")"
SWAP_MB_=$(sysctl -n vm.swapusage | sed -n 's/.*used = \([0-9]*\)\..*/\1/p'); e "swap_policy=$([ -n "$SWAP_MB_" ] && [ "$SWAP_MB_" -lt 2048 ] && echo PASS || echo FAIL) swap_used_mb=${SWAP_MB_:-9999}"
KC1=$(security list-keychains -d user | shasum | cut -c1-16); IF1=$(ifconfig -l | shasum | cut -c1-16)
e "frozen_after=$([ "$(frozen)" = "$PINS" ] && echo ok || echo CHANGED)"
e "s10_pins script=$(shasum -a 256 tools/fleet/swarmhud-fleet-s10.zsh | cut -d' ' -f1) doc=$(shasum -a 256 docs/S10_FLEET_PASTE_BLOCKS.md | cut -d' ' -f1)"
e "keychain_unchanged=$([ "$KC0" = "$KC1" ] && echo yes || echo no) interfaces_unchanged=$([ "$IF0" = "$IF1" ] && echo yes || echo no)"
e "temp_keychains_left=$(find $V/live $V/cli golden/verify/s9 -name 'swarmhud-kc-*' 2>/dev/null | wc -l | tr -d ' ') tmp_left=$(ls -d /tmp/s10px.* /tmp/s10pcs.* /tmp/s9px.* /tmp/swarmhud-s10.* /tmp/s10eng-build.* tmp/s10p8b_fx 2>/dev/null | wc -l | tr -d ' ')"
e "s10_sockets_left=$(lsof -nP -a -i4 -c swarmhud 2>/dev/null | grep -c . ) stray_processes=$(pgrep -l 'swarmhud|mlx_lm|llama-server' | wc -l | tr -d ' ')"
e "S10_P5_DONE $(date '+%F %T %Z')"
# Pass 9: exit non-zero when ANY sub-suite or check failed (Pass 8c exited 0 with s9_verify rc1 and two fixture rc1:
# the script used to end on an echo). Every summary token is scanned: *_rc=N / =rcN, FAILED=/failed=/KILLS= > 0, FAIL,
# CHANGED, *_unchanged=no|rebuilt, byte_identical=no, *_left / stray / doc_warnings / app_depends > 0, and any K=a/b with a != b.
FAILS=$(awk '{ for (i = 1; i <= NF; i++) { t = $i; bad = 0
  if (t ~ /_rc=[1-9]/ || t ~ /=rc[1-9]/) bad = 1
  if (t ~ /(FAILED|failed|FAILED_CHECKS|KILLS)=[1-9]/) bad = 1
  if (t ~ /=FAIL$/ || t == "FAIL" || t ~ /=CHANGED$/ || t ~ /_unchanged(_by_s10)?=(no|rebuilt)$/ || t ~ /byte_identical_to_s9=no$/) bad = 1
  if (t ~ /_left=[1-9]/ || t ~ /^stray_processes=[1-9]/ || t ~ /^doc_warnings=[1-9]/ || t ~ /^app_depends_on_s10_crates=[1-9]/) bad = 1
  if (match(t, /=[0-9]+\/[0-9]+$/)) { split(substr(t, RSTART + 1), q, "/"); if (q[1] != q[2]) bad = 1 }
  if (bad) print $1 " -> " t } }' "$S" | sort -u)
NF_=$(printf '%s' "$FAILS" | grep -c .)
for k in payload_codesign=PASS firewall_bundleid_distinct=PASS status_http_non_loopback=PASS keychain_cdhash_reprovision=PASS s10_p13_wifi_resilience=rc0 s10_p14_autostart=rc0 s10_p14_engine_selfheal=rc0 s10_p15_self_confirm=rc0 s10_p15_la_update=rc0 s10_p16_hud_ux=rc0 s10_p18_onboarding_routing=rc0 swap_policy=PASS s10_p11_update_e2e=rc0 release_build_rc=0 cargo_test_rc=0 clippy_rc=0 doc_rc=0 s9_verify_rc=0 frozen_after=ok s10_p9_optionc=rc0; do grep -q "$k" "$S" || { NF_=$((NF_+1)); FAILS="$FAILS
missing: $k"; }; done
e "gate_failures=$NF_"; [ "$NF_" = 0 ] || printf '%s\n' "$FAILS" | sed 's/^/GATE_FAIL /' | tee -a "$S"
e "S10_GATE=$([ "$NF_" = 0 ] && echo PASS || echo FAIL)"
[ "$NF_" = 0 ] || exit 1
exit 0
