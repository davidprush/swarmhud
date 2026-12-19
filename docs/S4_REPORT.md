# SwarmHUD S4 report: signed messaging over one link

Stage S4 (Dec 16, 2026, ET). BotMachine only, user grokbot, /Users/Shared/GrokProjects/swarmhud. Verified by
tools/s4_verify.sh, run once through "bm-gate swarmhud-s4 -- nice -n 10" (plain slot), job j20261216-203804-edf3de,
20:38:04 to 20:38:25 EST: S4_VERIFY=PASS. Evidence: golden/verify/s4/ (summary.env, s4_tests.log, sim_summary.txt,
sim_logs/, keychain_before.txt, keychain_after.txt, s2_verify.log).

## 1. Upstream source and exact vectors

alesha-pro/llm.asm, branch alesha-pro/baremetal-swarm, commit 70add6f83a51872752da6662144d711e7972e56d. All paths are under
00-engine/baremetal/; each file was checked against the commit tree by git blob sha:
swarm/beacon.inc 6b94055275, swarm/http.inc e5f12b0898, swarm/messages.inc 2d042c74bd, swarm/cinema_view.inc c5d733c491,
swarm/sim.inc 8f8cff74ce, swarm/hmac.inc 4af0f5aa36, tests/test_swarm.py 4bd48ee308, tests/test_swarm_http.py 9d57125366,
tests/swarm_ci.py ea9375c1bf, tests/live3term/wire.py 87c447e84a. No vector was invented. Vectors not printed upstream
(Q1/Q2 request bytes) were made by running upstream's own request() from test_swarm_http.py in CPython.

| Vector | Upstream source | SwarmHUD test |
|---|---|---|
| Golden 122-byte beacon frame, tag 6cfba67cbeb48f2f11954f9b5b1ba7cd | tests/test_swarm.py lines 41-46 | proto upstream_vectors golden_beacon_body_and_frame_are_byte_identical, golden_frame_checksums_match_upstream; signing golden_beacon_tag_matches_upstream |
| Golden beacon accepted once, duplicate rejected (peers[332] == 1) | test_swarm.py lines 51, 58-59 | golden_beacon_is_accepted_once_then_replay_is_refused |
| RFC 4231 HMAC-SHA256, 7 cases (TC5 truncated a3b6167473100ee06e0c796c2955552b) | test_swarm.py lines 102-122 | rfc4231_vectors_7_of_7 |
| Beacon packet layout, class/health/flags of non-fault nodes | tests/swarm_ci.py FIELDS 19-22, mac 25, ip 29, checksum 33, packet 40-47, frame 49 | normal_beacon_matches_swarm_ci_packet_layout, log_lines_match_upstream_formats |
| Keys bytes(range(32)), run bytes(range(16)), sw_boot 30 | tests/test_swarm_http.py lines 71-72, 75 | swm1_requests_are_byte_identical_to_the_upstream_builder |
| request() builder (X-Swarm, SWM1-Q input, Bearer tag); Q1 tag 45f86c30474ae3bf557b8712d8b284de, Q2 tag 7bc1c6f67220e04358d3e80026ce206b, response R2 tag a55d4b4abb2c504edd0f9b5b169d4d66 | test_swarm_http.py lines 80-99, msg(i) 105-107 | swm1_requests_are_byte_identical_to_the_upstream_builder, x_swarm_and_q_mac_input_follow_the_upstream_request_builder |
| Every prefix of a request is incomplete | test_swarm_http.py lines 131-133 | request_text_and_strict_parse |
| Exact retry answered identically; same counter + other body / counter-1 / counter 0 / other boot -> 401 | lines 134, 137-140 | request_counters_follow_http_inc |
| Header mutation table, 413/415 rules | lines 148-157 | request_text_and_strict_parse |
| Forged 'a'*32 tag -> 401; single-byte mutation sweep never verifies | lines 163, 164-171 | request_mutation_sweep_never_verifies |
| Receipt {"id":N,"queued":true} 202, repeat 202, later stale q -> 401 | lines 173-177 | message_ids_follow_messages_inc, responses_and_receipts |
| Beacon receive order, strict monotonic seq, REJOIN_REQUIRED | swarm/beacon.inc sw_udp | beacon_field_rules_follow_sw_udp, reordered_beacons_follow_the_strict_monotonic_policy, tampered_beacons_are_refused |
| Link framing: 4-byte big-endian length + 14..1522-byte frame | tests/live3term/wire.py | transport link_framing_round_trips_and_refuses_bad_lengths |
| Log lines SW READY / SW STAT (32 fields) / "[RX <- Node N] HMAC OK" / "[TX SOS -> NODE 01] HMAC-SHA256" | swarm_ci.py FIELDS, swarm/cinema_view.inc | log_lines_match_upstream_formats |

## 2. Crates (modular, explicit dependencies)

- proto (depends on nothing): beacon, net (Ethernet/IPv4/UDP/TCP frames), rpc (SWM1-Q/R HTTP), serial (SW READY / SW STAT /
  cinema lines). No I/O, no crypto.
- signing (proto): pure-Rust SHA-256/HMAC, constant-time compare, BeaconGuard / RpcSlot / MsgLedger replay rules, Swm1
  signer, KeyStore trait with MemoryKeyStore and KeychainStore.
- transport (proto, signing): link framing + Unix-domain switch, SwarmNode (pure: frames in, frames out), and the
  swarmhud-link-sim binary. See docs/INTERFACES.md.

## 3. Keychain design and isolation proof

- Per-swarm items: generic passwords, service "org.swarmhud.swarm.<swarm id>", accounts run, beacon, pair-1-2, pair-1-3,
  pair-2-3, values as hex. Everything goes through the KeyStore trait (load / store / remove).
- KeychainStore::isolated(path) accepts only an absolute *.keychain or *.keychain-db path, refuses login.keychain*,
  System.keychain*, anything under /Library/Keychains and "~/" paths, and passes that file to /usr/bin/security on every
  call. KeychainStore::user_default() (the production store, for the app later) panics under cfg(test).
- Tests never touch a real keychain:
  - isolated_store_refuses_login_and_library_keychains, memory_store_round_trip;
  - keychain_store_names_the_isolated_file_on_every_call_and_leaves_the_login_keychain_alone: a fake "security" tool
    in the cargo temp dir records 21 calls, each ending with the isolated file; the login keychain's stat and the
    user search list are equal before and after;
  - user_keychain_store_refuses_to_exist_in_tests (should_panic);
  - the simulation uses random per-run keys in a 0600 file in its run directory, deleted at the end. No Keychain.
- Script-level proof (golden/verify/s4/keychain_before.txt == keychain_after.txt, keychain_unchanged=yes):
  login.keychain-db size=58380 mtime=1797398237 inode=67456857; search list and default =
  /Users/grokbot/Library/Keychains/login.keychain-db, unchanged over the whole run (tests, simulation, s2_verify). The
  login keychain file is only stat'ed, never opened. grep: user_default() is called nowhere outside the store except the
  should_panic guard test (user_default_uses_outside_store=0).
- Not run: real_temporary_keychain_round_trip_when_enabled (gated by SWARMHUD_TEMP_KEYCHAIN=1, so it returns at once by
  default). "security create-keychain" adds the new file to the user's keychain search list, a preference outside the
  project folder, so it needs your OK first. The test restores and checks the list, and deletes the temporary keychain.

## 4. Tests

S4 crates: 45 passing (golden/verify/s4/s4_tests.log). Whole workspace: 122 passing (s2_verify tests_ok=122).
- proto unit (7): enums_match_codec_tables, fault_report_shape, msg_rejects_bad_input, status_prefix,
  log_lines_match_cinema_view, msg_json_is_fixed_order, msg_roundtrip.
- proto upstream_vectors (10): golden_beacon_body_and_frame_are_byte_identical, golden_frame_checksums_match_upstream,
  normal_beacon_matches_swarm_ci_packet_layout, beacon_field_rules_follow_sw_udp,
  truncated_and_damaged_frames_are_refused_without_panic, tcp_frames_round_trip_with_upstream_header_layout,
  x_swarm_and_q_mac_input_follow_the_upstream_request_builder, request_text_and_strict_parse, responses_and_receipts,
  log_lines_match_upstream_formats.
- signing unit (2): stub_refuses, user_keychain_store_refuses_to_exist_in_tests.
- signing keychain_isolation (4): isolated_store_refuses_login_and_library_keychains, memory_store_round_trip,
  keychain_store_names_the_isolated_file_on_every_call_and_leaves_the_login_keychain_alone,
  real_temporary_keychain_round_trip_when_enabled (gated, returns at once).
- signing s4_signing (13): rfc4231_vectors_7_of_7, sha256_fips_examples, golden_beacon_tag_matches_upstream,
  golden_beacon_is_accepted_once_then_replay_is_refused, reordered_beacons_follow_the_strict_monotonic_policy,
  tampered_beacons_are_refused (header, payload and MAC bytes), wrong_swarm_key_is_refused,
  truncated_beacons_are_refused_without_panic, swm1_requests_are_byte_identical_to_the_upstream_builder,
  request_mutation_sweep_never_verifies, wrong_pair_key_request_is_refused, request_counters_follow_http_inc,
  message_ids_follow_messages_inc.
- transport unit (3): failover_and_failback_order, null_transport_has_no_links, labels.
- transport s4_link (6): link_framing_round_trips_and_refuses_bad_lengths,
  switch_delivers_broadcast_unicast_and_tap_copies_and_drops_bad_lengths, three_nodes_exchange_signed_messages_once,
  message_rules_follow_messages_inc, request_replay_tamper_and_wrong_key_are_refused_on_the_wire (every byte of a
  request flipped in turn, truncations, wrong run, wrong beacon key and pair key), beacon_replay_reorder_and_tamper_are_refused.
- app polish2 (+1, now 5): no_engine_top_bar_shows_dashes_not_the_spec_model.

## 5. Live 3-node simulation (one link on BotMachine)

target/release/swarmhud-link-sim run tmp/s4/sim_run 7000: a switch on a Unix-domain socket in the run directory (no TCP
or UDP ports), nodes 01/02/03 and an attacker on a mirror port, each a child process. Beacons every 250 ms (node 03
sends the tps_bar fault beacon). Result: 67 checks, 0 failed; 0 SwarmHUD processes before and after; socket and key
file removed. Logs: golden/verify/s4/sim_logs/.

Clean exchange (8 messages, every direction, each delivered exactly once with a verified signed receipt):
1->2 ask, 2->1 reply, 2->3 note, 3->1 sos, 1->3 ask, 3->1 reply, 3->2 note, 3->1 result.

node01.log (upstream format):

    SW READY UNIX:LINK 1
    [TX ASK -> NODE 02] HMAC-SHA256
    [RX <- Node 2] HMAC OK
    [RX SOS <- Node 3] HMAC OK
    [TX ASK -> NODE 03] HMAC-SHA256
    [RX <- Node 3] HMAC OK
    [RX <- Node 3] HMAC OK
    SW STAT 7006 0 71 1 0 0 0 0 0 0 0 0 0 56 6 0 0 0 0 0 4 0 0 0 0 0 1 6898 28 1 6959 28

(final SW STAT: 71 frames, 56 beacons accepted, 6 rejected, 4 records, peers 2 and 3 SEEN at seq 28.)

Attacks (14), all refused as expected (node events, SwarmHUD diagnostic format):
- beacon replay of an old node-3 beacon: "REJECT beacon src=3 reason=Replay" on 01 and 02
- beacon payload tamper, MAC tamper, wrong swarm key: reason=BadMac on every receiving node
- IPv4 header tamper: reason=Frame(Shape(...)); 100-byte truncated beacon: reason=Frame(Length(100))
- exact request retry: "RETRY rpc src=1 counter=1 answered-from-cache" (no second delivery)
- stale (reordered) request: "REJECT rpc src=3 code=401 reason=Replay"
- request payload, X-Swarm counter and Bearer tag tamper, wrong pair key: "REJECT rpc ... code=401 reason=BadMac" (4)
- half request: "INCOMPLETE rpc src=1 bytes=184"; 40-byte frame: "BADFRAME reason=Length(40)"
- bad length prefix on the link: the switch drops that connection (hub: clients=4 frames=120 dropped=1)

## 6. Top-bar fix (S3-POLISH-5 follow-up, 8:11 PM ET)

In no-engine views the top bar now reads "SwarmHUD   -- / SWARM #1 DOCTOR" instead of the spec model "Qwen3.5-4B"
(crates/app/src/lib.rs build_view: model_short is "--" only when there is no runtime). Live-engine and SIM views keep
the model tag. Test: polish2 no_engine_top_bar_shows_dashes_not_the_spec_model. Locked goldens unchanged: lock gate 4/4,
shasum -c 24/24.

## 7. Final tools/s2_verify.sh (inside the S4 run)

build=0, test=0 (tests_ok=122), lock_gate=0 (4 passed), clippy --all-targets -D warnings=0, clippy -D warnings=0,
renders=0 (PxPlus coverage: missing none, all 6 dumps); golden/s2_locked shasum -c 24/24; toolchain rustc 1.100.1.
Clippy 1.100 needed two fixes first (assertions_on_constants in keychain.rs, double_ended_iterator_last in the sim).
Note: s2_verify.sh exits 0 even when clippy fails; s4_verify.sh checks every s2 summary value and exits 1 on any failure.

## 8. Differences from upstream (deliberate, for S4)

- Link: one Unix-domain switch on BotMachine stands in for the wire. Frames and framing are upstream; the hello frame
  and tap role are SwarmHUD additions. Real Thunderbolt/Ethernet/Wi-Fi sockets come later.
- HTTP over TCP: one HTTP message per TCP segment with no handshake (upstream runs a small TCP stack).
- Peers may exchange messages once SEEN by a verified beacon; upstream also wants LIVE (a signed status), which arrives
  with health checks. /swarm/status, /swarm/fault and /swarm/patch answer a signed 404 for now.
- "SW READY UNIX:LINK n" names the simulated device (upstream prints the NIC id 8086:100E).
- SwarmHUD events files (REJECT / RETRY / STRAY ...) are diagnostics, not an upstream format.

## 9. Open notes

- Real temporary keychain test needs your OK (it changes the keychain search list, then restores it).
- s2_verify.sh's own exit code does not show clippy failures (see section 7). Left unchanged; s4_verify.sh covers it.
- Known limitation: "security add-generic-password -w <hex>" puts the key in the process arguments for a moment.
  Documented in keychain.rs; to fix when the app provisions real keys.

## 10. Locations

BotMachine: docs/S4_REPORT.md, docs/INTERFACES.md, tools/s4_verify.sh, golden/verify/s4/. Mirror: /workspace/swarmhud/ws_bm
(source of truth), /workspace/swarmhud/ws, and /workspace/swarmhud/S4_REPORT.md.
