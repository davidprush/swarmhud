# SwarmHUD S5b report: sim reliability, read-only interface discovery, S5-NET-CRC-DROP

Date: 2026-12-16 (EST). Host: BotMachine (MacBook Air M1, 8 logical CPUs, macOS 27.2), user grokbot,
/Users/Shared/GrokProjects/swarmhud. rustc 1.100.1. Every heavy run went through /Users/grokbot/bin/bm-gate in a plain
slot under nice -n 10. No sudo, no GitHub writes, no real NIC or interface change, no keychain opened.

Final verification: bm-gate swarmhud-s5b -- nice -n 10 tools/s5b_verify.sh, job j20261216-224927-a2521b,
22:49:27-23:00:30 EST, exit 0, S5B_VERIFY=PASS.

## 1. Sim reliability

### Switch lock
- Both simulated switches now give each port its own writer thread (crate::link::spawn_writer, fed by a channel):
  - the S5 controllable switch (transport/src/switch.rs)
  - the S4 hub (transport/src/link.rs run_hub)
- While holding the state lock, a switch only picks the target ports and queues the bytes (hello ack, frames, the half
  frame of a cut, Close). All socket writes, and the shutdowns for down/cut, happen in the writer threads with no lock
  held. Per-port order is kept because each port has one channel.
- down/cut: the port's read side is shut at once, so the node sees the close promptly. The writer then delivers
  whatever was queued before (a cut's half frame) and shuts the write side.
- quit: every socket is shut, so no thread stays blocked.
- New test a_stalled_reader_never_blocks_the_switch_lock_or_link_events:
  - node 1 connects and never reads, while node 2 floods about 2 MB
  - node 3 keeps receiving more than 1 MB
  - the scheduled down still applies and new ports are refused

### Unique run folders
- tools/s5b_contention.sh writes each run to golden/verify/s5b/runs/<YYYYmmdd-HHMMSS>-<pid>/run-NN/. Each run folder
  holds the sim's own directory (node logs, switch logs, summary) plus stdout.txt, exit_code and loadavg.
- tools/s5_verify.sh and tools/s4_verify.sh now run their simulations in golden/verify/s5/runs/<stamp>-<pid> and
  golden/verify/s4/runs/<stamp>-<pid> instead of reusing tmp/sN/sim_run.
- The failed batches from the debugging runs are all preserved under golden/verify/s5b/runs/.

### What the contended batches found, and the fixes
Under the contention load, the switch scheduler threads and the node threads were delayed by up to about 150 ms.
Three things failed because of that. Each was fixed without changing any bound:
1. Silent-failover lower bound (batch 20261216-214029-49270: 17/20).
   - The check required the failover to come at least dead_ms - heartbeat after the blackhole command.
   - Under load the last TB beacon could arrive well before that command, so a correct failover looked "too early".
   - The selector now records each silence ("<t> SILENT peer=P link=TB last_beacon=.. silent_ms=.."). The check now
     requires silent_ms > dead_ms (200) on that record. The upper bound (300 ms from the command) is unchanged.
2. Flap windows collapsed (batch 20261216-220602-77391: 19/20, run-01 had 0 suppressed candidates).
   - A late wake followed at once by the next command, which was already due, shrank 150 ms flap windows to 0-10 ms.
   - The TB flap is now 3 down/up cycles of 400 ms (9500 down ... 11500 up), which leaves the same 1500 ms for the
     failback before the 13000 down.
   - A scheduler change that kept each state's full scheduled duration was tried and rejected. The lateness built up
     across the run (up to about 2 s), and keeping a minimum dwell of 100 ms still drifted by up to about 1 s.
     The scheduler timing is unchanged from S5; it only logs "(scheduled X, applied N ms late)".
3. Test robustness: the stalled-reader test now polls for the refusal and reads the down line even when it carries the
   late suffix.

### 20 consecutive contended runs: PASS 20/20
- Batch folder: golden/verify/s5b/runs/20261216-224959-38736 (run-01 .. run-20, 20 of 20 present and preserved).
- Contention, in the same gated job and at the same nice level: 16 busy loops (2 per logical CPU) plus a looping
  from-scratch cargo release build. Load average went from { 5.98 8.06 12.91 } at the start to { 23.52 20.81 17.75 }
  at the end.
- Every run: exit 0, "S5 failover simulation: 109 checks, 0 failed".
- Summary: golden/verify/s5b/contention_20.txt.

| Measure | Samples | min / median / max (ms) | Bound |
|---|---|---|---|
| Carrier failover | 120 | 0 / 0 / 1 | <= 100 |
| Silent failover | 120 | 149 / 192.5 / 214 | <= 300 |
| Failback | 600 | 1008 / 1115 / 1226 | 1000..1400 |
| Recover from offline | 120 | 7 / 127 / 225 | - |

Flap suppression: 12-16 candidates per run (median 14). processes_left=0.

## 2. Read-only interface discovery

- New crate swarmhud-netif holds the FFI, so transport keeps forbid(unsafe_code). It only reads:
  - getifaddrs: flags, IPv4 and IPv6
  - SystemConfiguration: SCNetworkInterfaceCopyAll, GetBSDName, GetInterfaceType, GetLocalizedDisplayName, and
    SCDynamicStoreCopyValue of State:/Network/Interface/<bsd>/Link (Active)
  - the SIOCGIFMEDIA get ioctl on an unbound datagram socket
  - On macOS, struct ifmediareq is packed(4) (44 bytes, request 0xC02C6938), checked by a const assert.
- transport/src/discover.rs holds the platform-neutral types and logic:
  - RawIf, ScInfo, Iface, Snapshot, Class
  - classify():
    - TB: bridge0 / "Thunderbolt Bridge"
    - ETH: type Ethernet, including USB adapters
    - WIFI: type IEEE80211
    - ignored: loopback, utun, awdl, llw, gif, stf, anpi, ap, ipsec, nan, the Thunderbolt ports en1/en2 (members of
      the bridge), and other bridges
  - Carrier means IFF_UP and IFF_RUNNING, and neither media nor SC says inactive.
  - diff() and DiscoveryFeed turn snapshot changes into LinkSelector carrier events, so the TB > ETH > WIFI
    preference, immediate failover and failback hysteresis all apply unchanged.
- CLI: swarmhud-discover [--watch SECS].
- Tests in transport/tests/s5b_discover.rs (6):
  - classification of 20 cases
  - snapshot merge and carrier rules
  - diff
  - feed driving TB -> ETH -> WIFI -> offline, recovery, failback with hysteresis, and flap suppression
  - live read-only smoke test
  - silence record
- s5b_verify compares ifconfig -a before and after discovery: interfaces_unchanged=yes.

### BotMachine live discovery (golden/verify/s5b/discovery.txt), exact output
    SWARMHUD DISCOVER (read-only: getifaddrs + SystemConfiguration + SIOCGIFMEDIA get) os=macos interfaces=21
    IF lo0 | sc_type=- | display=- | flags=UP,LOOPBACK,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=n/a | sc_link=n/a | carrier=up | ipv4=127.0.0.1 | ipv6=::1,fe80::1%lo0 | link=ignored (loopback)
    IF gif0 | sc_type=- | display=- | flags=POINTOPOINT,MULTICAST | IFF_UP=no IFF_RUNNING=no | media=n/a | sc_link=n/a | carrier=down | ipv4=- | ipv6=- | link=ignored (generic tunnel)
    IF stf0 | sc_type=- | display=- | flags=- | IFF_UP=no IFF_RUNNING=no | media=n/a | sc_link=n/a | carrier=down | ipv4=- | ipv6=- | link=ignored (6to4 tunnel)
    IF anpi0 | sc_type=- | display=- | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=n/a | carrier=down | ipv4=- | ipv6=- | link=ignored (Apple internal network pipe)
    IF anpi1 | sc_type=- | display=- | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=n/a | carrier=down | ipv4=- | ipv6=- | link=ignored (Apple internal network pipe)
    IF en3 | sc_type=Ethernet | display=Ethernet Adapter (en3) | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=inactive | carrier=down | ipv4=- | ipv6=- | link=ETH
    IF en4 | sc_type=Ethernet | display=Ethernet Adapter (en4) | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=inactive | carrier=down | ipv4=- | ipv6=- | link=ETH
    IF en1 | sc_type=Ethernet | display=Thunderbolt 1 | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=inactive | carrier=down | ipv4=- | ipv6=- | link=ignored (Thunderbolt port (member of the Thunderbolt Bridge))
    IF en2 | sc_type=Ethernet | display=Thunderbolt 2 | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=inactive | carrier=down | ipv4=- | ipv6=- | link=ignored (Thunderbolt port (member of the Thunderbolt Bridge))
    IF utun0 | sc_type=- | display=- | flags=UP,POINTOPOINT,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=n/a | sc_link=n/a | carrier=up | ipv4=203.0.113.73 | ipv6=fe80::a2ce:c8ff:fefe:9bed%utun0,fd7a:115c:a1e0::cd01:1aeb | link=ignored (VPN/system tunnel)
    IF en5 | sc_type=Ethernet | display=USB 10/100/1000 LAN | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=active | sc_link=active | carrier=up | ipv4=192.0.2.92 | ipv6=fe80::876:8ff3:d8a4:7f4a%en5,fd15:1fdf:5327:4d46:18d8:75bf:ada9:8b7c | link=ETH
    IF ap1 | sc_type=- | display=- | flags=BROADCAST,MULTICAST | IFF_UP=no IFF_RUNNING=no | media=n/a | sc_link=n/a | carrier=down | ipv4=- | ipv6=- | link=ignored (Wi-Fi access point (sharing))
    IF en0 | sc_type=IEEE80211 | display=Wi-Fi | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=inactive | carrier=down | ipv4=- | ipv6=- | link=WIFI
    IF bridge0 | sc_type=Bridge | display=Thunderbolt Bridge | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=inactive | sc_link=inactive | carrier=down | ipv4=- | ipv6=- | link=TB
    IF awdl0 | sc_type=- | display=- | flags=BROADCAST,MULTICAST | IFF_UP=no IFF_RUNNING=no | media=n/a | sc_link=n/a | carrier=down | ipv4=- | ipv6=- | link=ignored (Apple Wireless Direct Link)
    IF llw0 | sc_type=- | display=- | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=n/a | sc_link=n/a | carrier=up | ipv4=- | ipv6=fe80::e458:17ff:feec:a7d6%llw0 | link=ignored (low-latency WLAN (AWDL companion))
    IF utun1 | sc_type=- | display=- | flags=UP,POINTOPOINT,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=n/a | sc_link=n/a | carrier=up | ipv4=- | ipv6=fe80::a4c5:2812:1122:6df%utun1 | link=ignored (VPN/system tunnel)
    IF utun2 | sc_type=- | display=- | flags=UP,POINTOPOINT,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=n/a | sc_link=n/a | carrier=up | ipv4=- | ipv6=fe80::c211:1ee0:6aee:2818%utun2 | link=ignored (VPN/system tunnel)
    IF utun3 | sc_type=- | display=- | flags=UP,POINTOPOINT,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=n/a | sc_link=n/a | carrier=up | ipv4=- | ipv6=fe80::ce81:b1c:bd2c:69e%utun3 | link=ignored (VPN/system tunnel)
    IF nan0 | sc_type=- | display=- | flags=BROADCAST,MULTICAST | IFF_UP=no IFF_RUNNING=no | media=n/a | sc_link=n/a | carrier=down | ipv4=- | ipv6=- | link=ignored (not a SystemConfiguration network interface)
    IF utun4 | sc_type=- | display=- | flags=UP,POINTOPOINT,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=n/a | sc_link=n/a | carrier=up | ipv4=- | ipv6=fe80::eb02:2af5:74bb:3ff5%utun4 | link=ignored (VPN/system tunnel)
    KIND TB interfaces=bridge0
    KIND ETH interfaces=en3,en4,en5
    KIND WIFI interfaces=en0
    LINKS TB=down ETH=up WIFI=down
    CARRIER-PREFERRED ETH
    EVENT 0 LINK ETH up
    SELECTOR no peer heard yet: active=OFFLINE (a link becomes active for a peer only after a verified beacon on it)
    MODEL SWITCH peer=2 from=OFFLINE to=ETH reason=Recover at=0
    SELECTOR modelled peer 2 heard on every carrier-up link: active=ETH hud=ETH
    WATCH 5s (1 s polls; carrier changes become selector carrier events)
    SWITCH peer=2 from=ETH to=OFFLINE reason=Timeout
    WATCH END LINKS TB=down ETH=up WIFI=down

Summary: the only link with carrier is en5, the USB Ethernet adapter. The selector picks ETH. The Thunderbolt Bridge
(bridge0) has no cable, and Wi-Fi (en0) is inactive.

The watch line "SWITCH peer=2 from=ETH to=OFFLINE reason=Timeout" is expected: --watch feeds only carrier changes, and
the modelled peer's beacons are not replayed during the watch, so the modelled peer times out. ETH carrier stayed up.

## 3. S5-NET-CRC-DROP (approved by David Rush via Brainstorm, 2026-12-16 21:17 ET, "as shown")

- Recorded in golden/approved_changes.toml as S5-NET-CRC-DROP. It is a record only: 0 locked cells change, and it is
  marked relocked so the gate never whitelists a cell for it. The lock gate passes 4/4.
- crates/tui/src/render.rs: on the ETH and WIFI rows only, the muted "CRC " label is dropped when the full row
  (" CRC " + 8 hex + " " + health) would not fit before the panel's right padding. The 8-hex CRC stays.
- Tests in crates/app/tests/s5_link.rs:
  - at 128x40: "NET: ETH 10.77.0.11 LIVE 0fb6e337 HEALTHY" and "NET: WIFI 10.77.0.11 LIVE 0fb6e337 HEALTHY"
  - the label is kept when the row fits: ETH from 131 columns, WIFI from 132; both checked at 140-160
  - TB at 128x40: the whole buffer (text and styles) is identical to the default golden view
  - OFFLINE keeps "NET: OFFLINE 10.77.0.11 DOWN CRC -------- --" at 128, 131 and 140 columns
  - HEALTHY is never truncated for ETH/WIFI at 128-160 columns
- After renders, BotMachine golden/png/s5b/, copied to /workspace/swarmhud/renders/s5b/:

| File | sha256 | Compared with | Result |
|---|---|---|---|
| net_tb.png | c9cb73163bc482e9... | S5 golden/png/s5/net_tb.png | byte-identical |
| net_offline.png | 636c241690fa1482... | S5 golden/png/s5/net_offline.png | byte-identical |
| net_eth.png | 86eda1bdcc2fe1b4... | proposal golden/png/s5_proposal/net_eth.proposal.png | byte-identical (so pixel-identical) |
| net_wifi.png | 5a86e4bbb1e1190d... | proposal golden/png/s5_proposal/net_wifi.proposal.png | byte-identical (so pixel-identical) |

  render_compare_ok=1.

## 4. Verification output (golden/verify/s5b/)

    stray_processes_before=0
    clippy=0                      (cargo clippy --workspace --all-targets -- -D warnings)
    workspace_tests=0             workspace_tests_passed=144  workspace_tests_failed=0
    discovery=0                   interfaces_unchanged=yes
    renders=0                     render_compare_ok=1
    contention=0                  PASS 20/20, folders: 20 of 20 present
    s5_verify=0                   S5_VERIFY=PASS (sim 109 checks, 0 failed)
    s4_verify=0                   S4_VERIFY=PASS, keychain_unchanged=yes
    s2_verify=0                   build=0 test=0 tests_ok=144 lock_gate=0 clippy=0 clippy_plain=0 renders=0  S2_VERIFY PASS
    manifest_ok=24                lock_gate_ok=4
    keychain_unchanged=yes        (login.keychain-db size=58380 mtime=1797398237 inode=67456857 before and after; stat only)
    stray_processes_after=0
    S5B_VERIFY=PASS

## 5. Notes
- Discovery is not yet wired into the running HUD or the live node. The selector feed is implemented and tested, and
  the CLI shows the choice.
- The earlier failed batches are kept under golden/verify/s5b/runs/ for audit:
  - 20261216-214029-49270
  - 20261216-215426-60241 (20/20, before the later changes)
  - 20261216-220602-77391
  - 20261216-222011-91584
  - 20261216-223433-24135
- docs/INTERFACES.md was not updated for S5b in this pass.
