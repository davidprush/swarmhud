# SwarmHUD S5 report: pre-S5 hardening, multi-link choice and failover (3-node simulation)

Date: 2026-12-16 (EST). Host: BotMachine (MacBook Air M1, macOS 27.2), user grokbot, /Users/Shared/GrokProjects/swarmhud.
rustc 1.100.1. All heavy runs went through /Users/grokbot/bin/bm-gate in plain slots under nice -n 10 (no --exclusive,
no --whole). No sudo, no GitHub writes, no cloud calls, no real NIC or interface changes, no TCP/UDP ports.

## 1. s2_verify exit code (Part A1)

- tools/s2_verify.sh used to end with cat summary.env, so it always exited 0. It now has a final gate: build, test,
  lock_gate, clippy (all targets, -D warnings), clippy_plain (-D warnings) and renders must each be present in
  golden/verify/s2/summary.env and equal 0. It prints S2_VERIFY PASS or S2_VERIFY FAIL (naming the failed step) and
  exits with that status. Nothing else in the script changed.
- Forced-failure proof: tools/s5_forced_failure.sh, run once with
  bm-gate swarmhud-s5-forced -- nice -n 10 tools/s5_forced_failure.sh (21:00:12-21:00:57 EST). It added a temporary
  crates/proto/tests/s5_forced_failure.rs with a panicking test, ran s2_verify, recorded the exit code, then removed
  the file (trap) and checked the tree. Result (golden/verify/s5/forced_failure.txt):

      s2_verify_exit_code=1
      thread 's5_forced_failure_must_fail_s2_verify' panicked at crates/proto/tests/s5_forced_failure.rs:4:5:
      test result: FAILED. 0 passed; 1 failed; ...
      build=0  test=101  lock_gate=0  clippy=0  clippy_plain=0  renders=0
      S2_VERIFY step failed: test (test=101)
      S2_VERIFY FAIL
      reverted=yes (crates/proto/tests/s5_forced_failure.rs removed)

  No leftovers were found. The clean runs afterwards exit 0 (section 6).

## 2. Keychain: SecItem backend, no key on argv (Part A2)

- crates/signing/src/keychain.rs now uses the Security framework through security-framework 3.7.0 (with
  core-foundation 0.10.1, core-foundation-sys 0.8.7 and security-framework-sys 2.17.0; macOS only). It calls
  SecItemCopyMatching (ItemSearchOptions, load_data), SecItemAdd (ItemAddOptions with CFData, plus FileKeychain when a
  file is named), SecItemUpdate (update_item, after errSecDuplicateItem -25299) and SecItemDelete. Key bytes stay in
  memory as CFData. Every "security add-generic-password -w" / find-generic-password path is gone.
- The only process spawn left in the signing crate is run_tool(), which records every argv. Only
  "security delete-keychain <path>" is ever spawned (TempKeychain drop, opt-in test only), and it carries no key.
- Tests (crates/signing/tests/keychain_isolation.rs, 5 pass):
  - no_key_bytes_appear_in_any_spawned_process_argv: runs provision / load / forget through the store and checks every
    recorded argv for the raw and hex key bytes. It also scans the sources: exactly one Command::new site, in
    keychain.rs, and no "-w", add-generic-password or find-generic-password.
  - keychain_store_names_the_isolated_file_on_every_call_and_leaves_the_login_keychain_alone: a RecordingBackend makes
    31 calls (add 10, update 5, copy 6, delete 10), and every one targets the isolated file. The login keychain's
    metadata and the search list are unchanged.
  - isolated_store_refuses_login_and_library_keychains and memory_store_round_trip.
  - real_temporary_keychain_round_trip_when_enabled stays OFF: it is gated by SWARMHUD_TEMP_KEYCHAIN=1, which
    s5_verify unsets, so it returns at once.
  - The user_default() panic guard is kept: tests::user_keychain_store_refuses_to_exist_in_tests (should panic) passes.
- s5_verify also greps the sources: argv_key_sites=0.
- keychain_unchanged=yes. login.keychain-db is stat'ed only, never opened: size=58380 mtime=1797398237 inode=67456857
  before and after. The search list and default are both /Users/grokbot/Library/Keychains/login.keychain-db, before and
  after.
- Note: the real SecItem path compiles and passes clippy on BotMachine, but no test exercises it, because that would
  touch a real keychain. Fetching the crates wrote to grokbot's ~/.cargo registry cache (a normal cargo side effect).

## 3. Failover and failback design and timings

- Links: three simulated links, one Unix-domain socket switch each (tmp/s5/sim_run/tb.sock, eth.sock, wifi.sock).
  Each link can be up, down (ports closed, new ones refused), blackholed (silent drop), flapping (scheduled up/down) or
  cut (half of the next request delivered, then down). A port counts as carrier only after the switch's hello ack.
- Preference: TB > ETH > WIFI, chosen per peer. A link is healthy when its carrier is up and a verified beacon from
  that peer arrived on it within dead_ms.
- Failover (immediate, to the best healthy link, or OFFLINE):
  - on a carrier loss (socket close / link-down event)
  - on a silent loss (no verified beacon for dead_ms)
- Recovery from OFFLINE: immediate. A better link that turns healthy within one heartbeat of a recovery is taken at once,
  so links that come up together settle on the best.
- Failback (hysteresis): the better link must be continuously healthy for at least hold_ms and at least min_probes
  verified beacons. If it loses health first, its candidacy resets and suppressed is incremented (flap suppression).
- Policy: heartbeat 50 ms, dead 200 ms, hold 1000 ms, min_probes 10, copy_window 150 ms.
  Bounds checked: carrier failover <= 100 ms, silent failover <= 300 ms (dead + heartbeat), failback 1000..1400 ms.
- S4 invariants across switches:
  - One SwarmNode per node, so the beacon guard, request counters and message ledger are shared by all links, and no
    replay window opens on a switch.
  - Each beacon (one seq) is copied to every carrier-up link. A copy seen on another link within copy_window counts as
    link health only and never reaches the guard.
  - An in-flight request is resent at once on the new link with the same bytes, so the S4 counter rules apply (a cached
    repeat, never a second delivery), and it completes with a verified receipt.
- Timings, final s5_verify run on BotMachine (21:05:50-21:07:11 EST):

      failover_carrier_ms     n=6  min=0     median=0     max=0      (bound 100)
      failover_silent_ms      n=6  min=156   median=156   max=156    (bound 300)
      failback_ms             n=30 min=1012  median=1118  max=1180   (window 1000..1400)
      recover_from_offline_ms n=6  min=125   median=180   max=180
      flap_suppressed         20 failback candidates reset before the hysteresis (all nodes)

  In 10 more BotMachine runs, silent failover was 174-195 ms and failback max was 1155-1213 ms, all within bounds.
  Recovery from offline includes the node's reconnect poll and the first verified beacon.

## 4. Tests and simulation scenarios

- s5_verify S5 tests: 32 ok.
  - signing: 20 (2 unit, 5 keychain_isolation, 13 S4 vectors)
  - transport tests/s5_failover.rs: 10
    - preference_is_tb_then_eth_then_wifi
    - carrier_loss_fails_over_at_once
    - silent_loss_fails_over_within_dead_ms_plus_one_heartbeat
    - failback_waits_for_hold_time_and_probes
    - flapping_link_never_causes_thrashing
    - all_links_down_then_recovery_wifi_eth_tb
    - kill_tb_mid_exchange_retries_on_eth_and_delivers_once
    - cross_link_beacon_replay_and_tamper_are_refused
    - all_down_holds_in_flight_and_queues_then_recovers_once
    - switch_cuts_a_request_mid_frame_refuses_while_down_and_accepts_after_up
  - app tests/s5_link.rs: 2
    - net_line_uses_existing_tokens_for_every_link_state
    - link_names_and_link_logs_parse
- The full workspace runs 135 tests (S2 gate), all passing.
- Live simulation (target/release/swarmhud-failover-sim): 3 nodes x 3 links, 23 s. Result: 109 checks, 0 failed.
  - Kill a link mid-exchange (S1): the TB switch cut node 1's ask at 2400 ms. Node 1 resent it on ETH at once, node 2
    delivered it exactly once, and node 1 got a verified receipt. All 6 peer pairs failed over by carrier and failed
    back within the window.
  - Flapping (S2): TB was blackholed for 1 s (silent failover via timeout), then flapped down/up every 150 ms for
    1.5 s. Failback happened only after the hysteresis, with no thrashing; 20 candidates were suppressed.
  - All links down (S3):
    - TB down at 13000, then ETH down, then WIFI cut mid-request (13710).
    - Every peer cascaded TB -> ETH -> WIFI -> OFFLINE, and every HUD showed OFFLINE ... DOWN.
    - Node 3 queued its note while offline, with no counter used.
  - Recovery WIFI -> ETH -> TB (S4): WIFI up, then recover; ETH up, then failback after the hold; TB up, then failback
    after the hold, for all 6 peer pairs. Node 1 resent the request that was cut at all-down once WIFI recovered. All
    nodes end on TB with nothing in flight and every delivery exactly once.
  - Cross-link replay and tamper (X): 8 of 8 attacks, each with a captured frame.
    - An RPC captured on TB and replayed on ETH or WIFI got 401 Replay.
    - A beacon replayed on WIFI was refused as Replay.
    - Tampered RPCs and beacons got BadMac on ETH and WIFI.
    - A wrong-key beacon was refused.
    - There were no refused legitimate messages, and the sockets and key file were removed.
- Stray processes: 0 before and 0 after.

## 5. Render paths (HUDdy 128x40, PxPlus IBM VGA 8x16)

- BotMachine golden/png/s5/ (each as .json, .txt and .png):
  - net_tb, net_eth, net_wifi, net_offline (--link)
  - the node 1 sequence from the simulation's link log (--link-log):
    - s5_01_tb
    - s5_02_failover_eth
    - s5_03_failover_wifi
    - s5_04_all_down
    - s5_05_recover_wifi
    - s5_06_failback_eth
    - s5_07_failback_tb
- Copies: /workspace/swarmhud/renders/s5/*.png. Proposal mockups: proposal_net_eth.png and proposal_net_wifi.png
  (BotMachine golden/png/s5_proposal/).
- NET rows:
  - TB: NET: TB 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY (identical to the golden)
  - ETH: NET: ETH 10.77.0.11 LIVE CRC 0fb6e337 HEALTH (truncated, see section 7)
  - WIFI: NET: WIFI 10.77.0.11 LIVE CRC 0fb6e337 HEALT (truncated, see section 7)
  - OFFLINE: NET: OFFLINE 10.77.0.11 DOWN CRC -------- -- (the existing tokens of the locked --no-sim row)

## 6. Final verification output

- bm-gate swarmhud-s5 -- nice -n 10 tools/s5_verify.sh: exit 0.

      stray_processes_before=0  argv_key_sites=0  s5_tests=0  s5_tests_ok=32  sim=0  sim_checks_pass=109
      sim_checks_fail=0  hud_sequence_ok=1  renders=0  s4_verify=0 (S4_VERIFY=PASS)  s2_verify=0  lock_gate_ok=4
      manifest_ok=24  keychain_unchanged=yes  stray_processes_after=0  S5_VERIFY=PASS

- s2_verify (run inside s5_verify; real exit code 0):

      build=0 test=0 tests_ok=135 lock_gate=0 clippy=0 clippy_plain=0 renders=0  S2_VERIFY PASS
      lock gate: test result: ok. 4 passed; shasum -c golden/s2_locked/MANIFEST.sha256: 24/24 OK

- Logs: golden/verify/s5/ (summary.env, s5_verify.out, sim_logs/, forced_failure*.txt/log, keychain_before/after,
  procs_before/after, stability/).

## 7. Open notes and proposals

- PROPOSAL (not applied; a locked change): at 128x40 the NET row truncates the health word for ETH ("HEALTH") and
  WIFI ("HEALT"), because the link label is longer than "TB". The mockup drops the muted "CRC " label only when the
  full row does not fit, giving "NET: ETH 10.77.0.11 LIVE 0fb6e337 HEALTHY". See golden/png/s5_proposal/ and
  renders/s5/proposal_net_*.png. TB and OFFLINE rows would not change. Brainstorm's decision is needed.
- OFFLINE row: apply_link(None) shows CRC "--------" and health "--", the existing unknown tokens, because no peer can
  confirm them while offline. This only applies when --link offline or a link log says OFFLINE; defaults are
  unchanged.
- Timing robustness:
  - On a busy BotMachine (other projects' exclusive gates were running), the switch scheduler applied commands up to
    ~150 ms late. Two early s5_verify runs failed scenario checks for this reason, because scripted sends sat only
    50 ms after the switch command they depend on. The sends now sit at least 300 ms after.
  - After the fix: 13 of 14 BotMachine sim runs passed, including the final s5_verify. One stability run had 4 failed
    checks, and its details were not kept (that batch reused its run folder). A likely next step is to stop the switch
    holding its state lock during socket writes.
- The real SecItem backend is compiled but not exercised by tests, and the temp-keychain test stays off.
- The ~/.cargo registry cache on BotMachine gained the four security-framework crates.
- Real links (Thunderbolt Bridge / Ethernet / Wi-Fi interface discovery and carrier events) are not wired yet. The
  selector and node are pure and take carrier/heard events, so a real link layer can feed them later.
