# S10 notes (pass 5, Dec 17, 2026)

## 1. S9 live networking on the real Macs today: NOT live
Plainly: S9 signed networking (heartbeats, HMAC, self-heal) is not running on AlphaPro, AirHub or AirClient. Nothing is
provisioned and nothing serves. Evidence (frozen files, unchanged):
- tools/fleet/swarmhud-fleet.zsh (42d19d4c...) line 24: node-s8.conf holds "keys pending"; lines 128 and 262 write
  "keys=pending (provisioned in a later stage; nothing is written to any keychain)"; line 36 and line 236: never touches
  any keychain, network settings or launchd. So: 0 Keychain items, 0 launchd items on the real Macs.
- tools/fleet/swarmhud-s8-payload.tgz (76c603cf...) holds only bin/swarmhud, bin/swarmhud-s8-net, bin/swarmhud-s7-sim,
  bin/swarmhud-discover, README.txt, SHA256SUMS. No plist, no peer table, no key.
- crates/heal/src/bin/swarmhud-s8-net.rs line 70 (usage): the only commands are run <dir> <runs> <ipv4> (a self-contained
  3-process test that creates and deletes its own temporary keychain, lines 26-29) and kc-probe. There is no serve/daemon
  command, and nothing on the real Macs starts it. Its HMAC keys exist only inside that test run.
- What S9 does install and run: ~/.local/share/swarmhud-s8 (binaries + manifest), ~/.config/swarmhud/node-s8.conf
  (mac, node id, roles, peers by name, keys=pending), the ~/.local/bin/swarmhud symlink, and the firewall rule for
  swarmhud-s8-net. The swarmhud HUD runs locally when David opens it; there is no swarm traffic, signed or unsigned.

## 2. S10 provisioning (pass 5 code, fixture-verified; paste blocks still to draft)
Scheme: one shared 32-byte fleet HMAC key. AlphaPro: swarmhud-s10-net key-init --if-missing (SecItemAdd into the login
keychain, default access list, no -T; never prints). AirHub and AirClient:
ssh david@alphapro.local ~/.local/share/swarmhud-s10/bin/swarmhud-s10-net key-export | swarmhud-s10-net key-import
over David's existing inter-Mac SSH keys. key-export refuses a terminal stdout; key-import refuses a terminal stdin.
Why: the S10 wire format already uses one swarm key per fleet (KeyItem org.swarmhud.swarm.1); per-node keys with
public-key exchange would need a new signature scheme. The key never passes through BotMachine, never prints, never lands
in a file (pipe only). Every Keychain read and write is by swarmhud-s10-net (swarmhud fleet delegates to it), so the
default ACL trusts the reader: no consent prompt.
Peer table: each Mac prints its own line (peers-self: Thunderbolt Bridge, then Ethernet, then Wi-Fi IPv4, ports
18450/18451/18452, HTTP 18453); every Mac gathers the 3 lines over SSH and runs peers-write (checks, mode 600,
~/.config/swarmhud/fleet-s10-peers.txt). No fixed IPs exist in the repo, so addresses are read live at provisioning.
Undo: key-delete + peers-delete (both idempotent) restore the post-S9 state.
Fixture proof: tools/s10_p5_prov_engine_test.sh, 45/45 (golden/verify/s10/p5_prov_engine.log).

## 3. fleet stop/start drive the real S3 engine
StopEngine/StartEngine call a Target hook (engine_ctl) in swarmhud-s10-net serve. Stop: lsof the listener on the S3
MLX port (default 18430; engine-s10.conf engine_port= or SWARMHUD_S10_ENGINE_PORT), SIGTERM, wait 5 s, SIGKILL, then
prove pid exited and port closed. Start: spawn engine_cmd (engine-s10.conf or SWARMHUD_S10_ENGINE_CMD) in its own
process group and wait for the listener. Receipt carries engine_state, engine_pid, engine_port, wiring=real_process,
or wiring=unconfigured (status 500) when no engine_cmd is set. RestartEngine and Drain stay node-record only.
The fleet CLI waits up to 10 s for engine commands (lanes still 250 ms for everything else).

## 4. S9 6-node flake (documented, frozen file untouched)
5/10 solo passes. Cause: the 6-node scenario polls GET /swarm/status on each node in turn, about 600 ms before node
shutdown; the last nodes in the order (dw, wit1, doc2) are sometimes already shutting down when polled. Test-only timing
in a frozen file; no product behaviour is affected.

## Pass 5b (2026-12-17, America/New_York)
### Engine launch command (S3 evidence, nothing guessed)
- docs/S3_REPORT.md section 1: MLX was installed only on BotMachine, in the project folder (runtimes/mlx/venv, uv, Python 3.13.18; mlx-lm 0.32.2). Line 77: default endpoint mlx_lm.server 127.0.0.1:18430.
- docs/S3_BENCH_M1_REPORT.md line 18/60: benchmark launch `mlx_lm server --model mlx-community/Qwen3.5-4B-MLX-4bit --host 127.0.0.1 --port 18430` (BotMachine only).
- crates/runtime/src/engines.rs: the HUD only connects to http://127.0.0.1:18430; it never spawns an engine (no Command::new).
- Frozen payload swarmhud-s8-payload.tgz holds swarmhud, swarmhud-discover, swarmhud-s7-sim, swarmhud-s8-net, README.txt, SHA256SUMS: no engine, no launcher. README.txt and tools/fleet/swarmhud-fleet.zsh mention no mlx/engine at all; docs/S9_FLEET_PASTE_BLOCKS.md neither.
- Result: S3 installed no engine launcher on AlphaPro/AirHub/AirClient. So start defaults to wiring=unconfigured (500, nothing started) and swarmhud fleet start prints "HOW TO SET IT" with engine_cmd= in ~/.config/swarmhud/engine-s10.conf (the S3 benchmark command as the example). Stop still acts on whatever listens on 18430.
### Keychain over SSH
- A real non-GUI SSH session could not be opened on BotMachine: Remote Login is on but grokbot has no key for grokbot@localhost (Permission denied (publickey)); adding one to authorized_keys was not authorized. Python SessionCreate(sessionIsRemote) did not detach: the session stayed 100002 with graphic access. The MCP shell itself is an Aqua (GUI) session. So the probe ran in the Aqua session only.
- Throwaway probe (service com.davidrush.swarmhud.s10.ssh-probe, account throwaway) on grokbot's real login keychain: key-init created it, key-export piped 64 bytes, key-import saw the same key, key-delete removed it; find-generic-password rc 44 before and after; 17 items and dump-attrs sha 374b2bf98797e272 before and after. Log: golden/verify/s10/p5b_kc_probe.log.
- Found: a locked keychain makes SecItemCopyMatching say "no item" (key-status present=no), and key-init then failed with -25293. Fixed: swarmhud-s10-net and swarmhud fleet turn off Keychain UI (SecKeychainSetUserInteractionAllowed false, so no prompt can hang) and check SecKeychainGetStatus first. Locked = plain STOP, nothing changed.
- SSH export reliability is NOT proven. By macOS design it works only while AlphaPro's login keychain is unlocked (David logged in on AlphaPro). When it is locked, provisioning now STOPs cleanly and changes nothing. If Brainstorm wants zero Keychain operations over SSH, the proposed Pass 5c design keeps the wire as is: each peer creates a P-256 key in its own keychain locally (Security.framework, no new crates; x25519/chacha crates are not in the offline registry), AlphaPro seals the fleet key to each peer's public key (ECIES, SecKeyCreateEncryptedData) in AlphaPro's local session, and each peer unseals it locally. Only public keys and ciphertext cross SSH. Block order would be AirHub, AirClient, then AlphaPro.
### Fixture coverage added
- e2e: SSH unreachable -> STOP, nothing changed; SSH drop during the key copy -> STOP, rolled back; local login keychain locked -> STOP before the phrase; AlphaPro keychain locked during the SSH key-export -> STOP, nothing changed; AirClient TB down -> row '- ETH WIFI HTTP', status 3/3, stop and start receipts on link=ethernet.
- prov/engine: TB-down row order; live BotMachine peers-self (read-only); the real fleet address table with AirClient's TB missing; unconfigured start help text.

## Pass 5c (2026-12-17, America/New_York): local-only P-256 sealed-key provisioning
- Why: the Option A loopback probe (p6_ssh_kc_probe.log) showed a real non-GUI SSH session reads the login keychain as locked (-25308) even while it is unlocked on screen. SSH key-export is removed (swarmhud-s10-net key-export -> usage, rc 2).
- Crypto: crates/remote-admin/src/seal.rs, Security.framework only (security-framework 3.7 / -sys 2.17 / core-foundation 0.10 were already in Cargo.lock; 0 new crates). SecKeyCreateRandomKey P-256, SecKeyCreateEncryptedData/DecryptedData with kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA256AESGCM. Blob = "S10K" || ephemeral pubkey || AES-GCM ct || tag. The wrap private key is kept as a generic-password item (service org.swarmhud.s10.wrap, account p256-wrap) via the same KeychainStore path as the fleet key: default access list, no -T.
- New commands: wrap-init, wrap-status, wrap-delete, seal (stdin pub -> stdout ciphertext, refuses a terminal), unseal (blob -> fleet key item, then deletes blob, s10-wrap.pub, wrap key).
- Flow (same 18 blocks; the Provision block on AirHub/AirClient is two-phase): AirHub + AirClient Provision (step 1: wrap key + s10-wrap.pub 644 + s10-self-peers.txt 644) -> AlphaPro Provision (key-init, reads pub + addresses over SSH with cat, seals locally, pushes s10-sealed-key.bin 600 and fleet-s10-peers.txt 600 with cat > tmp && mv) -> AirHub + AirClient Provision again (step 2: unseal locally, delete blob/pub/wrap key/address file).
- SSH carries only cat/mv/rm of plain files: 0 swarmhud-s10-net or security commands run remotely (asserted from the fixture SSH log).
- Undo S10 provisioning deletes fleet key, wrap key, s10-wrap.pub, s10-sealed-key.bin, s10-self-peers.txt, fleet-s10-peers.txt, s10-live-state.json and the record, after step 1 or after full provisioning.



## Pass 8a (2026-12-17 ET): S9 SOS / PATCH / CLAIM / AGREE|DISAGREE in swarmhud-s10-net serve
Implementation: crates/remote-admin/src/bin/swarmhud-s10-net.rs (live_loop, Live::on_heal, heal_wire, do_rollback).
- Wire: "S10H|kind|from|to|heal_id|nonce|a|b|c|hmac", HMAC-SHA256 with the fleet key (same key as the S9HB heartbeats),
  sent on every lane (TB, Ethernet, Wi-Fi) to the peer; receivers drop bad MAC, wrong kind, not addressed to them, own,
  and replays (sender + nonce seen; the copies on the other lanes are the same nonce and count once).
- Counting is the S9 HealCoordinator itself (crates/heal/src/cluster.rs), not a copy: the live loop builds an S9
  Registry from the signed heartbeats each 50 ms tick (reachable = heartbeat within 200 ms) and calls fault(),
  patch(), vote(), membership_changed() and so decide(): commit iff agree*2 > n with n = reachable off-host Witnesses
  now; rollback iff disagree*2 > n or all voted without a majority; n == 0 or a missing role -> Held.
- Owner: engine dies (not a fleet stop) -> engine_cmd unset: FAULT, self_heal=unavailable (fleet status only, pass 9) ->
  fault(): Held(missing) = HOLD: NO DOCTOR / NO WITNESS / NO DOCTOR OR WITNESS, no SOS, no restart -> AwaitPatch: signed
  SOS {heal_id, owner_id, fault, epoch} to the reachable off-host Doctors every 500 ms -> only a signed PATCH {heal_id,
  doctor_id == sender, patch_id} accepted by patch() (reachable off-host Doctor) -> PATCHING, engine_cmd -> once the S3
  port listens, signed CLAIM {heal_id, doctor_id, engine_pid, engine_port, listening=true} to the reachable off-host
  Witnesses -> votes -> Committed: HEALED (heals+1, SOS/PATCH/CLAIM/votes in the live log) | RolledBack, Held (a
  Witness or the Doctor dropped) or no majority within 3000 ms: ROLLBACK = the engine this heal started is stopped
  (TERM, then KILL), health FAULT, never HEALED, no automatic retry (a fleet start or the engine coming back re-arms).
  A held round resumes by itself when the missing role comes back (S9 membership_changed: Held -> AwaitPatch).
- Doctor: a signed SOS from a Mac whose signed heartbeat says Owner -> signed PATCH.
- Witness: a signed CLAIM from an Owner -> signed QSTAT to that Owner -> the Owner's signed STAT {heal_id, engine_pid,
  listening, port} -> AGREE only if heal_id, pid and port match the CLAIM and listening=true, else DISAGREE; no signed
  status within 1000 ms -> DISAGREE.
- Fixture-only hook: SWARMHUD_S10_TEST_VOTE=disagree|silent on a Witness (E2E rollback scenarios). Unset on real Macs.

### Verification limit (documented, accepted by Brainstorm)
The MLX engine binds 127.0.0.1:18430, so a Witness on another Mac cannot probe the engine itself. It verifies through
the Owner's HMAC-signed CLAIM and HMAC-signed status reply (pid + listening + port + heal_id). A Witness therefore
proves that the Owner (holding the fleet key) attests the engine is back, not an independent network check. S9's
WASM CLAIM carried a bank/gen/crc/witness hash a Witness could recompute; an engine restart has no such artifact.

### Proofs
- cargo test (bin swarmhud-s10-net): p8_heal_tests (signed/forged/tampered/unsigned/replayed/misaddressed messages;
  S9 counting: 1/1 AGREE commit, 1/1 DISAGREE rollback, 1 of 2 not a majority then 1-1 rollback, Witness lost during
  vote -> Held, no Doctor -> Held and PATCH refused).
- tools/s10_p6_fleet_e2e.sh on 3 fixture Macs: S1 commit (SOS -> PATCH -> engine_cmd -> CLAIM -> AGREE -> HEALED, one
  heal_id end to end), S2 HOLD: NO WITNESS (0 SOS), S3 DISAGREE -> ROLLBACK (restarted engine stopped), S4 no vote ->
  3 s timeout -> ROLLBACK, S5 HOLD: NO DOCTOR (0 SOS, 0 PATCH, engine not restarted; pass 9: fleet status shows it, HUD unchanged).

### Pass 9: Option C (David's pick) built
- The HUD (crates/app) no longer reads s10-live-state.json or SWARMHUD_S10_LIVE (s10_live_body/apply_s10_live removed):
  it is byte-identical to the locked unprovisioned S2/S9 screen in every live state (steady, PATCHING, HEALED, FAULT,
  HOLD: NO DOCTOR, HOLD: NO WITNESS, engine_cmd unset). It still starts swarmhud-s10-net serve as its child (no launchd).
- Live state is reported only by `swarmhud fleet status`: serve carries its live snapshot inside the signed
  /swarm/status as "live", and status prints per node `HOST LIVE state=... self_heal=... health=... mode=... link=...
  peers_alive=N heals=N` (state = STEADY | PATCHING | HEALED | FAULT | HOLD: NO DOCTOR | HOLD: NO WITNESS |
  HOLD: NO DOCTOR OR WITNESS | SELF-HEAL UNAVAILABLE (engine_cmd unset), joined with " + ").
- Proof: tools/s10_p9_optionc_check.sh (in the gate); live fleet status checks in s10_p5_prov_engine_test.sh,
  s10_p6_fleet_e2e.sh and s10_p8c_fullchain_e2e.sh. tools/s10_verify.sh now exits 1 on any sub-suite failure.

### HUD options (mockups only; nothing built before pass 9)
tools/s10_p8_render_options.sh + tools/s10_p8_option_a.py -> golden/verify/s10/p8_hud_options/<option>-<role>-<state>-<theme>.png
(54). B and C are real PTY launches of the shipped binary; A is a cell-level mockup from B (role word, real IP, engine
endpoint). C is the same unprovisioned screen for every role and state by design.

### 6-node flake
Unchanged (frozen S9 test-only file), as documented in pass 5.
