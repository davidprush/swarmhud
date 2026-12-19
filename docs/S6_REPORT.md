# S6 REPORT: sandboxed A/B hot-swap repair slot (crates/repair)

Stage S6, BotMachine (/Users/Shared/GrokProjects/swarmhud), verified 2026-12-16 23:44:22 to 23:58:01 ET.
**tools/s6_verify.sh: S6_VERIFY=PASS** (one plain bm-gate slot, nice -n 10, no --exclusive/--whole).
The production HUD is unchanged: the app still holds UnimplementedSlot, so F2 shows "OFF" and F3 shows "[OFF]" /
"sandboxed app slot: not active yet (S6)". The active-slot wording below is a LOCKED PROPOSAL (mockups only).

## What was built
- crates/repair (#![forbid(unsafe_code)], safe wasmtime 51.0.1 API, default features off: runtime + cranelift + std;
  no WASI, no wat, no async, no component model). The crate sets rust-version 1.97 (wasmtime 51); BotMachine builds
  with rustc 1.100.1.
  - src/sandbox.rs: Sandbox. No Linker and no WASI: every instance gets an empty import list, and compile() refuses
    any import at all (WASI, host functions, imported memory/table/global; reported as module::name). The only export
    used is tps_bar(i32) -> i32 (anything else is refused). Fresh Store + Instance per call.
  - src/signed.rs: SignedModule {wasm, witness = SHA-256(wasm), mac}. repair key = HMAC-SHA256(swarm beacon key,
    "SWHUD-REPAIR-KEY-1"), loaded with swarmhud-signing load_keys (tests and s6_check use an isolated
    MemoryKeyStore). mac = HMAC-SHA256(key, "SWHUD-REPAIR-1" || u32le len || wasm || witness). Check order, all
    before compiling: size cap -> unsigned -> MAC -> witness -> wasm header; then compile -> imports -> export
    type -> 2501 + 2501 vectors.
  - src/slot.rs: RepairSlot. Banks A/B; the active pointer is an RwLock<Arc<..>> snapshot (readers never wait on an
    install); installs and rollbacks serialize on a Mutex. A module goes into the inactive bank only after it passes
    all checks and 2,501 forward (0..=2500) + 2,501 reverse vectors, each in a fresh sandboxed instance. Then the
    state file is written (tmp + fsync + rename + directory fsync) and only then the pointer flips and the generation
    goes up (+1 on every activation, install or rollback). Any failure changes nothing (banks, pointer, generation,
    file). rollback() flips to the other loaded bank and is safe under concurrent tps_bar readers. The app binary is
    never patched.
  - State file "SWHUD-REPAIR-STATE 1": active bank, generation, active CRC32, both banks (witness, MAC, module hex),
    state-crc32. RepairSlot::open() re-verifies everything on restart: state CRC32, HMAC, witness, compile + imports,
    active CRC32 and the 2501 + 2501 vectors; a tampered or wrongly keyed file is refused (Tampered / BadMac / ...).
  - src/crc32.rs (IEEE, check value CBF43926), src/fixtures.rs (WAT text of every test module),
    tests/s6_repair.rs (11 tests), examples/s6_check.rs (measurements).
- tools/s6_verify.sh, tools/s6_mockups.sh, tools/s6_proposal.py (mockup only).
- docs/INTERFACES.md: S5b (swarmhud-netif, transport discover.rs, swarmhud-discover CLI, live discovery stays out of
  the HUD/node until S8) and the S6 repair interfaces.

## Limits (exact)
| Limit | Value |
|---|---|
| Module size cap (checked before parsing) | 65,536 bytes |
| Linear memory per instance | 65,536 bytes (1 wasm page); StoreLimits memory_size(65536), memories(1), trap_on_grow_failure(true) |
| Tables | table_elements(64), tables(1), instances(1) |
| Fuel per call (instantiation + start + one tps_bar) | 100,000 |
| Wasm stack | 131,072 bytes |
| Imports allowed | none |

## Measured (BotMachine, release)
| Measure | Result |
|---|---|
| Infinite loop killed by fuel (s6_check, 50 calls) | min 0.136 / median 0.159 / max 0.270 ms |
| Infinite loop, test bound check (20 calls) | worst 0.107 ms (bound asserted < 250 ms) |
| Infinite loop refused at install | 0.324 ms, active bank unchanged |
| Memory: module declaring 2 pages | refused: "forcing trap when growing memory to 131072 bytes" |
| Memory: memory.grow past the cap | refused (trap at the grow, same message) |
| 2501 + 2501 vectors (fresh instance per call) | 5.98 / 6.27 / 7.09 ms (min/median/max, n=3); 5.03 ms in the test |
| Full install (verify + compile + vectors + persist + flip) | 19.2 ms |
| tps_bar reader call | median 1.25 us, max 4.29 us (n=2000) |
| Restart: reload + full re-verify | 7.0 ms, same bank/generation/CRC32 |
| Idle CPU, process holding a loaded slot (15 s) | 0.00 s CPU = 0.000 % (the slot has no threads or timers) |
| Idle CPU, release TUI (tools/idle_cpu.sh, 30 s) | 0.200 % avg, RSS 8,256 KiB, Ctrl+C exits cleanly |
| Canonical module (x*100/2500) CRC32 | addd3577 (equivalent x/25 module: 3db9e206) |

## Tests (all PASS)
Workspace: 156 passed, 0 failed (was 144 at S5b). swarmhud-repair: 15 (4 unit + 11 integration):
1. t1_swap_under_concurrent_reads: 4 readers, 6 installs + 6 refused buggy installs; 145,266 reads, 0 errors,
   every answer == oracle, generations 1..7 strictly +1 and never seen going back.
2. t2_vector_failure_rolls_back_cleanly: buggy x/2500*100 fails 2475/2501 forward and 2475/2501 reverse; plain
   x/2500 fails 2476/2501 each way (x < 25 still gives 0); status identical before/after.
3. t3: corrupted after signing (BadMac), corrupted then signed (Malformed), non-wasm (Malformed), forged key
   (BadMac), unsigned (Unsigned), oversized 64 KiB+ custom section (Oversized), infinite loop (FuelExhausted),
   2-page memory and memory.grow past the cap (refused), unbounded recursion, wrong signature, no export; the slot is
   unchanged after every one.
4. t4_rollback_while_busy: 20 rollbacks under 4 readers, 1,371,257 reads, 0 errors, generation +1 each, CRC32
   alternates between the two banks.
5. t5_witness_mismatch_is_refused (validly MACed wrong witness).
6. t6_persistence_across_restart_and_tamper_refusal: install, install, rollback, refused install, restart -> same
   status and answers; refused: wrong key, edited generation, module byte changed with recomputed state CRC (BadMac),
   active CRC32 edited with recomputed state CRC, active pointer flipped, truncated file; the untouched file reloads.
7. t7_canonical_fix: x*100/2500 passes 2501 + 2501.
8. t8_any_wasi_or_host_import_is_refused: wasi_snapshot_preview1::fd_write, env::now, env::memory.
Also: infinite_loop_is_killed_within_bound, key_comes_from_the_swarm_store, readers_never_see_an_unverified_bank.

## Verify output (golden/verify/s6/summary.env)
stray_processes_before=0, manifest_ok_before=24, build=0, clippy=0, workspace_tests=0 (156 passed / 0 failed),
repair_tests=0 (15 / 0), s6_check=0 (S6_CHECK PASS), idle_tui=0, mockups=0, f3_before_locked_text=yes,
s5b_verify=0 (S5B_VERIFY=PASS, S5_VERIFY=PASS, S4_VERIFY=PASS, S2_VERIFY PASS, contention PASS 20/20 in
golden/verify/s5b/runs/20261216-234606-83355: carrier 0/0/1 ms, silent 150/181/215 ms, failback 1000/1102.5/1240 ms,
recover 23/106.5/213 ms), manifest_ok=24, lock_gate_ok=4, keychain_unchanged=yes, stray_processes_after=0,
**S6_VERIFY=PASS**.

## LOCKED HUD proposal (mockups only, pending David's approval via Brainstorm)
huddy 128x40, PxPlus IBM VGA 8x16, real PTY capture of the current release binary, then rewritten by
tools/s6_proposal.py with the S1 HUDdy tokens (green #3dffa8, text #c2cfdc, muted #7d93ad):
- golden/png/s6/f2_before.png, f2_proposed.png, f3_before.png, f3_proposed.png (mirrored in
  /workspace/swarmhud/renders/s6/).
- F2 APPS row: "[1] [C] sysmon  OFF" (muted) -> "[1] [C] sysmon  READY" (green; the original S1 token).
- F3 title: "APP :: sysmon [C] [OFF]" (muted) -> "APP :: sysmon [C] [LIVE]" (green; existing token).
- F3 card line 1: "sandboxed app slot: not active yet (S6)" -> "sandboxed app slot: ACTIVE  bank A  gen 1"
  ("ACTIVE" bold green, rest muted).
- F3 card line 2 (new): "CRC32 addd3577  self-test 2501+2501 PASS" (CRC32 value in text colour, "PASS" bold green).
The F3 card has 45 cells inside its borders at 128x40, so the proposal uses two lines of at most 41 cells; reviewed:
no truncation, no overlap, borders intact.

## Decisions needed (David, via Brainstorm)
1. Approve (or change) the F2/F3 wording above; until then nothing in the HUD changes.
2. When the slot goes live, should F3 show the real bank/generation/CRC32 of this node's slot (addd3577 for the
   canonical module) while the SIM transcript keeps its own simulated c88fa686 -> 0fb6e337 story, or should the SIM
   transcript be aligned with the real module CRC?
3. Fuel 100,000 per call and the 64 KiB memory/module caps: keep (a tps_bar call uses a few dozen units)?
