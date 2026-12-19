# SwarmHUD

**SwarmHUD** is a portable macOS Apple Silicon swarm terminal — a userland port of the [alesha-pro/llm.asm](https://github.com/alesha-pro/llm.asm/tree/alesha-pro/baremetal-swarm) bare-metal swarm demo (MIT; see `LICENSE` and `NOTICE`). Built in Rust with `ratatui` for Ghostty (with automatic 256-color / basic-glyph fallback for Terminal.app), it runs local MLX models on every node over Thunderbolt Bridge (with automatic Ethernet and Wi-Fi fallback), signs fleet messages with HMAC-SHA256 using Keychain-sealed keys, and includes a sandboxed A/B hot-swap self-heal loop.

---

## Highlights (S10 Pass 21.1)

- **Bare `swarmhud` Launch & Guided Onboarding:** Run `swarmhud` with no flags to auto-attach to the local MLX engine (`mlx_lm.server`) and live HMAC-signed fleet status. Run `swarmhud init` for interactive first-time setup on any Apple Silicon Mac (zero hardcoded hostnames or IPs).
- **Option C Multi-View GPU HUD (`F1:HUD`):**
  - **Local view (default):** Live Apple Silicon GPU utilization, temperature, unified memory, thermal pressure, inference `tok/s`, and ring-0 runtime status.
  - **`[ALL]` Fleet Overview:** Compact TB4/Mesh Dataflow Topology showing every live node, role, active link (`TB`/`ETH`/`WIFI`), and live directional flow during routed inference, paired with synchronized all-node GPU %, Unified Memory, temperature, and `tok/s` graphs + fleet total.
  - **`[<host>]` Single-Node Drill-Down:** Option C `nvtop` view for any enrolled peer driven by its HMAC-signed `/swarm/status` telemetry, plus a compact Live Flow strip during active routing.
  - Switch views anytime via `/hud [local|all|<host>]`, the `F4` settings modal, or `[` / `]` / `Left` / `Right` when `FOCUS:HUD` is active.
  - **Pass 21.1 clipping polish:** the `[ALL]` topology rows, flow line, all-node graphs (MEM, temperature, `tok/s`) and fleet total, and the `[<host>]` Live Flow strip adapt to the right-pane width, so hostnames, GPU %, and `HMAC` are never cut off at the right edge on narrow or standard panes.
- **Smart Chat Routing:**
  - `/route auto` — least-loaded routing (prefers lowest `active_requests`, then lowest `gpu_util_pct` / memory pressure, with a slight local tie-breaker when idle and automatic failover).
  - `/route balance` — distributes consecutive prompts across healthy nodes round-robin / least-recently-used over TB4.
  - `/route local` — local MLX engine only.
  - `/route peer:<host>` — pin chat prompts to a specific enrolled peer.
  - Persisted in `~/.config/swarmhud/hud-defaults.conf` (`0600`).
- **Chat UX:** Command history (`Up`/`Down`), transcript scrolling (`PageUp`/`PageDown`, `Shift+Up`/`Shift+Down`, `Home`/`End`, with `[SCROLLED +N]` indicator and auto-return on `End` or submit), selectable timestamps (`/timestamps off|hhmm|24h|12h`), and real remote model reply labels (`<model> (via <host>)>`).
- **Signed Fleet Mesh & Security:**
  - `swarmhud-s10-net` serves HMAC-SHA256 signed `/swarm/status` (including optional GPU/load/flow telemetry) and remote-admin / chat-proxy endpoints over Thunderbolt Bridge (`<TB4_IP>`), Ethernet, or Wi-Fi (`192.0.2.x` in examples).
  - Fleet keys are sealed to macOS Keychain via P-256 Enclave/Keychain ACLs bound to `SwarmHUDNode.app` (`com.davidrush.swarmhud.s10.node`), with optional per-user GUI LaunchAgent auto-start.
  - Sandboxed A/B hot-swap repair slot and Owner/Doctor/Witness self-heal protocol.

---

## Quick Start (Any Apple Silicon Mac)

```zsh
# Build the workspace (requires Rust toolchain; local MLX runtime for live inference)
cargo build --release --workspace

# Interactive first-time setup (generates node config and peer table templates)
target/release/swarmhud init

# Bare launch (auto-attaches to local MLX engine + live signed fleet status if configured)
target/release/swarmhud

# Explicit flags & help
target/release/swarmhud --help
target/release/swarmhud fleet --help
target/release/swarmhud [--theme huddy|matrix|fault] [--glyphs full|basic] [--telemetry live|none] [--no-sim]
```

### Key Binaries

| Binary | Role |
|---|---|
| `swarmhud` | Interactive `ratatui` TUI, `swarmhud init`, and `swarmhud fleet` CLI wrapper |
| `swarmhud-s10-net` | HMAC-signed fleet daemon (`/swarm/status`, peer table, Keychain sealing, model-fit, remote-admin, chat proxy) |
| `swarmhud-discover` | Read-only macOS network interface discovery (Thunderbolt Bridge / Ethernet / Wi-Fi) |
| `swarmhud-s7-sim` | 3-node Owner/Doctor/Witness self-heal simulator |
| `swarmhud-s8-net` | Frozen S9 baseline multi-process socket harness |

---

## Keys & Slash Commands

- **Navigation & Focus:** `TAB` / `Ctrl+W` toggle `FOCUS:CHAT` / `FOCUS:HUD`; `F1` HUD, `F2` Apps, `F3` App, `F4` Settings & Control modal, `ESC` return to chat.
- **Multi-View HUD:** `[` / `]` or `Left` / `Right` (when `FOCUS:HUD`), or `/hud [local|all|<host>]`.
- **Themes & Redraw:** `Ctrl+T` cycle theme, `F5` HUDdy, `F6` Matrix, `F7` Fault, `Ctrl+L` redraw, `Ctrl+C` / `Ctrl+Q` quit.
- **Chat & Routing:** `Up`/`Down` input history, `PageUp`/`PageDown` / `Shift+Up`/`Shift+Down` / `Home`/`End` transcript scroll; `/help`, `/route [auto|balance|local|peer:<host>]`, `/timestamps [off|hhmm|24h|12h]`, `/status`.

---

## Verification

```zsh
# Full S10 verification gate (builds workspace, runs cargo test/clippy/doc, goldens, S9 regression, and S10 E2Es)
nice -n 10 bash tools/s10_verify.sh

# Standalone fleet E2Es
nice -n 10 bash tools/s10_p10_consolidated_e2e.sh
nice -n 10 bash tools/s10_p8c_fullchain_e2e.sh
nice -n 10 zsh -f tools/s10_p8c_engine_recovery_test.sh
```

---

## Documentation

- `docs/INTERFACES.md` — crate APIs and binary contracts
- `docs/THEMES.md` — HUDdy / Matrix / Fault palette mapping
- `docs/S1_REPORT.md` … `docs/S10_*` — per-stage verification reports and design notes
- `golden/` — locked text/style goldens and recorded telemetry fixtures

---

## Acknowledgments & License

SwarmHUD builds on the work and ideas of others. With thanks to:

- **Alexey Fateev (`alesha-pro`)** — [`alesha-pro/llm.asm`](https://github.com/alesha-pro/llm.asm/tree/alesha-pro/baremetal-swarm) (`alesha-pro/baremetal-swarm` branch, MIT): the original inspiration, and the protocol, status, layout, and theme specifications for this macOS userland port. No code was copied verbatim; the full MIT notice is in [`NOTICE`](NOTICE).
- **`btop`** ([`aristocratos/btop`](https://github.com/aristocratos/btop)) and **`nvtop`** ([`Syllo/nvtop`](https://github.com/Syllo/nvtop)) — visual and UX inspiration for the Option C GPU HUD graphs and the in-TUI settings modal.
- **Apple MLX & `mlx-lm`** ([`ml-explore/mlx`](https://github.com/ml-explore/mlx), [`ml-explore/mlx-lm`](https://github.com/ml-explore/mlx-lm)) — the local Apple Silicon inference runtime.
- **`ratatui`** ([`ratatui/ratatui`](https://github.com/ratatui/ratatui)) — the Rust terminal UI framework.
- **Fonts & Theme:** **VileR** ([The Ultimate Oldschool PC Font Pack v2.2](https://int10h.org/oldschool-pc-fonts/), `PxPlus IBM VGA 8x16`, CC BY-SA 4.0), **the-moonwitch (`slavfox`)** ([Cozette 1.30.0](https://github.com/the-moonwitch/Cozette), MIT), and the **HUDdy themes** ([`davidprush/huddy-themes`](https://github.com/davidprush/huddy-themes), MIT).

**License:** MIT License, Copyright (c) 2026 David P. Rush. See [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE).
