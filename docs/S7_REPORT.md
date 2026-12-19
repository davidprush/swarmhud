# S7 REPORT: end-to-end self-heal (Owner -> Doctor -> Owner -> Witness) over the signed multi-link transport

Stage S7, BotMachine (/Users/Shared/GrokProjects/swarmhud), verified 2026-12-17 00:40:46 to 00:55:15 ET (job j20261217-004046-f767b9).
**tools/s7_verify.sh: S7_VERIFY=PASS** (one plain bm-gate slot, nice -n 10, no --exclusive/--whole).
The production HUD is unchanged: F2 shows "OFF", F3 shows "[OFF]"; the SIM transcript and all 24 locked goldens are
byte-identical. No new HUD state or wording is proposed in S7 beyond the pending S6 F2/F3 proposal (with David).
The S6 caps are unchanged: 100,000 fuel/call, 64 KiB memory, 64 KiB module.

## What was built
- New crate **crates/heal** (swarmhud-heal; proto, signing, transport, repair; #![forbid(unsafe_code)]). Not wired into the app.
  - src/wire.rs: S7 protocol texts (all <= 192 printable bytes, S4 incident 1): SOS tps_bar ..., PATCH i/n b64,
    WITNESS i/n b64, CLAIM ..., VERDICT AGREE|DISAGREE ..., ROLLBACK ..., RESULT ...; base64 and chunk reassembly of the
    S6 SignedModule (wasm || witness || MAC).
  - src/agents.rs: Owner (node 3), Doctor (node 1), Witness (node 2) state machines; PATCH/VERDICT due after 4000 ms,
    bounded re-sends (MAX_ATTEMPTS).
  - src/endpoint.rs: Endpoint = MultiLinkNode + Agent; per-peer queues honour the S4 one-outstanding-request rule.
  - src/status_http.rs: GET /swarm/status on 127.0.0.1:ephemeral (loopback only; other paths 404, other methods 405).
  - src/bin/swarmhud-s7-sim.rs: live 3-node sim (3 node processes + TB/ETH/WIFI link switches over Unix sockets, plus an
    attacker process for the forged and replay scenarios). Scenarios: heal, bad-patch, forged, replay, disagree,
    drop-doctor, drop-witness, failover.
  - tests/s7_heal.rs: 10 in-process tests (canonical heal + the failure paths, incl. f6b TB blackhole failover by timeout).
- crates/repair: RepairSlot::seed (factory image on bank A gen 1), self_test, signed(bank); fixtures::CANONICAL_WASM /
  BUGGY_WASM (49-byte binaries); test binary_fixtures_match_the_wat_and_seed_self_test.
- Cargo.toml: member crates/heal. tools/s7_verify.sh. docs/INTERFACES.md: S7 protocol, endpoint, /swarm/status schema,
  repair additions.

## Canonical scenario (live sim, golden/verify/s7/sim/heal)
Owner (node 03):
    0 S7 BOOT bank=A gen=1 crc=c331a0ec image=factory src=x/2500*100
    1023 S7 TX dst=1 kind=sos link=TB text="SOS tps_bar" bytes=115
    1023 S7 SELFTEST bank=A gen=1 forward=26/2501 reverse=26/2501 failed=2475
    1023 S7 SOS queued dst=1 attempt=1
    2257 S7 TX dst=2 kind=note link=TB text="WITNESS 1/1" bytes=164
    2257 S7 PATCH received parts=1
    2257 S7 INSTALL bank=A->B gen=1->2 crc=c331a0ec->addd3577 forward=2501/2501 reverse=2501/2501 vectors_ms=8.1
    2257 S7 NOTIFY witness dst=2 bank=B gen=2 crc=addd3577 attempt=1
    2266 S7 TX dst=2 kind=note link=TB text="CLAIM bank=B" bytes=104
    2275 S7 TX dst=1 kind=result link=TB text="RESULT HEALED" bytes=60
    2275 S7 HEALED bank=B gen=2 crc=addd3577 witness=AGREE fwd=2501 rev=2501
    6011 S7 FINAL owner state=Healed bank=B gen=2 crc=addd3577 installs=1 refusals=0 rollbacks=0 ignored=0
Doctor (node 01):
    1032 S7 SOS verified from=3 fail=2475/2501 bank=A gen=1 crc=c331a0ec src=x/2500*100 vectors=5
    1032 S7 PATCH preparing (explanation: none, no local engine in S7)
    2256 S7 TX dst=3 kind=note link=TB text="PATCH 1/1" bytes=162
    2256 S7 PATCH signed fixture=canonical x*100/2500 bytes=49 witness=662c48c46cfe51f8 crc=addd3577 parts=1
    2275 S7 RESULT from=3 state=HEALED bank=B gen=2 crc=addd3577 detail=witness-agree
    6011 S7 FINAL doctor sos_seen=1 patches=1 result=HEALED
Witness (node 02):
    0 S7 HTTP listening 127.0.0.1:60507 GET /swarm/status (loopback only)
    2266 S7 TX dst=3 kind=note link=TB text="VERDICT AGREE" bytes=50
    2266 S7 VERIFY AGREE gen=2 crc=addd3577 forward=2501 reverse=2501 verify_ms=8.9
    6020 S7 FINAL witness state=VERIFIED bank=B gen=2 crc=addd3577 verdicts=1

The Doctor "thinks" 1200 ms before answering (THINK_MS), which is why patch_tx is about 1.2 s after sos_verified.

Step timings, ms after t0 (TIMES lines of golden/verify/s7/sim.log):

| scenario | selftest | sos_tx | sos_verified | patch_tx | patch_rx | install | witness_tx | verify | verdict_rx | result_rx |
|---|---|---|---|---|---|---|---|---|---|---|
| heal | 1023 | 1023 | 1032 | 2256 | 2257 | 2257 | 2266 | 2266 | 2275 | 2275 |
| bad-patch | 1010 | 1010 | 1017 | 2239 | 2239 | 3466 | 3480 | 3480 | 3491 | 3491 |
| forged | 1013 | 1013 | 1028 | 2228 | 2229 | 3429 | 3443 | 3444 | 3455 | 3455 |
| replay | 1015 | 1015 | 1019 | 2229 | 2230 | 3447 | 3451 | 3452 | 3456 | 3457 |
| disagree | 1003 | 1003 | 1016 | 2218 | 2218 | 2218 | 2230 | 2230 | 2230 | 2230 |
| drop-doctor | 1001 | 1001 | 1007 | 6582 | 6583 | 6583 | 6598 | 6598 | 6610 | 7179 |
| drop-witness | 1009 | 1009 | 1013 | 2228 | 2228 | 2228 | 2233 | 7792 | 7808 | 7808 |
| failover | 1023 | 1023 | 1036 | 2239 | 2240 | 2240 | 2254 | 2254 | 2265 | 2265 |

Happy path: SOS -> verified 9 ms; patch received -> installed 0 ms (install 8.1 ms of vectors); install -> witness
verdict 18 ms; SOS sent -> RESULT HEALED 1252 ms (including the 1200 ms Doctor think time).

## GET /swarm/status (Witness, loopback only)
All 8 scenarios listened on 127.0.0.1 only (http_addrs.txt: 127.0.0.1:60507 ... 127.0.0.1:60893); GET /swarm/fault -> 404.
heal, final (golden/verify/s7/status_heal.json):

    {"v":1,"id":2,"role":"witness","health":"HEALTHY","fault_code":0,"model_ready":false,"sim":true,"profile":"CPU_SIM","infer":0,"uptime_ms":5823,"peer_count":2,"sample_age_ms":null,"die_c":null,"temp_src":null,"pstate":null,"pstate_age_ms":null,"gpu_busy_pct":null,"busy_src":null,"vram_total_mib":null,"vram_used_mib":null,"tps10":null,"tps_age_ms":null,"sample_id":null,"bar_pct":null,"sample_gen":null,"ctx_pos":null,"ctx_max":null,"slot":null,"gen":null,"crc32":null,"incident":null,"attempt":null,"tested":null,"max_gap_ms":null,"verify":{"state":"VERIFIED","owner":3,"slot":"tps_bar","bank":"B","gen":2,"crc32":"addd3577","witness_sha256":"662c48c46cfe51f8adbb33ba3f5805b37e5d45d3865ecad14bb7be40d8bb8057","forward":2501,"reverse":2501,"inputs":2501,"reason":null,"verdicts":1,"at_ms":2266,"verify_ms":8.9}}

disagree, final (golden/verify/s7/status_disagree.json): same prefix, "verify":{"state":"ROLLED_BACK","owner":3,
"slot":"tps_bar","bank":"A","gen":3,"crc32":"c331a0ec",...,"reason":"witness-witness-hash","verdicts":1,"at_ms":2230,...}.
The upstream field order is kept; the Witness runs no model and has no live slot of its own, so the upstream sample and
slot fields are null and the Owner's verified slot is reported in the appended "verify" object.

## Failure paths (unit/integration tests + live sim; S7_SIM PASS scenarios=8 failed_checks=0)
| # | Path | Live sim result |
|---|---|---|
| 1 | bad patch | PASS buggy patch refused by the S6 vectors; slot unchanged (bank A gen 1); doctor told REFUSED, sends the corrected patch; healed bank B gen 2; refusals=1 installs=1 |
| 2 | forged SOS / forged patch | PASS forged SOS envelope refused by node 01 (401 BadMac); forged PATCH envelope refused by node 03 (401 BadMac); patch signed with a wrong repair key refused by the slot (BadMac), slot unchanged; only the real SOS reached the doctor (sos_seen=1); no install from any forgery |
| 3 | replayed message | PASS replayed SOS and RESULT refused by node 01 (401 Replay); replayed first PATCH refused by node 03 (401 Replay); zero duplicate side effects (1 SOS, 2 patches as sent, 1 refusal, 1 install) |
| 4 | Witness DISAGREE | PASS witness disagreed on the witness hash (signed DISAGREE); owner rolled back to bank A, generation 3; /swarm/status reports ROLLED_BACK bank A gen 3; DISAGREE verdict at 2230 ms, ROLLED_BACK first served at 2274 ms; doctor got RESULT ROLLBACK |
| 5a | Doctor drops mid-patch | PASS doctor disconnected right after verifying the SOS; owner timed out waiting for the patch (4009 ms); no install while gone (bank A gen 1); doctor dark 5509 ms; recovered after rejoin, exactly one install; one late duplicate patch ignored (ignored=1) |
| 5b | Witness drops mid-verify | PASS witness disconnected right after receiving the module copy; owner timed out waiting for the verdict and re-notified; healed; no half state: one install, no rollback |
| 6 | TB killed mid-patch | PASS the PATCH frame itself was cut mid-frame on TB (doctor -> owner); transport switched TB->ETH 0 ms after the cut (S5 carrier bound 100 ms); patch delivered over ETH 0 ms after the cut; delivered exactly once to node 03; healed, one install |

Tests: canonical_incident_heals_end_to_end, f1_bad_patch_is_refused_slot_unchanged_then_corrected,
f2a_forged_patch_signature_is_refused, f2b_forged_sos_and_forged_patch_envelopes_are_refused,
f3_replayed_sos_and_patch_are_refused, f4_witness_disagreement_rolls_back, f5a_doctor_drops_mid_patch_then_recovers,
f5b_witness_drops_mid_verify_then_recovers, f6_tb_link_killed_mid_patch_fails_over_to_eth,
f6b_tb_blackholed_mid_patch_fails_over_by_timeout: all ok. Wire unit tests: 2 ok.

S4 note: replaying the LATEST request of a lane is answered from the S4 RpcSlot cache (exact-retry rule, no second
delivery), not refused with 401. The replay test therefore replays older (stale) counters, which get 401 Replay, and
separately checks that replaying the latest frame causes no second inbox delivery.

## Verification (golden/verify/s7/summary.env)
| Check | Result |
|---|---|
| cargo build --release --workspace | build=0 |
| cargo clippy --workspace --all-targets -- -D warnings | clippy=0 |
| cargo test --workspace | 169 passed, 0 failed (workspace_tests_passed=169, workspace_tests_failed=0) |
| live swarmhud-s7-sim (8 scenarios) | s7_sim=0, S7_SIM PASS scenarios=8 failed_checks=0 |
| HTTP loopback only | http_loopback_only=yes |
| leftover sockets / key files | 0 / 0 |
| idle CPU, release TUI, 30 s | avg_cpu_pct=0.167, RSS 8192 KiB, exits cleanly on Ctrl+C |
| regressions tools/s6_verify.sh | s6_verify=0; S6_VERIFY=PASS, S5B_VERIFY=PASS, S5_VERIFY=PASS, S4_VERIFY=PASS, S2_VERIFY PASS |
| S5b contention | PASS 20/20; carrier failover max 1 ms, silent max 208 ms, failback 1000..1203 ms |
| locked goldens | manifest_ok_before=24, manifest_ok=24 (24/24 OK) |
| lock gate | lock_gate_ok=4 (4/4) |
| login.keychain-db + search list + default | keychain_unchanged=yes |
| stray processes | stray_processes_before=0, stray_processes_after=0 |
| **S7_VERIFY** | **PASS** |

An earlier run (j20261217-002231-43a69d, finished 00:39:55 ET) failed only on clippy (one filter_next lint in the sim
binary), which cascaded into the S6..S2 clippy gates. Fixed with .rfind; the final run above is clean.

## Decisions needed
1. Replay semantics: accept that replaying the latest request is answered from the S4 cache (no duplicate side
   effect) rather than refused with 401, as the S4 exact-retry rule requires.
2. /swarm/status: accept the appended "verify" extension object, with the upstream slot fields null on the Witness.
3. Cosmetic: the rollback reason is reported as "witness-witness-hash" (a "witness-" prefix added to a detail that
   already starts with "witness-"). Harmless; can be fixed in S8 if wanted.
4. Still pending from S6: David's answer on the F2/F3 wording; the HUD stays OFF / [OFF].
