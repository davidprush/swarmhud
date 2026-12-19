# SwarmHUD S2 report: telemetry with honest Mac values

Stage S2 on BotMachine (MacBook Air M1, 8-core GPU, 16 GB, macOS 27.2.1), user grokbot, in
/Users/Shared/GrokProjects/swarmhud. 16 Dec 2026, times EST. Heavy jobs went through bm-gate with plain slots under
nice 10. Nothing was committed or pushed. No other Mac was touched, no sudo was used, and nobody was messaged.

## GPU HUD panel redesign (priority change from David via Brainstorm, 15:29 EST)
The right-hand panel (columns 80-127, rows 3-38 at 128x40) was rebuilt to the structure of the reference. The chat
pane and the top bar are unchanged. Colours were kept exactly as in S1; the reference was used only for structure.
- **Title bar.** "GPU HUD :: nvtop (Apple M1)" now sits in its own framed 3-row bar.
- **Sections.** Each section is a bordered box with its title inset in the top border:
  - GPU 0
  - GPU COMPUTE UTIL (NVTOP)
  - UNIFIED MEMORY (16 GB)
  - INFERENCE & CONTEXT
  - RING-0 RUNTIME

  Title colours are the S1 card-title style (accent, bold) in every theme.

  **Deviation:** neighbouring boxes share one border line (├ title ┤). Six fully separate boxes with framed plots need
  39 rows, and the panel has 36.
- **GPU 0.** PCIe/CORES, ARCH and PSTAT rows, then "TEMP : 30C", a segmented bar on the dark track, and a dim "95C".
- **COMPUTE UTIL.** The CORE segmented bar and %. Below it, a framed plot with 100/50/0 labels, a ┤/│ axis and faint
  dotted gridlines. Columns are solid, one column per sample with a one-column gap, in the S1 chart colour (HUDdy
  #64d2ff), with no caps. Then "GR: ACTIVE  ¦  QMD TENSOR GRAPH" (plus SIM).
- **MEMORY.** VRAM is now a segmented bar (S1 violet, #c792ff in HUDdy) with % at the right, then the USED and FREE
  rows, the full-width stacked WTS/KV/ACT bar and its legend.
- **INFERENCE.** "27.4 tok/s" in plain bold green (the giant digits are gone) and "PEAK 31.2" at the right. Below
  that, the framed history plot in the same column style (S1 amber). Its axis labels come from the data:
  axis_max(peak) = 40, so the labels are 40/20/0, not the reference's 250. Then CTX bar + %, TOKS, and
  "GEN  : 198 tok | TURNS: 3".
- **RING-0.** The rows are unchanged.
- **Plot sizes.** The compute plot gets 4 rows and the history plot 3 rows at 128x40. Other sizes share the spare rows
  between the two plots.
- **Glyphs (defect fix).** Plots now use only " ▄█" in both glyph sets. The magenta boxes were ▂▃▅▆▇, which PxPlus
  lacks. ▁ is in PxPlus, but it was dropped because it read as a detached cap.

  New test crates/app/tests/glyphs.rs checks every rendered cell against the PxPlus cmap, which is checked in as
  golden/fonts_pxplus_ibm_vga_8x16.cmap.txt (tools/dump_cmap.py, fontTools, 813 codepoints). It covers:
  - both glyph sets and all three themes
  - the HUD, Apps and App tabs
  - golden, loaded, unavailable and three simulation views
  - sizes 128x40, 100x30 and 170x50

  The test fails if any codepoint is missing. Result: pass. The render tool reports 0 missing glyphs in all 8 PNGs.
- **Palette lock.** golden/s1_reference/ holds the frozen S1 .txt and .styles.txt files. New test
  crates/app/tests/palette.rs fails if the golden-state render (full and basic) uses any fg or bg colour that is not
  in the S1 legend for that theme. Result: pass for huddy, matrix and fault.

  It also reports, without failing, one colour on states the S1 goldens never rendered: the IDLE badge's pill_bg
  (142c3d / 0b2d16 / 361117). That badge is unchanged S1 code.
- **Golden changes vs S1 reference.**
  - HUD columns 80-127: rows 3-32 and 34 changed (the redesign, plus the S2 values; row 34 is UPTM).
  - Columns 0-79: only rows 0, 1 (the S2 SIM legend and recorded values) and 38 (" TRANSCRIPT SIM ").
  - Goldens generated on BotMachine and locally are md5-identical.

## Review fixes (Brainstorm, 15:59 EST)
All fixes keep the 128x40 grid. The chat pane and the top bar are unchanged.
- **A. Separate boxes.** Each of the five sections now draws its own complete box, with no shared junction lines.
  The title bar is 3 rows.
  **Deviation, decision needed:** the 1-row gaps between boxes do **not** fit at 128x40. Below the top bar and the
  3-row title bar the panel has 33 rows. The five boxes need 30 rows plus the two plots, and the four gaps need 4
  more, so gaps with 2-row plots need 37. At 128x40 the boxes are therefore separate but adjacent. 1-row gaps are
  drawn only when the panel has at least 37 rows below the title bar (128x44 or taller, checked with
  a 128x44 text dump). Rows 0-2 of the right side hold the F2/F3 tabs, so the panel cannot grow upward.
- **B. Inset titles.** Every title is written as the corner, a dash, one space, the title and one space, so no
  border glyph touches text, including RING-0 RUNTIME and its NET SIM tag. New test crates/app/tests/titles.rs
  (2 tests) checks that every text run on a top border has exactly one leading and one trailing space, and that
  all five sections have their own bottom border.
- **C. CTX bar.** CTX now uses the same segmented bar on the dark track as VRAM and TEMP.
- **D. Plot baselines.** In both plots the axis sits 3 columns in, the y labels are right-aligned in the gutter
  against the axis, and the bottom row is the 0 baseline. On that row tick marks sit in the gap columns, and the
  columns are drawn over the baseline.
  Because of the row budget, the compute plot has 2 rows (labels 100 and 0, no 50) and the inference plot has
  1 row (label 0 only).
- **Decision 2, idle tag.** When the GPU temperature is exactly 30.00 C and GPU busy is under 3 %, the GPU 0 TEMP row
  shows "TEMP : 30C idle", with "idle" in the muted colour. The top bar is unchanged ("GPU 30C NOM"), because it has
  no spare columns. New test crates/app/tests/idle_tag.rs (2 tests).
- **Decision 3, load golden.** The default golden fixture golden/fixtures/botmachine_telemetry.txt is now the
  recording made under MLX load (16:24:58 EST: 68.87 C, 98 % busy, busy history 96-100). A copy is kept as
  botmachine_telemetry_load.txt. The earlier idle recording is kept as botmachine_telemetry_idle.txt, and the idle
  goldens are in golden/idle/ (3 themes x full/basic), with PNGs in golden/png/s2/idle/.
- **Decision 4.** "OFFLINE ... DOWN" stays on the NET line when there is no swarm source.
- **Decision 5, private sensor API.** The IOHID functions are no longer linked. They are resolved at run time with
  dlsym, and if any is missing the GPU temperature falls back to SMC Tg* or shows "--".
  SWARMHUD_SIMULATE_HID_FAILURE=1 makes the lookup behave as if the symbols were missing. New test
  crates/app/tests/hid_failure.rs runs the binary with and without that variable and checks that it exits normally
  and that the temperature is null (or comes from SMC). On BotMachine, the telemetry JSON gave gpu_temp_c 30
  normally and null with the simulation, with the other readings intact. nm -u shows no undefined IOHID symbols.
- **Glyph allowlist.** The baseline ticks are in the PxPlus cmap, but the basic-mode allowlist in sources.rs did
  not list that tick glyph, so basic_glyphs_are_pxplus_safe failed once (run at 16:27 EST). It was added to the
  allowlist, and the glyph-coverage test against the cmap passes.

## Plan row and how it was met
Plan S2: "Telemetry module with honest Mac values | Values compared with powermetrics and Activity Monitor".

**Conflict 1: the reference tools.** powermetrics needs sudo, and the S2 rules forbid sudo. Activity Monitor is a GUI
app, and grokbot has no GUI session here. I used these sudoless references instead (tools/s2_compare.sh):
- GPU busy: macmon 0.11 gpu_active_ratio (IOReport residency, an independent source), plus ioreg
  "Device Utilization %".
- Memory: vm_stat, using Activity Monitor's "Memory Used" formula (app + wired + compressed =
  anonymous - purgeable + wired + compressor). macmon ram_usage is shown as a third column.
- Thermal pressure: notifyutil -g com.apple.system.thermalpressurelevel.
- GPU cores and chip: system_profiler SPDisplaysDataType. Memory size: sysctl hw.memsize.
- GPU temperature: **there is no sudoless reference on this Mac.** macmon's gpu_temp_avg is null on every round. I
  validated it with a load test instead (below).

**Conflict 2: the S1 brief's rule "True Mac values ... with a mock".** Brainstorm decision 4 replaces this.
MockTelemetry is gone. Golden renders now use a recording of the live reader, and the runtime and swarm are labelled
simulations.

## Telemetry sources (crates/telemetry)
| Value | Source | Notes |
|---|---|---|
| chip, memory size, page size, macOS, arch | sysctl | cached |
| GPU busy % | IOAccelerator PerformanceStatistics "Device Utilization %" | public IOKit |
| GPU cores | IOAccelerator "gpu-core-count" | 8 on BotMachine |
| GPU temperature | mean of IOHID temperature sensors named "GPU" (private IOHID API, loaded at run time); SMC Tg* float keys only if there are none; else unavailable | BotMachine: "GPU MTR Temp Sensor1" + "Sensor4". SMC has no Tg* keys on this M1 / macOS 27 (which is why macmon reports null). |
| memory used | host_statistics64 (internal - purgeable + wired + compressor) x page | the Activity Monitor formula |
| thermal pressure | notify state com.apple.system.thermalpressurelevel | levels 0-4: NOM/MOD/HEAVY/TRAP/SLEEP |

Every reading is an Option. A reading that is unavailable is drawn as "--", never as 0 (see the
node01_huddy_128x40_unavailable render). Opening the reader takes about 6 ms, and a snapshot takes about 0.26 ms
(probe example).

**GPU temperature floor.** When the GPU is power-gated, both GPU MTR sensors read exactly 30.00 C. The ANE and ISP
MTR sensors behave the same way. Under load they track it.
- In the 14:49 EST load check (golden/verify/s2_gpu_load_check.txt), the reading went from 30.00 at idle to
  54.98-59.15 C at 98-99 % busy. macmon showed gpu_active 1.000 and ioreg showed 98-99 %.
- In the compare run below, it went from 30 to 52-58.4 C.

So 30 C at idle is what the sensors report, not a SwarmHUD default. **This needs a decision** (see the end of this
report).

## Comparison results (tools/s2_compare.sh, gated, 15:15:50-15:16:14 EST)
golden/verify/s2/compare/report.txt has 6 idle rounds, then 6 rounds under an MLX 2048x2048 matmul load:
```
phase    time      busy  ioreg  macmon%  | mem_used_GB sw / vm_stat / macmon | temp_sw  macmon_temp | thermal sw/ref
idle     15:15:50      0     0     0.0  |   5.68 /   5.77 /   5.78 |      30     None | 0/0
idle     15:15:52      0     0     0.0  |   5.82 /   5.82 /   5.85 |      30     None | 0/0
idle     15:15:54      0     0     0.0  |   5.84 /   5.85 /   5.84 |      30     None | 0/0
idle     15:15:55      0     0     0.0  |   5.84 /   5.87 /   5.87 |      30     None | 0/0
idle     15:15:57      0     0     0.0  |   5.84 /   5.81 /   5.82 |      30     None | 0/0
idle     15:15:59      0     0     0.0  |   5.84 /   5.82 /   5.83 |      30     None | 0/0
load     15:16:04     97    98   100.0  |   6.02 /   5.81 /   6.03 |      52     None | 0/0
load     15:16:06     98    97   100.0  |   5.97 /   6.02 /   6.02 |      52     None | 0/0
load     15:16:08    100    98   100.0  |   5.81 /   5.81 /   5.82 | 57.289063     None | 0/0
load     15:16:10     97    98   100.0  |   5.73 /   5.73 /   5.74 | 57.289063     None | 0/0
load     15:16:12     99    97   100.0  |   5.73 /   5.73 /   5.73 | 58.359375     None | 0/0
load     15:16:14     97    97   100.0  |   5.83 /   5.72 /   5.73 | 58.359375     None | 0/0
cores: swarmhud 8 / system_profiler 8; chip: swarmhud Apple M1 / system_profiler Apple M1; mem_total 17179869184 / sysctl 17179869184
gpu temp: no sudoless reference (macmon gpu_temp_avg null on all rounds: True); swarmhud idle [30, 30, 30, 30, 30, 30] -> load [52, 52, 57.289063, 57.289063, 58.359375, 58.359375]
tolerances: busy +-15 points vs macmon, memory +-2% of total vs vm_stat, thermal exact, cores exact, temp +-3C when a reference exists
RESULT PASS []
```
The tolerances were:
- busy: ±15 points vs macmon
- memory: ±2 % of total vs vm_stat
- thermal: exact
- cores: exact
- temperature: ±3 C, when a reference exists

Result: **PASS** (0 failures).

ioreg reads the same counter that SwarmHUD reads, so it is not independent. macmon is the independent check.

## Brainstorm decisions applied
1. The proto crate is kept separate.
2. S1 labels: unchanged.
3. Text: the SwarmHUD logo, Qwen3-4B with 32K, and TB on the NET line, all kept.
   - 32K now comes from ModelSpec.ctx_max.
   - The KV line "36L FP16 (MLX)" is built from ModelSpec.layers and kv_dtype.
   - TB comes from the swarm simulation (labelled).
4. **No hard-coded numbers:** every dynamic value comes from one of these sources:
   - live telemetry
   - the recorded fixture
   - process uptime
   - the terminal size
   - model-spec configuration
   - node configuration (node number, swarm number, swarm IP, port)
   - a labelled simulation

   The simulations are SimRuntime (crates/runtime) and SwarmSim (crates/app/src/sim.rs). All simulation parameters
   are named consts in those modules, not in the renderer.

   SIM labels:
   - row-0 legend " SIM: runtime, swarm "
   - INFERENCE & CONTEXT " SIM "
   - "QMD TENSOR GRAPH SIM"
   - memory legend "IMMA+ACT+GSP SIM"
   - RING-0 " NET SIM "
   - chat bottom border " TRANSCRIPT SIM "

   Each tag appears only when its source is simulated.

   Enforced by crates/app/tests/sources.rs:
   - no_hard_coded_numbers_in_render_path: renders nodes 1-3 with every source unavailable. After removing static
     labels (F1/F2/F3, "GPU 0", RING-0, the 95C scale) and the node's configuration, no digit may remain.
   - telemetry_values_are_driven_by_the_source and runtime_values_are_driven_and_labelled: changing a source changes
     the screen.
   - unavailable_is_dashes_not_zero.
5. Colours: HUDdy #c792ff (memory) and #64d2ff (chart) are kept. No new colours (docs/THEMES.md).
6. Footer: the theme keys are not on it. /help prints "Themes: Ctrl+T (next theme) F5 (HUDdy) F6 (Matrix) F7 (Fault)"
   (test help_documents_theme_keys_and_commands_work). /clear, /reset, /effort, /tools, /apps and /net work, and an
   unknown command gets "Unknown command: /x (try /help)".
7. Goldens: changed only where S2 changes the output (list below).

## Font and glyph rules
- The default font is still PxPlus IBM VGA 8x16. Cozette is an optional alternate (one Cozette render is included).
- GlyphSet::Full (the default, Ghostty) keeps the eighth-block charts.
- GlyphSet::Basic uses only " ▄█" in charts. It is selected by --glyphs basic, SWARMHUD_GLYPHS=basic, or
  auto-detected TERM_PROGRAM=Apple_Terminal. The precedence is flag > env > auto (test glyph_mode_precedence).
- PxPlus coverage (golden/verify/s2/coverage_pxplus.txt):
  - Basic dumps: **0 missing glyphs** in all three themes. They use ─│┌┐└┘▀▄█░■.
  - Full dumps: missing ▅▆▇. Ghostty draws these block elements itself. The PNG renderer marks them with magenta
    boxes on purpose.
- Basic goldens: golden/node01_{huddy,matrix,fault}_128x40_basic.{txt,styles.txt}. Basic differs from full only on
  row 26 (the tok/s chart).

## Golden changes (S1 baseline -> S2, before the HUD redesign; HUD rows are superseded by the redesign section)
The S2 goldens are identical whether generated on BotMachine (rustc 1.100.1) or on my Linux box (rustc 1.85.1); the
md5 of all 12 files matched.

Text: 16 rows changed per theme, the same rows in huddy, matrix and fault. Styles: 11 rows changed. No new style was
introduced. Rows (0-based) and why:
| Row | Change | Cause |
|---|---|---|
| 0 | " SIM: runtime, swarm " legend added | decision 4 SIM label |
| 1 | "GPU 41C NOM \| 10/16G" -> "GPU 30C NOM \| 7/16G" | mock -> recorded BotMachine values |
| 8 | TEMP 41C -> 30C (bar length too) | recorded value |
| 11-14 | CORE 62% -> 0%; busy chart mock sine -> recorded 64-sample history (0-2 %, so the chart is blank at 3 rows x 8 levels) | recorded value |
| 15 | "QMD TENSOR GRAPH" -> "... SIM" | SIM label |
| 18-20 | VRAM 62% -> 42%; USED 10158 -> 6833 MiB; FREE 6226 -> 9551 MiB | recorded value |
| 22 | "IMMA+ACT+GSP" -> "... SIM" | SIM label |
| 24 | "INFERENCE & CONTEXT" title gets " SIM " | SIM label |
| 32 | "RING-0 RUNTIME" title gets " NET SIM " | SIM label |
| 34 | UPTM 00:42:17 -> 00:01:10 | recorded process uptime |
| 38 | chat bottom border gets " TRANSCRIPT SIM " | SIM label |

Unchanged: the window title, the chat transcript text (it now comes from SwarmSim and reads the same), the INFERENCE
numbers (SimRuntime at tick 0 reproduces 27.4 / 31.2 / 1184 / 198 / 3), the footer, and the layout.

New files:
- golden/fixtures/botmachine_telemetry.txt: recorded 15:08:25 EST by "swarmhud --record-telemetry 64". uptime_s=70:
  the 64 one-second samples overran while the machine had a load1 of about 9.
- golden/*_basic.* (6 files).
- golden/png/s2/*.

## Verification after the 15:59 review fixes (tools/s2_verify.sh, gated, plain slot, nice 10)
Final run 16:28:13-16:28:22 EST, job j20261216-162813-5f5a0d. golden/verify/s2/summary.env:
- build=0 (release)
- test=0, tests_ok=51
- clippy=0 (--all-targets -- -D warnings)
- clippy_plain=0
- renders=0

The 51 tests:
- app glyphs 1 (PxPlus cmap coverage)
- app golden 5 (including idle_golden_text_and_styles_per_theme_and_glyph_set and load_golden_shows_compute_columns)
- app hid_failure 1 (simulated missing private IOHID API)
- app idle_tag 2 (30C idle tag logic and rendering)
- app palette 1 (S1 palette lock)
- app sources 11 (including no_hard_coded_numbers_in_render_path and basic_glyphs_are_pxplus_safe)
- app titles 2 (inset titles padded, never crossed by the border)
- proto 7, repair 3, runtime 3, signing 1, telemetry 4, transport 3, tui 7

Earlier run 16:27:43-16:27:52 EST: test=101, because basic_glyphs_are_pxplus_safe flagged the new baseline tick
glyph, which is in the PxPlus cmap but was missing from that test's basic-mode allowlist. The allowlist was fixed,
and the final run passed.

PxPlus coverage of the rendered PNGs (golden/verify/s2/coverage_pxplus.txt): 0 missing glyphs in full and basic
mode, for all three themes.

## Idle CPU and memory on the final build (decision 6)
tools/idle_s2.sh 1800, run through bm-gate in a plain slot under nice 10. The live TUI ran at 128x40 in a private
tmux pty, with live MacTelemetry and the labelled simulations.

| Run | Build | Window (EST) | CPU time | Avg CPU | ps %CPU (min / median / max) | RSS |
|---|---|---|---|---|---|---|
| 30 min | final build after the 15:59 fixes | 16:29:15-16:59:39 | 3.03 s | **0.168 %** | 0.0 / 0.0 / 0.9 | 7424 KiB at start, 7760 at end (range 7664-7760) |
| 30 min | S2, before the HUD redesign | 15:16:44-15:47:04 | 2.44 s | 0.136 % | 0.0 / 0.0 / 0.9 | 7392 at start, 6688 at end (range 6688-7760) |
| 10 min | after the HUD redesign | 15:47:22-15:57:29 | 1.02 s | 0.170 % | 0.0 / 0.0 / 0.9 | 7376 at start, 7680 at end (range 7616-7680) |

In the final run, UPTM on screen reached 00:30:26, and the app quit cleanly on Ctrl+C. The result is within the
plan's budget of under 1 % idle CPU. Output: golden/verify/s2/idle_1800s.txt. No swarmhud or tmux process was left
running afterwards.

## Renders reviewed (after the 15:59 fixes)
I looked at the load goldens for all three themes (full), HUDdy basic, the HUDdy idle golden, the 2x GPU panel crop,
and the unavailable view.
- The five sections are separate boxes with padded inset titles. No border touches a title.
- CTX has the full segmented track.
- The compute columns sit on the 0 baseline, and the labels are right-aligned against the axis.
- The idle golden shows "30C idle".
- No missing-glyph boxes appear.
- **Not met at 128x40:** there are no 1-row gaps between the boxes (see A above), and the plots are too short for
  the 50 label.

## Files
- **New:**
  - crates/app/src/sim.rs, crates/app/tests/sources.rs, crates/telemetry/src/mac.rs, crates/telemetry/examples/probe.rs
  - tools/s2_verify.sh, tools/s2_compare.sh, tools/idle_s2.sh, tools/s2_gpu_load_check.sh
  - golden/fixtures/, golden/*_basic.*, golden/png/s2/, golden/verify/s2/, golden/verify/s2_gpu_load_check.txt
  - docs/S2_REPORT.md
- **Changed:**
  - crates/telemetry/src/lib.rs, crates/runtime/src/lib.rs, crates/proto/src/lib.rs (swarm_ip, SWARM_SUBNET)
  - crates/tui/src/{view,render,lib}.rs, crates/app/src/{lib,main}.rs, crates/app/tests/golden.rs
  - golden/node01_*_128x40.{txt,styles.txt}
  - README.md, docs/INTERFACES.md, docs/THEMES.md
- **Tool installs:** mlx 0.32.5 was installed into the project venv (tools/venv) for the GPU load tests only. It is
  not a SwarmHUD dependency.

## Decisions needed
1. **Gaps between boxes (fix A).** Separate boxes with 1-row gaps do not fit at 128x40 (33 rows available, 37
   needed). Options:
   - Keep separate adjacent boxes at 128x40 and use gaps only on taller terminals (current).
   - Drop content rows.
   - Allow a taller grid, which the brief ruled out.
2. **Short plots.** At 128x40 the compute plot has 2 rows (labels 100 and 0) and the inference plot 1 row (label 0),
   so the 50 / mid labels are not shown. This is the same row budget as item 1.
3. **Idle tag placement.** The "idle" tag is on the GPU 0 TEMP row only. The top bar has no spare columns. Is that
   acceptable?
4. **powermetrics.** A powermetrics cross-check still needs sudo, which David would have to run himself. The sudoless
   comparison (macmon, ioreg, vm_stat, notifyutil, system_profiler) passed.

Settled by the 15:59 decisions: the idle-temperature tag (2), the load golden (3), keeping OFFLINE/DOWN (4), and the
private sensor API with graceful degradation (5).
