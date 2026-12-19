# SwarmHUD S1 report (Dec 16, 2026 ET)

## Grid assumption
Reference window about 1024x672 pt in Ghostty. With an 8x16 pt cell (PxPlus IBM VGA 8x16 at font-size 16,
which is exactly 2x on a Retina display) the window holds 128 columns; 672 pt minus the title bar (~28 pt)
leaves ~40 rows. The golden grid is **128 x 40** (1024 x 640 px renders at 1x). Cozette (6x13) in the same
window would give ~170 x 50; the layout scales (a 170x50 render is included) and needs at least 100 x 30.

## Layout (128 x 40)
- Rows 0-2 top bar: SwarmHUD logo, "Qwen3-4B / SWARM #1 DOCTOR"; green status "GPU 41C NOM | 10/16G | 27.4 t/s"
  then "10.77.0.11:8080 | CTX 1184/32K"; tabs F1:HUD (outlined, focus colour), F2:APPS, F3:sysmon, FOCUS:CHAT (cyan),
  amber "■ INFERRING" badge.
- Cols 0-79 chat: "CHAT :: Qwen3-4B-4bit" with "32K | EFF:OFF | TOOLS:OFF" right; Swarm>/Node 3> green-cyan, Qwen3> cyan
  with ink text; input line at the bottom.
- Cols 80-127: "GPU HUD :: nvtop (Apple M1)" then cards GPU 0 (PCIe, ARCH, PSTAT, TEMP green segments),
  GPU COMPUTE UTIL (NVTOP) (amber segmented CORE bar, teal chart, GR: ACTIVE | QMD TENSOR GRAPH),
  UNIFIED MEMORY (16 GB) (lavender VRAM bar, USED, FREE, cyan WTS / amber KV / lavender IMMA+ACT+GSP stacked bar + legend),
  INFERENCE & CONTEXT (big green 27.4 tok/s, amber PEAK and chart, CTX bar, TOKS, GEN),
  RING-0 RUNTIME (HOST, UPTM, KV, I/O, NET TB ... LIVE CRC ... HEALTHY).
- Row 39 footer: llm.asm key hints and slash commands, verbatim.

## Font comparison
See golden/png/font_compare_chat_2x.png and the *_pxplus-vga8x16.png / *_cozette.png renders, and golden/verify/coverage.jsonl.

| | PxPlus IBM VGA 8x16 (VileR) | Cozette 1.30.0 |
|---|---|---|
| License | CC BY-SA 4.0, credit VileR (done in NOTICE) | MIT |
| Cell | 8x16 -> 128x40 in a 1024-pt-wide window (the golden grid) | 6x13 -> ~170x50 in the same window |
| Look vs reference | Chunky IBM VGA, closest to "large chunky bitmap VGA-style" | Cleaner, thinner, smaller; ■ is a full block so segmented bars look solid |
| Glyphs the UI uses (─│┌┐└┘▀▁▂▃▄▅▆▇█░■) | Missing U+2582 ▂, U+2583 ▃, U+2585 ▅, U+2586 ▆, U+2587 ▇ (chart eighth blocks; magenta boxes in the renders) | All present |

Recommendation: PxPlus IBM VGA 8x16 for the Ghostty config (font-family = "PxPlus IBM VGA 8x16", font-size = 16,
an exact 2x on Retina). Ghostty draws box-drawing and block-element characters itself, so the missing eighth blocks
should not matter there (not yet checked in a real Ghostty window; BotMachine has no GUI session for this bot).
Terminal.app would take those five glyphs from a fallback font. Cozette is the fallback if share-alike is unwanted
or if full glyph coverage in Terminal.app matters more than the chunky look.

## Results (BotMachine, rustc 1.100.1, clippy 0.1.100; run 14:38 ET via bm-gate)
- cargo build --release: exit 0, 0 warnings.
- cargo test: exit 0, 31 passed, 0 failed (includes golden text+style snapshots for 3 themes at 128x40).
- cargo clippy --all-targets -- -D warnings: exit 0. cargo clippy -- -D warnings: exit 0.
- Renders: exit 0 (golden/png).
- Idle CPU (tools/idle_cpu.sh, tmux pty 128x40, 30 s): CPU time 0.01 s -> 0.01 s, 0.000 % average,
  30/30 ps samples 0.0 %, RSS 2976 KiB. Ctrl+T theme switch worked after idling; Ctrl+C quit cleanly.
- Live check (tmux): pane title set by OSC 2 = "NODE 01 · DOCTOR · SwarmHUD (M1 · 10.77.0.11)";
  --telemetry sysctl shows Apple M1, 16 GB, macOS 27.2.1 and "--" for values it cannot read yet.
