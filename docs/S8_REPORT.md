# S8 REPORT: real 3-process run, SecItem test Keychain, fleet paste-block drafts

Stage S8, BotMachine (/Users/Shared/GrokProjects/swarmhud). Gate job j20261217-013329-b954e0 ran 2026-12-17 01:33:29 to 01:51:26 ET
(one plain bm-gate slot, nice -n 10).

**tools/s8_verify.sh: S8_VERIFY=PASS, but S8_EN5=BLOCKED_BY_MACOS_FIREWALL.**
The 3 S8 runs passed, but they ran over real loopback only (primary "lo0a" and fallback "lo0b", two separate sets of
connected UDP sockets on 127.0.0.1). They did NOT run over en5. The en5 part of the S8 scope is not met yet (see "en5 and
the macOS firewall"). S8 should not be signed off as complete until that is resolved.

## S7 cleanup
- "witness-witness-hash" -> "witness-hash": crates/heal/src/agents.rs adds witness_reason(detail), which prefixes
  "witness-" only when the Witness detail does not already start with it. Internal status text only; no HUD wording changed.
  Tests: agents::tests::witness_reason_is_not_doubled (unit), tests/s7_heal.rs f4_witness_disagreement_rolls_back (Owner log
  has "DISAGREE from witness gen=2 reason=witness-hash"; no "witness-witness-" in any node log or the status JSON), and a new
  swarmhud-s7-sim disagree check. Live S7 disagree log: "2283 S7 DISAGREE from witness gen=2 reason=witness-hash".
- tmp/s7bm_list.tgz: when S8 started (01:02 ET) it was still being written by another session's tar
  (pid 59992, "tar czf tmp/s7bm_list.tgz --exclude target --exclude tmp .", growing past 11 GB because models/ was included).
  It was removed at about 01:05 ET after that tar had finished; s7bm_list_absent=yes before and after the gate.

## Real 3-process run (crates/heal/src/bin/swarmhud-s8-net.rs)
- 3 separate node processes: node 1 Doctor, node 2 Witness, node 3 Owner. No Unix-domain switch and no relay process.
- Each node has one connected UDP socket per link and peer (connect(2)), so the kernel delivers only that peer's datagrams.
  Frames are the unchanged S4/S5 frames. Primary link = S5 ETH slot, fallback = S5 WIFI slot.
- en5 is up: read-only discovery shows en5 USB Ethernet, carrier up, ipv4 192.0.2.92 (KIND ETH interfaces=en3,en4,en5).
- Keys: per run the orchestrator creates a temporary keychain file (SecKeychainCreate, random in-memory password) inside the
  run directory, writes the 5 swarm items with SecItemAdd naming that file, and each node reads them with
  SecItemCopyMatching naming that file. No key file, no key on argv or environment. Teardown: SecItemDelete x5, then
  "security delete-keychain <path>". SecKeychainSetSearchList / SecKeychainSetDefault are never called.
- Failover: when the Doctor is about to send the PATCH request on the primary, it closes its primary sockets instead (the
  frame is lost at the socket layer). Its selector switches to the fallback at once (reason=Carrier) and resends the
  in-flight request byte for byte. The Owner and Witness fail over by beacon timeout. 2.5 s later the Doctor re-binds the
  same ports and the selector fails back after the hysteresis.

### Gate runs (3 consecutive, loopback pair lo0a + lo0b)
| run | result | selftest | sos_tx | sos_verified | patch cut (primary) | failover to fallback | patch_rx / install | witness_tx | verify | verdict_rx | status VERIFIED | result_rx | primary restore | failback | wall |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | PASS 24/24 | 1008 | 1008 | 1031 | 2242 | 2242 (0 ms) | 2246 | 2284 | 2292 | 2310 | 2450 | 2432 | 4744 | 5775 | 11.9 s |
| 2 | PASS 24/24 | 1018 | 1018 | 1039 | 2253 | 2253 (0 ms) | 2258 | 2293 | 2298 | 2325 | 2355 | 2485 | 4761 | 5786 | 11.9 s |
| 3 | PASS 24/24 | 1001 | 1001 | 1030 | 2246 | 2246 (0 ms) | 2249 | 2282 | 2288 | 2307 | 2481 | 2432 | 4750 | 5809 | 12.1 s |
(ms after t0; S8_NET PASS runs=3 failed_checks=0)

Checks passed in every run: 3 processes exit 0; keys read via SecItemCopyMatching; lsof shows 12 connected UDP sockets on
127.0.0.1 plus the Witness TCP listener on 127.0.0.1 only; Owner self-test 2475/2501 failed; signed SOS verified by the
Doctor with source and 5 vectors; PATCH delivered exactly once, over the fallback; one SOS and one patch; S6 swap A->B
gen 1->2 after 2501+2501; Owner healed bank B gen 2 crc addd3577, installs=1; Witness AGREE 2501+2501; GET /swarm/status
VERIFIED; /swarm/fault 404; Doctor got RESULT HEALED; failback after hysteresis; no "witness-witness-".

lsof socket proof (golden/verify/s8/net/runN/sockets_unique.txt), all loopback, no en5 socket in the gate runs:
- run 1: pids 7674/7675/7676; UDP 127.0.0.1: 52400<->58798, 62943<->61290, 64334<->59917, 64598<->51732, 63082<->55240,
  64779<->56561; TCP 127.0.0.1:63678 (LISTEN)
- run 2: pids 7688/7689/7690; UDP 127.0.0.1: 50466<->51820, 54548<->59269, 55447<->62594, 55886<->61870, 51288<->60006,
  62379<->60435; TCP 127.0.0.1:63737 (LISTEN)
- run 3: pids 7714/7715/7716; UDP 127.0.0.1: 54889<->58024, 55139<->60474, 58330<->49987, 58382<->50686, 57165<->58470,
  61396<->54418; TCP 127.0.0.1:63786 (LISTEN)

Keychain proof (golden/verify/s8/keychain_proof.txt), each run: items_added=5 readback_equal=true items_deleted=5
items_absent_after_delete=true keychain_file_deleted=true; search list and default unchanged at create, while running and
after teardown. Setup timings (ms), runs 1/2/3: keychain create 18.8/11.7/11.6, SecItemAdd 44.6/29.2/34.7, readback
7.5/4.8/7.2, nodes loaded keys and bound 52.5/46.0/46.1, delete 81.8/87.7/94.3.
login.keychain-db before and after the gate: size=58380 mtime=1797398237 inode=67456857; search list and default both
"/Users/grokbot/Library/Keychains/login.keychain-db". keychain_unchanged=yes.

GET /swarm/status (run 1), verify object:
"verify":{"state":"VERIFIED","owner":3,"slot":"tps_bar","bank":"B","gen":2,"crc32":"addd3577","witness_sha256":"662c48c46cfe51f8adbb33ba3f5805b37e5d45d3865ecad14bb7be40d8bb8057","forward":2501,"reverse":2501,"inputs":2501,"reason":null,"verdicts":1,"at_ms":2292,"verify_ms":16.2}

### en5 and the macOS firewall
- Development run at about 01:11 ET, en5 + 127.0.0.1, unconnected UDP sockets: en5 carried traffic in both directions
  (node01 udp_rx_en5=288), and the heal completed (bank B gen 2 crc addd3577, VERIFIED). Failover did not trigger because of
  a frame-detection bug, which was fixed.
- Later en5 runs: the en5 sockets of some node processes received nothing (udp_rx_primary=0 for that node). Which node is
  affected changes between runs. lsof shows the en5 sockets bound: e.g. 192.0.2.92:49394<->192.0.2.92:54560,
  61958<->55795, 56962<->57165. The kernel log shows the sender's datagrams leaving, but they never arrive.
- Cause: the macOS Application Firewall is on (State = 1, stealth mode on). Its log shows
  "Enqueuing new inbound flow for swarmhud-s8-net" and later "No current verdict available" for those flows: inbound en5
  datagrams to this ad-hoc signed binary wait for a user Allow/Deny decision. Loopback traffic is not filtered. Python is
  on the firewall's allow list, and a Python UDP test between two en5 sockets worked both ways.
- Retried after the gate (about 01:53 ET), 3 en5 runs: all failed the same way (6 failed checks each: no SOS over en5,
  no cut, no failover, no failback). Heal still completed over loopback.
- Not done, because it changes system settings and needs admin rights: allowing swarmhud-s8-net in the firewall
  (socketfilterfw --add/--unblockapp) or turning the firewall off. Workaround without settings changes: none found that
  keeps real en5 sockets in the node processes.
- Decision needed (Brainstorm / David): either David allows the SwarmHUD binaries through the firewall on BotMachine
  (a local script he runs himself), or the loopback-pair runs are accepted for S8 with en5 deferred. Until then the gate
  records S8_EN5=BLOCKED_BY_MACOS_FIREWALL. The same firewall question will apply on the fleet Macs if their firewall is on.

## Fleet paste blocks (drafts; nothing ran on any real Mac)
- docs/S8_FLEET_PASTE_BLOCKS.md: 8 blocks, "Run on <Mac>" and "Undo on <Mac>" for AlphaPro, AirHub, AirClient, BotMachine.
- tools/fleet/swarmhud-fleet.zsh (install|undo): checks macOS arm64, LocalHostName prefix and the david account, prints the
  plan, needs the typed phrase "INSTALL|UNDO SWARMHUD S8 ON <MAC>". Install writes only ~/.local/share/swarmhud-s8,
  ~/.config/swarmhud/node-s8.conf and the symlink ~/.local/bin/swarmhud, backing up existing files. Undo removes exactly what
  the manifest recorded and restores backups. No keys, no keychain, no shell files, no network or firewall changes.
- tools/fleet/swarmhud-s8-payload.tgz: swarmhud, swarmhud-discover, swarmhud-s7-sim, swarmhud-s8-net, README.txt, SHA256SUMS.
- Pins: swarmhud-fleet.zsh 311b4fef6f5b5c2873d757294846034ce7113a0f5fd3a241cc75a89da2146336
        swarmhud-s8-payload.tgz 40d79d2cc46f4953f99cd2434ddf4231a98bfd4010a47016842ffad683bd1824
- tools/s8_fleet_build.sh regenerates the payload and the doc with the real pins.
- tools/s8_fleet_fixture_test.sh: LINT_FAILED=0; FLEET_FIXTURE_CHECKS=41 FAILED=0; FLEET_FIXTURES PASS. Per Mac: wrong
  phrase aborts (exit 4) unchanged; tampered download stopped by the pin (exit 1) unchanged; wrong host name refused
  (exit 11) unchanged; exact phrase installs only the three paths, binaries match SHA256SUMS; second install refused;
  undo with wrong phrase aborted; undo with exact phrase restores the fixture byte-identical; second undo does nothing.
  Edge fixture: pre-existing conf and symlink are backed up and restored. scp shim: 55 fetches, all
  david@botmachine.local, tools/fleet, the Mac's key, stdin /dev/null. No download folder left in /tmp.
- Proposed mapping for confirmation: AlphaPro = node 1 Doctor, AirHub = node 2 Witness, AirClient = node 3 Owner,
  BotMachine = sim host.

## Verification gate (golden/verify/s8/summary.env)
| check | result |
|---|---|
| cargo build --release --workspace | 0 |
| cargo clippy --workspace --all-targets -- -D warnings | 0 |
| cargo test --workspace | 0 (171 passed, 0 failed) |
| witness-hash tests | 2/2 ok |
| S8 3-process runs | s8_net=0, S8_NET PASS runs=3 failed_checks=0 (loopback pair; en5 blocked) |
| en5 | en5_up=yes, en5_ipv4=192.0.2.92, en5_allowed=no |
| fleet lint + fixtures | 0, FLEET_FIXTURES PASS (41/41) |
| idle TUI 30 s | avg_cpu_pct=0.333, rss_kib=8224 |
| S7_VERIFY | PASS |
| S6_VERIFY | PASS |
| S5B_VERIFY | PASS |
| S5_VERIFY | PASS |
| S4_VERIFY | PASS |
| S2_VERIFY | PASS |
| S7_SIM | PASS scenarios=8 failed_checks=0 |
| locked goldens | 24/24 before and after |
| lock gate | 4/4 |
| interfaces_unchanged | yes |
| keychain_unchanged | yes |
| tmp/s7bm_list.tgz absent | yes before and after |
| leftover sockets / keyfiles | 0 / 0 |
| stray processes | 0 before, 0 after |

HUD unchanged: F2 "OFF", F3 "[OFF]" (F2/F3 wording still with David). SIM transcript and the 24 locked goldens untouched.
No commits, no GitHub, no sudo, no real Mac touched.
