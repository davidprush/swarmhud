# SwarmHUD S8b report: Application Firewall step in the fleet drafts, fixed-identifier signing, "superb" audit

BotMachine only (user grokbot, /Users/Shared/GrokProjects/swarmhud). No commits, no pushes, no GitHub writes, no sudo run
by us, nothing run on any real Mac, David not messaged. The HUD stays F2 OFF / F3 [OFF] (F2/F3 wording still waiting on
David). The SIM transcript and the 24 locked goldens are byte-identical (MANIFEST.sha256 24/24 before and after).
BotMachine's firewall was only read, never changed; no real interface and no keychain setting was changed.

## 1. Application Firewall step (fleet drafts only)

Applies to AlphaPro (node 1 Doctor), AirHub (node 2 Witness) and AirClient (node 3 Owner). BotMachine (sim host) never
reads or touches the firewall. Code: tools/fleet/swarmhud-fleet.zsh; text: docs/S8_FLEET_PASTE_BLOCKS.md.

- Install reads and prints `socketfilterfw --getglobalstate` and `--getstealthmode` in the plan.
- Firewall OFF (State = 0): the step is skipped; the plan says "the macOS Application Firewall is off: the firewall
  step is skipped", the result line says it was skipped, and the manifest records "fwskip off off". sudo is never run.
- Firewall ON: the prior rule of the node binary only (`~/.local/share/swarmhud-s8/bin/swarmhud-s8-net`: none,
  allowed or blocked, from `--listapps`) is shown in the plan. After the install phrase
  "INSTALL SWARMHUD S8 ON <MAC>", its own phrase "ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON <MAC>" is asked when the
  rule is not already allowed. The manifest line "fw <node_bin> <prior>" is written before any firewall change, then
  `sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add <node_bin>` (only when there was no rule) and
  `--unblockapp <node_bin>`. Already allowed: nothing changes and no firewall phrase is asked.
- Undo: shows the firewall state and the planned restore. If the rule differs from the recorded prior one,
  "REMOVE SWARMHUD S8 NODE FROM FIREWALL ON <MAC>" is asked after "UNDO SWARMHUD S8 ON <MAC>", then the prior rule is
  restored before files are removed: none -> `--remove`; blocked -> `--blockapp` (plus `--add` if the rule vanished);
  allowed -> `--unblockapp` (plus `--add` if it vanished). Firewall off at install, untouched, or already in its prior
  state: skipped, and the output says so.
- Never turns the firewall or stealth mode off: no `--setglobalstate`, `--setstealthmode`, `--setblockall` or
  `--setallowsigned*` is used (linted). State and stealth are re-read after every change and must be unchanged
  (exit 7 otherwise).
- A wrong install, undo or firewall phrase stops with exit 4 before anything is changed.
- sudo is used only for the socketfilterfw rule commands on the node binary (linted). We never ran sudo on BotMachine:
  the fixtures use a sudo shim.
- Fixture hook: SWARMHUD_FLEET_FIXTURE_FW is honoured only when HOME is a fixture home under tmp/s8fleet_fx/home-*;
  it is ignored elsewhere (tested: 0 shim calls, the real firewall was only read: "Firewall is enabled. (State = 1) /
  Firewall stealth mode is on").

## 2. Fixed-identifier code signing

tools/s8_fleet_build.sh signs every payload binary with `codesign -s - --force -i com.davidrush.swarmhud.node`.
Gate result (golden/verify/s8b/codesign.txt), codesign_ok=4:

    swarmhud: verify --strict ok; Identifier=com.davidrush.swarmhud.node; Signature=adhoc
    swarmhud-discover: verify --strict ok; Identifier=com.davidrush.swarmhud.node; Signature=adhoc
    swarmhud-s7-sim: verify --strict ok; Identifier=com.davidrush.swarmhud.node; Signature=adhoc
    swarmhud-s8-net: verify --strict ok; Identifier=com.davidrush.swarmhud.node; Signature=adhoc

The Application Firewall rule is tied to the binary (its path and code signature), so each SwarmHUD update replaces the
binary and must re-run the firewall step. This is documented in docs/S8_FLEET_PASTE_BLOCKS.md, docs/INTERFACES.md and
the installer's output, and linted.

## 3. New sha256 pins (docs/S8_FLEET_PASTE_BLOCKS.md)

| file | S8 pin (before) | S8b pin (now) |
|---|---|---|
| swarmhud-fleet.zsh | 311b4fef6f5b5c2873d757294846034ce7113a0f5fd3a241cc75a89da2146336 | ada724375e48617c25887ceb599b7366d8a4836749fab86a019ac01bf57fd930 |
| swarmhud-s8-payload.tgz | 40d79d2cc46f4953f99cd2434ddf4231a98bfd4010a47016842ffad683bd1824 | 12a29f2b49a8880ede089f4ae14c4382c22555b7773375ad2b13a8a750febffe |

All 8 blocks keep David's format: bold heading, zsh fence, no "!", no line starting with "#",
"( set -e -o pipefail" then "cd ~", H=david@botmachine then H=$H.local, sha-pinned scp with < /dev/null, /bin/zsh -f,
typed-approval phrases. The doc now says "Confirmed node mapping: AlphaPro = node 1 Doctor, AirHub = node 2 Witness,
AirClient = node 3 Owner, BotMachine = sim host" (no "proposed").

## 4. Extended fleet fixtures (tools/s8_fleet_fixture_test.sh)

sudo and socketfilterfw are fixture shims backed by a state file (global=, stealth=, one "app <path> allowed|blocked"
line per rule). The real sudo is never run and the real firewall is never changed.

    LINT_FAILED=0
    FLEET_FIXTURE_CHECKS=91 FAILED=0
    FLEET_FIXTURES PASS

(S8 had 41 checks.) Firewall results, each on AlphaPro, AirHub and AirClient:
- ON, no prior rule: wrong firewall phrase refused (exit 4) after showing the state, fixture and firewall byte-exact,
  sudo never run. With the right phrase the manifest recorded 'none' first, then 2 sudo calls (--add, --unblockapp) on
  the node binary only. Undo with a wrong firewall phrase: refused, nothing changed. Undo with the right phrase:
  --remove; firewall state file byte-exact (49124713250c = 49124713250c).
- OFF: install shows "Firewall is disabled. (State = 0)", says the step was skipped, asks no firewall phrase, never
  runs sudo; undo skips and says so; fixture and firewall state byte-exact.
- ON, existing BLOCKED rule: manifest recorded 'blocked'; one sudo --unblockapp (no --add); undo, behind its own
  phrase, runs --blockapp and restores 'blocked'; byte-exact.
- ON, existing ALLOWED rule: manifest recorded 'allowed'; already allowed, so no phrase and no sudo; undo leaves it
  allowed; byte-exact.
- sudo --unblockapp failing mid-install (AirHub): install stops with the prior rule already recorded; undo removes the
  half-added rule; byte-exact.
- BotMachine: "the firewall is never read or touched (socketfilterfw calls=0, sudo calls=0)".
- Every case checks that no forbidden socketfilterfw option was used and nothing changed without sudo, and that the
  firewall global state and stealth mode are as before. The S8 checks (wrong phrase, tampered download, wrong host,
  already installed, existing conf/symlink edge case, scp shim checks, no /tmp download folder left) still pass.

## 5. "Superb" audit

Before copies of every changed file are in tmp/s8b_before/.

| # | Item | Before | After |
|---|---|---|---|
| A1 | README.md stale | "Stage S2 (this tree) ... No networking, no models yet." | Describes the current state (S3 engines, S4-S8 swarm/heal/net, SIM tags, F2/F3 OFF, fleet drafts), adds --help, swarmhud-discover, swarmhud-s7-sim, swarmhud-s8-net and the s8b/s8 verify commands, and lists all reports |
| A2 | No --help in any binary | `swarmhud --help` printed the usage on stderr, exit 2; sims printed "usage: ..." on stderr, exit 1; discover exit 2 | `--help` / `-h` (sims also "help") print the usage on stdout, exit 0, for all six binaries |
| A3 | Usage errors gave no reason | `swarmhud --bogus`: bare usage, exit 2; sim unknown command: bare usage | "swarmhud: unknown argument '--bogus'", "swarmhud: invalid value 'neon' for --theme", "swarmhud: --link needs a value", "swarmhud: --engine-url needs --engine KIND before it", "swarmhud-s7-sim: unknown command 'bogus'", each followed by the usage, exit 2 |
| A4 | Sim usages hid arguments | "swarmhud-s7-sim run <dir> [scenario..] \| switch .. \| node .. \| attack .."; s8-net "node .." | Full argument lists; internal subcommands marked "internal, spawned by run:"; s7 lists its 8 scenarios |
| A5 | swarmhud usage omitted options | --link, --link-log and --dump-telemetry were missing; "--node N" | Adds --link, --link-log, --engine on the live line, --dump-telemetry N, --node 1\|2\|3, --help |
| A6 | Dump size swallowed the next option | `--dump-text huddy --no-sim` took "--no-sim" as the size slot, and it was ignored | COLSxROWS is optional (default 128x40); only a value that parses as a size is consumed. `--dump-text huddy --no-sim --telemetry none` is byte-identical to the 128x40 form |
| A7 | HUD without a TTY | `swarmhud` with stdin not a TTY: `Error: Os { code: 6, kind: Uncategorized, message: "Device not configured" }` | "swarmhud: the HUD needs an interactive terminal (stdin and stdout must be a TTY); for a snapshot use --dump-text or --dump-json", exit 1 |
| A8 | rustdoc warnings | 103 warnings in the first cargo doc pass (75 shown in the summary log): unclosed HTML tags from <dir>, <bsd>, <hex> placeholders, unresolved links [:16], ::1, [1], [ms], a private-item link, a table row split by "\|\|" | 0 (rustdoc_warnings=0): placeholders put in code spans, the private link turned into code |
| A9 | Dead code | render.rs had #[allow(dead_code)] fn solid_bar (no callers) | Removed; no rendered output changes (24/24 goldens, lock gate 4/4) |
| A10 | Stale docs | INTERFACES.md: runtime "MLX in S3"; "Live discovery stays OUT of the running HUD and node until S8"; CLI list without --link/--engine; fleet section without the firewall | Updated; new "S8b additions" section (CLI conventions, firewall step, signing, fixtures, s8b_verify) |
| A11 | Fleet doc "Proposed node mapping (please confirm)" | proposed | "Confirmed node mapping: ..." |

Tests added: crates/app/tests/s8b_cli.rs (4), crates/heal/tests/s8b_cli.rs (1), crates/transport/tests/s8b_cli.rs (2);
cli_tests_ok=7. Workspace tests 178 passed, 0 failed (S8: 171).

Looked at, not changed:
- Locked HUD wording, colour and layout: nothing worth proposing was found, so no mockups were made. The HUD stays
  F2 OFF / F3 [OFF]; the SIM transcript and the 24 locked goldens are untouched.
- telemetry #[allow(unused_mut)] is needed off macOS and #[allow(clippy::unnecessary_cast)] covers libc field types;
  netif IfMediaReq #[allow(dead_code)] covers fields that describe the C struct layout; heal Msg
  #[allow(missing_docs)]; the two sim #[allow(clippy::needless_range_loop)]. All are justified, so they stay.
- No TODO/FIXME/unimplemented!/todo! in crates.

## 6. Verification gate (tools/s8b_verify.sh, plain bm-gate slot swarmhud-s8b under nice -n 10)

Final clean run: job j20261217-024948-00e743, started 2026-12-17 02:49:48 EST, finished 03:05:52 EST, exit 0.
(An earlier run at 02:26 had a broken overall-check section in the new script, caused by a bad text replacement; every
stage in it passed, but its overall line printed S8_VERIFY. The script was fixed and re-run as the job above.)

| check | result |
|---|---|
| S8B_VERIFY | PASS |
| release build | 0 |
| cargo clippy --workspace --all-targets -D warnings | 0 |
| cargo doc --no-deps --workspace | 0, rustdoc_warnings=0 |
| cargo test --workspace | 178 passed, 0 failed; cli_tests_ok=7; witness_hash_tests_ok=2 |
| fleet build + codesign | 0, codesign_ok=4 |
| fleet fixtures | FLEET_FIXTURES PASS, LINT_FAILED=0, 91 checks, 0 failed |
| S8 3-process loopback run x3 | S8_NET PASS runs=3 failed_checks=0; wall 12014 / 11965 / 11995 ms; net_mode lo0a+lo0b |
| release TUI 30 s idle | avg_cpu_pct=0.300, rss_kib=8208, still running after Ctrl+C: no |
| S7_VERIFY | PASS (S7_SIM PASS scenarios=8 failed_checks=0) |
| S6_VERIFY / S5B_VERIFY / S5_VERIFY / S4_VERIFY | PASS / PASS / PASS / PASS |
| S2_VERIFY | PASS |
| locked goldens | manifest_ok_before=24, manifest_ok=24 |
| lock gate | lock_gate_ok=4 |
| interfaces_unchanged | yes |
| keychain_unchanged | yes |
| leftover sockets / keyfiles | 0 / 0 |
| stray processes before / after | 0 / 0 |
| tmp/s7bm_list.tgz absent | yes |
| S8_EN5 | BLOCKED_BY_MACOS_FIREWALL (BotMachine firewall left alone; en5 moves to the fleet stage) |
