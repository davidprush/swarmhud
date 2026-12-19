//! swarmhud binary.
//!
//! swarmhud [--theme huddy|matrix|fault] [--glyphs full|basic] [--telemetry live|none] [--fixture PATH] [--no-sim] [--sim] [--node 1|2|3] [--link tb|eth|wifi|offline] [--link-log NODE.links]
//! swarmhud --dump-json|--dump-text THEME [COLSxROWS] (default 128x40) [--fixture PATH] [--glyphs basic] [--no-sim] [--telemetry none] [--link tb|eth|wifi|offline] [--link-log NODE.links]
//! swarmhud --record-telemetry SECONDS   (fixture record of the live reader, to stdout)
//! swarmhud --telemetry-json             (one live snapshot as JSON)
//! swarmhud --dump-telemetry N           (N live snapshots, one JSON line per second, with a unix timestamp)
//! swarmhud --telemetry-probe            (every temperature sensor the reader can see)
//! swarmhud --engine mlx|llamacpp|strata [--engine-url URL] [--engine-model ID]   (S3: live local engine instead of the SIM runtime)
//! swarmhud --engine KIND [--engine-url URL] [--engine-model ID] --engine-chat PROMPT [--render OUT.json]
//!                                        (one chat through the adapter; prints measured tok/s as JSON)
//! swarmhud --help                       (this usage on stdout; a usage error prints the reason and the usage on stderr, exit 2)
//!
//! Live loop: telemetry is sampled on a 1 Hz schedule; the screen is redrawn only when the
//! ViewModel changed (or on input/resize). Between ticks the process blocks in poll.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle};
use ratatui::crossterm::{cursor, execute};
use ratatui::prelude::CrosstermBackend;
use ratatui::Terminal;
use swarmhud::{
    apply_link, buffer_json, buffer_text, build_view, link_from_log, parse_link, glyph_mode, golden_view_sized, io_desc, model_for, model_labels, render_buffer, submit_live,
    BusyHistory, Effect, Fixture, Inputs, NodeConfig, Services, SwarmSim, UiState, REF_COLS, REF_ROWS,
};
use swarmhud_runtime::engines::{strata_gate, EngineConfig, EngineKind, HttpEngine};
use swarmhud_runtime::{ModelRuntime, NoModel, SimRuntime};
use swarmhud_tui::{ChatLine, Tag};
use std::sync::{Arc, Mutex};
use swarmhud_telemetry::{probe, MacTelemetry, NoTelemetry, RecordedTelemetry, Snapshot, Telemetry};
use swarmhud_tui::{map_key, window_title, Action, ColorMode, Focus, GlyphSet, Key, NodeScreen, Tab, Theme, ThemeId, ViewModel};

/// The CLI help (printed by --help on stdout, and after any usage error on stderr).
const USAGE: &str = "usage: swarmhud [OPTIONS]
       swarmhud init [--config-dir DIR]
       swarmhud fleet [FLEET_OPTIONS] COMMAND [ARGS...]
       swarmhud --dump-json|--dump-text THEME [COLSxROWS] [OPTIONS]
       swarmhud --engine KIND [--engine-url URL] [--engine-model ID] --engine-chat PROMPT [--render OUT.json]
       swarmhud --record-telemetry SECONDS | --telemetry-json | --dump-telemetry N | --telemetry-probe
       swarmhud -h | --help

Operational Launch (default when run with no arguments):
  Auto-detects ~/.config/swarmhud/hud-defaults.conf and engine-s10.conf, selects MLX mode,
  attaches to (or starts) the local MLX engine, and polls live S10 node status & peers.

Options:
  --sim                           Force simulated mode (skip local MLX engine auto-launch)
  --no-sim                        Require live telemetry (no simulated values)
  --engine mlx|llamacpp|strata    Select inference engine backend (overrides defaults)
  --engine-url URL                Explicit engine HTTP endpoint (e.g. http://127.0.0.1:18430)
  --engine-model ID               Explicit model identifier for engine requests
  --theme huddy|matrix|fault      Select color theme (default: huddy or saved default)
  --glyphs full|basic             Unicode glyph density (auto-falls back to basic in Terminal.app)
  --telemetry live|none           Enable or disable live macOS telemetry sampling
  --fixture PATH                  Load recorded telemetry fixture JSON
  --node 1|2|3                    Select simulated/display node slot
  --link tb|eth|wifi|offline      Override link display state for offline inspection
  --link-log NODE.links           Replay link transitions from a log file
  -h, --help                      Print this help and exit 0

Fleet CLI (run 'swarmhud fleet --help' for full options & exit codes):
  swarmhud fleet status                         Signed /swarm/status of every enrolled Mac
  swarmhud fleet fit                            llmfit-style Model-Fit Advisor (nodes x models)
  swarmhud fleet logs NODE [LINES]              Redacted remote node log tail
  swarmhud fleet start|stop|restart|drain NODE  Remote engine control (Proceed? [y/n])
  swarmhud fleet switch-model NODE MODEL [--default]
  swarmhud fleet change-roles NODE ROLES        Role update (Proceed? [y/n])
  swarmhud fleet undo-role-change NODE          Revert last role change (Proceed? [y/n])

In-TUI Controls:
  F4 | /menu | /settings | m (outside Chat)     btop-style Settings & Control Menu
  TAB | Ctrl+W focus   F1 HUD   F2 Apps   F3 Sysmon   F5-F7 Themes   /help   Ctrl+C quit";

/// A usage error: the reason (if any), then the help, on stderr; exit code 2.
fn bad(msg: &str) -> ! {
    if !msg.is_empty() { eprintln!("swarmhud: {msg}"); }
    eprintln!("{USAGE}");
    std::process::exit(2)
}

fn invalid(flag: &str, v: &str) -> ! { bad(&format!("invalid value '{v}' for {flag}")) }

fn parse_size(s: &str) -> Option<(u16, u16)> {
    let (c, r) = s.split_once('x')?;
    Some((c.parse().ok()?, r.parse().ok()?))
}

#[derive(Default)]
struct Opts {
    theme: Option<ThemeId>,
    glyphs: Option<String>,
    telemetry_none: bool,
    fixture: Option<String>,
    no_sim: bool,
    sim: bool,
    node: Option<u8>,
    dump: Option<(bool, ThemeId, (u16, u16))>,
    engine: Option<EngineConfig>,
    engine_chat: Option<String>,
    render: Option<String>,
    link: Option<Option<swarmhud_transport::LinkKind>>,
    link_log: Option<String>,
    config_dir: Option<std::path::PathBuf>,
}

/// --link wins; else the latest "HUD X" line of --link-log (re-read on every view); else the view's own link.
fn link_choice_of(link: Option<Option<swarmhud_transport::LinkKind>>, log: Option<&str>) -> Option<Option<swarmhud_transport::LinkKind>> {
    link.or_else(|| log.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| link_from_log(&t)))
}
fn link_choice(o: &Opts) -> Option<Option<swarmhud_transport::LinkKind>> { link_choice_of(o.link, o.link_log.as_deref()) }

fn json_str(v: &Option<String>) -> String {
    v.as_ref().map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))).unwrap_or_else(|| "null".into())
}
fn json_num<T: std::fmt::Display>(v: Option<T>) -> String { v.map(|x| x.to_string()).unwrap_or_else(|| "null".into()) }

fn snapshot_json(s: &Snapshot) -> String {
    format!(
        "{{\"chip\":{},\"gpu_cores\":{},\"mem_total_bytes\":{},\"mem_used_bytes\":{},\"page_size\":{},\"gpu_temp_c\":{},\"gpu_temp_src\":{},\"gpu_busy_pct\":{},\"thermal_level\":{},\"os_version\":{},\"arch\":{}}}",
        json_str(&s.chip), json_num(s.gpu_cores), json_num(s.mem_total_bytes), json_num(s.mem_used_bytes), json_num(s.page_size),
        json_num(s.gpu_temp_c), json_str(&s.gpu_temp_src), json_num(s.gpu_busy_pct), json_num(s.thermal.map(|t| t.level())),
        json_str(&s.os_version), json_str(&s.arch)
    )
}

/// S9 NET-line source (proposal, pending David's OK): unset = today's exact NET line.
enum S9Src { Fixed(String), File(String) }
static S9: std::sync::OnceLock<S9Src> = std::sync::OnceLock::new();
/// S9 NET-line state: --s9-net VALUE, or --s9-status PATH (a saved /swarm/status body, re-read with each view).
fn s9_state() -> Option<swarmhud_tui::S9Net> {
    match S9.get()? {
        S9Src::Fixed(v) => swarmhud::parse_s9_net(v),
        S9Src::File(p) => swarmhud::s9_net_from_status(&std::fs::read_to_string(p).ok()?),
    }
}

mod fleet;

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // S10: 'swarmhud fleet ...' is a separate command-line surface; every other invocation is unchanged.
    if args.first().map(String::as_str) == Some("fleet") { std::process::exit(fleet::main(&args[1..])); }
    if args.first().map(String::as_str) == Some("init") { std::process::exit(swarmhud::init::cli_main(&args[1..])); }
    let mut o = Opts::default();
    let mut i = 0;
    let arg = |i: usize| args.get(i).cloned().unwrap_or_else(|| bad(&format!("{} needs a value", args[i - 1])));
    while i < args.len() {
        match args[i].as_str() {
            "--theme" => { o.theme = Some(ThemeId::parse(&arg(i + 1)).unwrap_or_else(|| invalid("--theme", &args[i + 1]))); i += 1; }
            "--glyphs" => { let g = arg(i + 1); if GlyphSet::parse(&g).is_none() { invalid("--glyphs", &args[i + 1]) } o.glyphs = Some(g); i += 1; }
            "--telemetry" => { o.telemetry_none = match arg(i + 1).as_str() { "none" => true, "live" => false, _ => invalid("--telemetry", &args[i + 1]) }; i += 1; }
            "--fixture" => { o.fixture = Some(arg(i + 1)); i += 1; }
            "--no-sim" => o.no_sim = true,
            "--sim" => o.sim = true,
            "--link" => { o.link = Some(parse_link(&arg(i + 1)).unwrap_or_else(|| invalid("--link", &args[i + 1]))); i += 1; }
            "--link-log" => { o.link_log = Some(arg(i + 1)); i += 1; }
            "--config-dir" => { o.config_dir = Some(std::path::PathBuf::from(arg(i + 1))); i += 1; }
            "--s9-net" => { let v = arg(i + 1); if swarmhud::parse_s9_net(&v).is_none() { invalid("--s9-net", &v) } let _ = S9.set(S9Src::Fixed(v)); i += 1; }
            "--s9-status" => { let _ = S9.set(S9Src::File(arg(i + 1))); i += 1; }
            "--engine" => {
                let name = arg(i + 1);
                if EngineKind::parse(&name).is_none() { invalid("--engine", &name) }
                // The flag picks the engine; the other SWARMHUD_*/STRATA_* variables still apply.
                o.engine = EngineConfig::from_vars(|k| if k == "SWARMHUD_ENGINE" { Some(name.clone()) } else { std::env::var(k).ok() });
                i += 1;
            }
            "--engine-model" => { let m = arg(i + 1); match o.engine.as_mut() { Some(c) => c.model = m, None => bad("--engine-model needs --engine KIND before it") } i += 1; }
            "--engine-url" => { let u = arg(i + 1); match o.engine.as_mut() { Some(c) => c.url = u, None => bad("--engine-url needs --engine KIND before it") } i += 1; }
            "--engine-chat" => { o.engine_chat = Some(arg(i + 1)); i += 1; }
            "--render" => { o.render = Some(arg(i + 1)); i += 1; }
            "--node" => { o.node = Some(arg(i + 1).parse().ok().filter(|n| (1..=3).contains(n)).unwrap_or_else(|| invalid("--node", &args[i + 1]))); i += 1; }
            "--dump-json" | "--dump-text" => {
                let t = ThemeId::parse(&arg(i + 1)).unwrap_or_else(|| invalid(&args[i], &args[i + 1]));
                // COLSxROWS is optional: only a value that parses as a size is consumed (an option after the theme is not).
                let size = args.get(i + 2).and_then(|s| parse_size(s));
                o.dump = Some((args[i] == "--dump-json", t, size.unwrap_or((REF_COLS, REF_ROWS))));
                i += if size.is_some() { 2 } else { 1 };
            }
            "--record-telemetry" => {
                let n: u32 = arg(i + 1).parse().unwrap_or_else(|_| invalid("--record-telemetry", &args[i + 1]));
                return record(n);
            }
            "--dump-telemetry" => {
                let n: u32 = arg(i + 1).parse().ok().filter(|n| *n > 0).unwrap_or_else(|| invalid("--dump-telemetry", &args[i + 1]));
                return dump_telemetry(n);
            }
            "--telemetry-json" => { println!("{}", snapshot_json(&MacTelemetry::new().snapshot())); return Ok(()); }
            "--telemetry-probe" => {
                for s in probe() { println!("{}\t{}\t{:.2}", s.source, s.name, s.celsius); }
                return Ok(());
            }
            "-h" | "--help" => { println!("{USAGE}"); return Ok(()); }
            other => bad(&format!("unknown argument '{other}'")),
        }
        i += 1;
    }
    if o.engine.is_none() { o.engine = EngineConfig::from_vars(|k| std::env::var(k).ok()); }
    let tp = std::env::var("TERM_PROGRAM").ok();
    if let Some(p) = o.engine_chat.clone() { return engine_chat(&o, &p); }
    let glyphs = glyph_mode(o.glyphs.as_deref(), std::env::var("SWARMHUD_GLYPHS").ok().as_deref(), tp.as_deref());
    if let Some((json, t, (c, r))) = o.dump {
        let theme = Theme::new(t, ColorMode::TrueColor);
        let vm = if o.no_sim || o.telemetry_none {
            let snap = match &o.fixture { Some(p) if !o.telemetry_none => Fixture::parse(&std::fs::read_to_string(p)?, p).snap, _ => Snapshot::default() };
            let inp = Inputs { cfg: NodeConfig::default(), snap: &snap, busy: &[], uptime_s: None, runtime: None, swarm: None, io_desc: io_desc(Some("ghostty"), c, r), glyphs };
            build_view(&inp, &UiState::default())
        } else {
            let p = o.fixture.clone().unwrap_or_else(|| swarmhud::golden_fixture_path().display().to_string());
            golden_view_sized(&Fixture::parse(&std::fs::read_to_string(&p)?, &p), glyphs, c, r)
        };
        let mut vm = vm;
        if let Some(l) = link_choice(&o) { apply_link(&mut vm, l); }
        vm.s9_net = s9_state();
        let buf = render_buffer(&vm, &theme, c, r);
        let out = if json { buffer_json(&buf, &theme) } else { buffer_text(&buf) };
        io::stdout().write_all(out.as_bytes())?;
        return Ok(());
    }
    run(o, glyphs, tp)
}

/// Non-interactive telemetry dump for cross-checks (e.g. against sudo powermetrics): one JSON line
/// per second with the unix time in ms, flushed after each line.
fn dump_telemetry(n: u32) -> io::Result<()> {
    let mut t = MacTelemetry::new();
    let mut out = io::stdout().lock();
    for k in 0..n {
        if k > 0 { std::thread::sleep(Duration::from_secs(1)); }
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let j = snapshot_json(&t.snapshot());
        writeln!(out, "{{\"unix_ms\":{ms},{}", &j[1..])?;
        out.flush()?;
    }
    Ok(())
}

/// Build the live engine from the config, enforcing the local-only rule and the Strata gate.
fn make_engine(cfg: &EngineConfig, snap: &Snapshot, ctx: u32) -> Result<HttpEngine, String> {
    if cfg.kind == EngineKind::Strata {
        strata_gate(cfg, snap.mem_total_bytes.unwrap_or(0), swarmhud_telemetry::internal_free_bytes()).map_err(|e| format!("Strata disabled: {e:?}"))?;
    }
    let mut cfg = cfg.clone();
    // MLX: the model the server was started with, or the opt-in 9B on a 16 GB node (node config).
    if cfg.kind == EngineKind::Mlx { cfg.model = cfg.mlx_model(snap.mem_total_bytes); }
    let mut e = HttpEngine::new(cfg.clone(), ctx).map_err(|e| e.to_string())?;
    if let Some(spec) = model_for(snap) { e.load(&spec).map_err(|err| format!("{} not reachable: {err}", cfg.url))?; } else { e.probe().map_err(|err| err.to_string())?; }
    Ok(e)
}

/// One chat through the engine adapter; prints the measurements (and optionally renders the HUD).
fn engine_chat(o: &Opts, prompt: &str) -> io::Result<()> {
    let cfg = o.engine.clone().unwrap_or_else(|| bad("--engine-chat needs --engine KIND (or SWARMHUD_ENGINE)"));
    let mut t = MacTelemetry::new();
    let snap = t.snapshot();
    let ctx = model_for(&snap).map(|m| m.ctx_max).unwrap_or(0);
    let e = match make_engine(&cfg, &snap, ctx) { Ok(e) => e, Err(msg) => { eprintln!("{msg}"); std::process::exit(1) } };
    // Generate on a worker; sample telemetry meanwhile, like the live loop, so the render's CORE bar and
    // plot come from live samples (never a stale one).
    let (e2, p2) = (e.clone(), prompt.to_string());
    let h = std::thread::spawn(move || { let mut text = String::new(); let m = e2.chat(&p2, 128, &mut |s| text.push_str(s)); (m, text) });
    let mut busy = BusyHistory::default();
    while !h.is_finished() { busy.push(t.snapshot().gpu_busy_pct); std::thread::sleep(Duration::from_millis(500)); }
    let (m, text) = h.join().map_err(|_| io::Error::other("chat worker panicked"))?;
    let m = m.map_err(|err| io::Error::other(err.to_string()))?;
    println!("{{\"engine\":\"{}\",\"endpoint\":\"{}\",\"source\":\"{}\",\"prompt_tokens\":{},\"gen_tokens\":{},\"decode_tps\":{:.2},\"prompt_tps\":{},\"ttft_s\":{:.3},\"text\":{}}}",
        cfg.kind.label(), e.endpoint().url(), m.source, m.prompt_tokens, m.gen_tokens, m.decode_tps, m.prompt_tps.map(|v| format!("{v:.2}")).unwrap_or_else(|| "null".into()), m.ttft_s,
        swarmhud_runtime::json::quote(&text));
    if let Some(path) = &o.render {
        // Two more one-second samples after the stream ends, then the current one.
        for _ in 0..2 { std::thread::sleep(Duration::from_secs(1)); busy.push(t.snapshot().gpu_busy_pct); }
        let snap = t.snapshot();
        busy.push(snap.gpu_busy_pct);
        let tp = std::env::var("TERM_PROGRAM").ok();
        let cfg_n = NodeConfig::default();
        let (_, full, prefix) = model_labels(model_for(&snap).as_ref());
        let swarm = SwarmSim::state(&cfg_n, &snap, &full, &prefix);
        let inp = Inputs { cfg: cfg_n, snap: &snap, busy: &busy.0, uptime_s: None, runtime: Some((e.stats(), false)), swarm: Some((swarm, true)),
            io_desc: io_desc(tp.as_deref(), REF_COLS, REF_ROWS), glyphs: GlyphSet::Full };
        let mut ui = UiState::default();
        ui.log.push(ChatLine::new("You> ", Tag::Amber, prompt, Tag::Text));
        ui.log.push(ChatLine::new(&format!("{}> ", cfg.kind.label()), Tag::Accent, &swarmhud::font_safe(text.trim()), Tag::Text));
        let buf = render_buffer(&build_view(&inp, &ui), &Theme::huddy(), REF_COLS, REF_ROWS);
        std::fs::write(path, buffer_json(&buf, &Theme::huddy()))?;
    }
    Ok(())
}

fn record(n: u32) -> io::Result<()> {
    let start = Instant::now();
    let mut t = MacTelemetry::new();
    let mut busy = BusyHistory::default();
    let mut snap = t.snapshot();
    for _ in 0..n {
        busy.push(snap.gpu_busy_pct);
        std::thread::sleep(Duration::from_secs(1));
        snap = t.snapshot();
    }
    let fx = Fixture { snap, busy: busy.0, uptime_s: Some(start.elapsed().as_secs()) };
    io::stdout().write_all(fx.to_record().as_bytes())
}

type FleetHistMap = std::collections::BTreeMap<String, (Vec<f32>, Vec<f32>)>;

struct Live {
    cfg: NodeConfig,
    start: Instant,
    telemetry: Box<dyn Telemetry>,
    snap: Snapshot,
    busy: BusyHistory,
    services: Services,
    sim_swarm: bool,
    tp: Option<String>,
    glyphs: GlyphSet,
    link: Option<Option<swarmhud_transport::LinkKind>>,
    link_log: Option<String>,
    slot: swarmhud::SlotWatch,
    explicit_node: Option<u8>,
    s10_conf: Option<swarmhud::hud_cfg::LocalNetConf>,
    s10_snap: Option<swarmhud::hud_cfg::LiveNetSnap>,
    live_poll: bool,
    poll_ticks: u64,
    fleet_nodes: std::sync::Arc<std::sync::Mutex<Vec<swarmhud_tui::FleetNodeHud>>>,
    fleet_hist: std::sync::Arc<std::sync::Mutex<FleetHistMap>>,
    fleet_polling: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Live {
    fn view(&self, ui: &UiState, size: (u16, u16)) -> ViewModel {
        let rt = &self.services.runtime;
        let runtime = rt.available().then(|| (rt.stats(), rt.simulated()));
        let (_, full, prefix) = model_labels(model_for(&self.snap).as_ref());
        let swarm = self.sim_swarm.then(|| (SwarmSim::state(&self.cfg, &self.snap, &full, &prefix), true));
        let inp = Inputs {
            cfg: self.cfg, snap: &self.snap, busy: &self.busy.0, uptime_s: Some(self.start.elapsed().as_secs()),
            runtime, swarm, io_desc: io_desc(self.tp.as_deref(), size.0, size.1), glyphs: self.glyphs,
        };
        let mut vm = build_view(&inp, ui);
        if let Some(l) = link_choice_of(self.link, self.link_log.as_deref()) { apply_link(&mut vm, l); }
        swarmhud::apply_slot(&mut vm, self.slot.live());
        vm.s9_net = s9_state();
        if vm.s9_net.is_none() {
            if let Some(snap) = &self.s10_snap {
                swarmhud::hud_cfg::apply_s10_net(&mut vm, snap);
            }
        }
        if let Ok(nodes) = self.fleet_nodes.lock() {
            let mut merged = nodes.clone();
            if let Some(loc) = merged.iter_mut().find(|n| n.is_local) {
                if let Some(g) = self.snap.gpu_busy_pct { loc.gpu_util_pct = Some(g); }
                if let Some(t) = self.snap.gpu_temp_c { loc.gpu_temp_c = Some(t); }
                if let Some(c) = self.snap.gpu_cores { loc.gpu_cores = Some(c); }
                if let Some(ref ch) = self.snap.chip { loc.chip = ch.clone(); }
                if let Some(u) = self.snap.mem_used_bytes { loc.mem_used_mib = Some(u / (1024 * 1024)); }
                if let Some(t) = self.snap.mem_total_bytes { loc.mem_total_mib = Some(t / (1024 * 1024)); }
                if let Some(ref rt) = vm.rt { loc.tok_per_s = Some(rt.tps); }
                loc.gpu_history = self.busy.0.clone();
            }
            vm.fleet_nodes = merged;
        }
        vm
    }
    fn tick(&mut self) {
        self.slot.refresh();
        self.poll_ticks = self.poll_ticks.wrapping_add(1);
        if self.live_poll && self.poll_ticks % 3 == 0 {
            if let Some(cfg) = &self.s10_conf {
                self.s10_snap = Some(swarmhud::hud_cfg::poll_local_s10_status(cfg));
                if self.explicit_node.is_none() {
                    self.cfg.node = swarmhud::hud_cfg::effective_node_index(None, Some(cfg), self.s10_snap.as_ref());
                }
            }
        }
        if self.live_poll && self.poll_ticks % 2 == 0 && self.s10_conf.is_some()
            && !self.fleet_polling.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
                let nodes_arc = self.fleet_nodes.clone();
                let hist_arc = self.fleet_hist.clone();
                let flag = self.fleet_polling.clone();
                std::thread::spawn(move || {
                    let mut fetched = fleet::fetch_fleet_telemetry();
                    if let Ok(mut hm) = hist_arc.lock() {
                        for n in &mut fetched {
                            let entry = hm.entry(n.host.clone()).or_default();
                            if let Some(g) = n.gpu_util_pct {
                                entry.0.push(g);
                                if entry.0.len() > 30 { entry.0.remove(0); }
                            }
                            if let Some(t) = n.tok_per_s {
                                entry.1.push(t);
                                if entry.1.len() > 30 { entry.1.remove(0); }
                            }
                            n.gpu_history = entry.0.clone();
                            n.tps_history = entry.1.clone();
                        }
                    }
                    if let Ok(mut slot) = nodes_arc.lock() {
                        *slot = fetched;
                    }
                    flag.store(false, std::sync::atomic::Ordering::SeqCst);
                });
        }
        self.snap = self.telemetry.snapshot();
        self.busy.push(self.snap.gpu_busy_pct);
        self.services.runtime.tick();
    }
}

fn net_line(vm: &ViewModel) -> String {
    let sim = if vm.sim.swarm { " (SIM)" } else { "" };
    match &vm.link { Some(l) => format!("NET {l} {} LIVE{sim}", vm.ip), None => format!("NET OFFLINE {}{sim}", vm.ip) }
}

fn run(o: Opts, glyphs: GlyphSet, tp: Option<String>) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("swarmhud: the HUD needs an interactive terminal (stdin and stdout must be a TTY); for a snapshot use --dump-text or --dump-json");
        std::process::exit(1);
    }
    // S10: the node runs as this HUD's child while the HUD is open (same launch model as S9: no launchd).
    let _s10_node = fleet::spawn_node();
    let mut theme_id = o.theme.unwrap_or(ThemeId::Huddy);
    let mode = ColorMode::detect(std::env::var("COLORTERM").ok().as_deref(), tp.as_deref(), std::env::var("TERM").ok().as_deref());
    let mut telemetry: Box<dyn Telemetry> = match (&o.fixture, o.telemetry_none) {
        (_, true) => Box::new(NoTelemetry),
        (Some(p), false) => Box::new(RecordedTelemetry(Fixture::parse(&std::fs::read_to_string(p)?, p).snap)),
        (None, false) => Box::new(MacTelemetry::new()),
    };
    let snap = telemetry.snapshot();
    let ctx = model_for(&snap).map(|m| m.ctx_max).unwrap_or(0);
    let home = swarmhud::hud_cfg::user_home();
    if !o.sim && !o.no_sim && o.fixture.is_none() && o.engine.is_none() {
        if let Some(h) = home.as_deref() {
            if swarmhud::init::is_unconfigured(h) {
                let stdin = io::stdin();
                let mut r = stdin.lock();
                let mut w = io::stdout();
                if swarmhud::init::confirm_yn(&mut r, &mut w, "No SwarmHUD config found. Run guided first-run setup?").unwrap_or(false) {
                    let cfg_dir = swarmhud::hud_cfg::config_dir(h);
                    let _ = swarmhud::init::run_wizard(&cfg_dir, Some(h), &mut r, &mut w);
                }
            }
        }
    }
    let mut defaults = home.as_deref().map(swarmhud::hud_cfg::load_defaults).unwrap_or_default();
    let engine_s10_conf = home.as_deref().map(swarmhud::hud_cfg::load_engine_conf).unwrap_or_default();
    let env_eng = EngineConfig::from_vars(|k| std::env::var(k).ok());
    let (resolved_eng, sim_swarm) = if o.fixture.is_some() {
        (o.engine.clone(), !o.no_sim)
    } else {
        swarmhud::hud_cfg::resolve_launch_mode(o.engine.clone(), o.no_sim, o.sim, env_eng, &defaults, &engine_s10_conf)
    };
    let mut engine_note = None;
    let mut engine_just_started = false;
    if let Some(cfg) = &resolved_eng {
        if cfg.kind == EngineKind::Mlx && engine_s10_conf.configured && o.fixture.is_none() {
            match swarmhud::hud_cfg::ensure_local_engine_running_with_status(&engine_s10_conf, defaults.auto_attach, |msg| {
                eprintln!("{msg}");
            }) {
                Ok(started) => { engine_just_started = started; }
                Err(msg) => { engine_note = Some(msg); }
            }
        }
    }
    let mut engine = match &resolved_eng {
        Some(cfg) => match make_engine(cfg, &snap, ctx) {
            Ok(e) => Some(e),
            Err(_) if engine_just_started => {
                std::thread::sleep(Duration::from_millis(250));
                match make_engine(cfg, &snap, ctx) {
                    Ok(e) => Some(e),
                    Err(msg) => { engine_note = Some(msg); None }
                }
            }
            Err(msg) => { engine_note = Some(msg); None }
        },
        None => None,
    };
    let mut active_mode = if resolved_eng.is_some() {
        swarmhud::hud_cfg::LaunchMode::Mlx
    } else {
        swarmhud::hud_cfg::LaunchMode::Sim
    };
    let runtime: Box<dyn ModelRuntime> = match (&engine, &resolved_eng) {
        (Some(e), _) => Box::new(e.clone()),
        (None, Some(_)) => Box::new(NoModel),
        (None, None) if o.no_sim => Box::new(NoModel),
        (None, None) => Box::new(SimRuntime::new(ctx)),
    };
    let s10_conf = if o.fixture.is_none() && !o.sim {
        home.as_deref().and_then(swarmhud::hud_cfg::load_local_net_conf)
    } else {
        None
    };
    let s10_snap = if defaults.live_poll {
        s10_conf.as_ref().map(swarmhud::hud_cfg::poll_local_s10_status)
    } else {
        None
    };
    let local_host: Option<String> = s10_conf.as_ref().map(|c| c.host.clone()).or_else(|| {
        std::process::Command::new("/bin/hostname").arg("-s").output().ok()
            .and_then(|o| if o.status.success() { Some(String::from_utf8_lossy(&o.stdout).trim().to_string()) } else { None })
            .filter(|s| !s.is_empty())
    });
    defaults.chat_route = defaults.chat_route.clone().normalize_for_host(local_host.as_deref());
    let hist_dir: Option<std::path::PathBuf> = if !o.sim && !o.no_sim && o.fixture.is_none() {
        o.config_dir.clone().or_else(|| home.as_deref().map(swarmhud::hud_cfg::config_dir))
    } else {
        None
    };
    let mut chat_history = hist_dir.as_deref().map(swarmhud::hud_cfg::ChatHistory::load_from_dir).unwrap_or_default();
    let mut menu_st = swarmhud::menu::MenuState {
        fleet_targets: s10_conf.as_ref().map(|c| c.all_hosts.clone()).unwrap_or_default(),
        chat_route: defaults.chat_route.clone(),
        chat_ts: defaults.chat_timestamps,
        hud_view: defaults.hud_view.clone(),
        ..Default::default()
    };
    let mut swarm_events = swarmhud::hud_cfg::SwarmEventTracker::default();
    if let Some(ref s0) = s10_snap {
        let _ = swarm_events.update(s0);
    }
    let mut busy = BusyHistory::default();
    busy.push(snap.gpu_busy_pct);
    let node_idx = swarmhud::hud_cfg::effective_node_index(o.node, s10_conf.as_ref(), s10_snap.as_ref());
    let mut live = Live {
        cfg: NodeConfig { node: node_idx, swarm: 1 }, start: Instant::now(), telemetry, snap, busy,
        services: Services::s2(runtime), sim_swarm, tp, glyphs, link: o.link, link_log: o.link_log.clone(),
        slot: swarmhud::SlotWatch::new(swarmhud::slot_state_path(|k| std::env::var(k).ok())),
        explicit_node: o.node,
        s10_conf, s10_snap, live_poll: defaults.live_poll, poll_ticks: 0,
        fleet_nodes: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        fleet_hist: std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
        fleet_polling: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let mut balance_cursor: usize = 0;
    let mut ui = UiState { chat_ts: defaults.chat_timestamps, hud_view: defaults.hud_view.clone(), ..UiState::default() };
    if !sim_swarm && o.fixture.is_none() {
        let role_upper = live.cfg.role().as_str().to_ascii_uppercase();
        let host = live.s10_conf.as_ref().map(|c| c.host.as_str());
        let eng_up = engine.is_some() || swarmhud::hud_cfg::local_port_open(engine_s10_conf.port);
        for cl in swarmhud::hud_cfg::startup_guidance_lines(host, &role_upper, eng_up, engine_s10_conf.port, live.s10_snap.as_ref()) {
            ui.log.push(cl);
        }
    }
    if let Some(n) = engine_note { ui.log.push(ChatLine::new("Swarm> ", Tag::Accent, &n, Tag::Muted)); }
    // Streaming reply from the engine/swarm worker thread.
    struct ReplyBuf {
        text: String,
        finished: bool,
        error: Option<String>,
        prefix_override: Option<String>,
        swarm_event: Option<String>,
    }
    let reply: Arc<Mutex<ReplyBuf>> = Arc::new(Mutex::new(ReplyBuf {
        text: String::new(),
        finished: true,
        error: None,
        prefix_override: None,
        swarm_event: None,
    }));
    let mut reply_line: Option<usize> = None;

    enable_raw_mode()?;
    let mut out = io::stdout();
    let mut term = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let size = term.size().map(|s| (s.width, s.height)).unwrap_or((REF_COLS, REF_ROWS));
    let mut vm = { swarmhud::stamp_chat_lines(&mut ui.log); live.view(&ui, size) };
    execute!(out, EnterAlternateScreen, cursor::Hide, SetTitle(window_title(&vm)))?;
    let restore = || {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, cursor::Show);
    };
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| { let _ = disable_raw_mode(); let _ = execute!(io::stdout(), LeaveAlternateScreen, cursor::Show); prev_hook(info); }));

    let mut theme = Theme::new(theme_id, mode);
    let tick = Duration::from_secs(1);
    let mut next = Instant::now() + tick;
    let mut dirty = true;
    let result = loop {
        if dirty {
            if let Err(e) = term.draw(|f| f.render_widget(NodeScreen { vm: &vm, theme: &theme }, f.area())) { break Err(e); }
            dirty = false;
        }
        let now = Instant::now();
        let wait = next.saturating_duration_since(now);
        let ready = match event::poll(wait) { Ok(r) => r, Err(e) => break Err(e) };
        let size = term.size().map(|s| (s.width, s.height)).unwrap_or((REF_COLS, REF_ROWS));
        if !ready {
            if let Some(idx) = reply_line {
                let mut r = reply.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ev_msg) = r.swarm_event.take() {
                    let pos = idx.min(ui.log.len());
                    ui.log.insert(pos, ChatLine::new("Swarm> ", Tag::Accent, &ev_msg, Tag::Text));
                    reply_line = Some(pos + 1);
                }
                let cur_idx = reply_line.unwrap_or(idx);
                if let Some(l) = ui.log.get_mut(cur_idx) {
                    if let Some(p) = r.prefix_override.take() { l.prefix = p; }
                    l.text = swarmhud::font_safe(&r.error.clone().unwrap_or_else(|| r.text.trim().to_string()));
                }
                if r.finished { reply_line = None; }
            }
            live.tick();
            if let Some(ref sn) = live.s10_snap {
                for ev_msg in swarm_events.update(sn) {
                    ui.log.push(ChatLine::new("Swarm> ", Tag::Accent, &ev_msg, Tag::Text));
                }
            }
            next += tick;
            if next < Instant::now() { next = Instant::now() + tick; }
            let mut v = { swarmhud::stamp_chat_lines(&mut ui.log); live.view(&ui, size) };
            v.menu = menu_st.open.then(|| menu_st.to_modal(active_mode, swarmhud::hud_cfg::local_port_open(engine_s10_conf.port), defaults.auto_attach, defaults.live_poll));
            if v != vm { vm = v; dirty = true; }
            continue;
        }
        let ev = match event::read() { Ok(e) => e, Err(e) => break Err(e) };
        let mut changed = false;
        match ev {
            Event::Resize(..) => { changed = true; }
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                let key = match k.code {
                    KeyCode::F(n) => Key::F(n),
                    KeyCode::Tab => Key::Tab,
                    KeyCode::Esc => Key::Esc,
                    KeyCode::Enter => Key::Enter,
                    KeyCode::Backspace => Key::Backspace,
                    KeyCode::Up if k.modifiers.contains(KeyModifiers::SHIFT) => Key::ShiftUp,
                    KeyCode::Down if k.modifiers.contains(KeyModifiers::SHIFT) => Key::ShiftDown,
                    KeyCode::Up => Key::Up,
                    KeyCode::Down => Key::Down,
                    KeyCode::Left => Key::Left,
                    KeyCode::Right => Key::Right,
                    KeyCode::PageUp => Key::PageUp,
                    KeyCode::PageDown => Key::PageDown,
                    KeyCode::Home => Key::Home,
                    KeyCode::End => Key::End,
                    KeyCode::Char(c) if ctrl => Key::Ctrl(c.to_ascii_lowercase()),
                    KeyCode::Char(c) => Key::Char(c),
                    _ => Key::Other,
                };
                changed = true;
                if menu_st.open {
                    if matches!(map_key(key), Action::Quit) { break Ok(()); }
                    match menu_st.handle_key(key, active_mode) {
                        swarmhud::menu::MenuEvent::Handled | swarmhud::menu::MenuEvent::Close => {}
                        swarmhud::menu::MenuEvent::Execute(act) => {
                            use swarmhud::menu::MenuAction;
                            match act {
                                MenuAction::StartLocalEngine => {
                                    match swarmhud::hud_cfg::ensure_local_engine_running(&engine_s10_conf, true) {
                                        Ok(started) => {
                                            if let Some(mut cfg) = EngineConfig::from_vars(|k| if k == "SWARMHUD_ENGINE" { Some("mlx".into()) } else { None }) {
                                                cfg.url = format!("http://127.0.0.1:{}", engine_s10_conf.port);
                                                if let Ok(e) = make_engine(&cfg, &live.snap, ctx) {
                                                    live.services.runtime = Box::new(e.clone());
                                                    engine = Some(e);
                                                    active_mode = swarmhud::hud_cfg::LaunchMode::Mlx;
                                                }
                                            }
                                            menu_st.status = Some(if started { "Local MLX engine started".into() } else { "Local MLX engine already running".into() });
                                        }
                                        Err(e) => menu_st.status = Some(format!("Start failed: {e}")),
                                    }
                                }
                                MenuAction::StopLocalEngine => {
                                    match swarmhud::hud_cfg::stop_local_engine(engine_s10_conf.port) {
                                        Ok(stopped) => {
                                            engine = None;
                                            if active_mode == swarmhud::hud_cfg::LaunchMode::Mlx { live.services.runtime = Box::new(NoModel); }
                                            menu_st.status = Some(if stopped { "Local MLX engine stopped".into() } else { "Local MLX engine was not running".into() });
                                        }
                                        Err(e) => menu_st.status = Some(format!("Stop failed: {e}")),
                                    }
                                }
                                MenuAction::RestartLocalEngine => {
                                    let _ = swarmhud::hud_cfg::stop_local_engine(engine_s10_conf.port);
                                    match swarmhud::hud_cfg::ensure_local_engine_running(&engine_s10_conf, true) {
                                        Ok(_) => {
                                            if let Some(mut cfg) = EngineConfig::from_vars(|k| if k == "SWARMHUD_ENGINE" { Some("mlx".into()) } else { None }) {
                                                cfg.url = format!("http://127.0.0.1:{}", engine_s10_conf.port);
                                                if let Ok(e) = make_engine(&cfg, &live.snap, ctx) {
                                                    live.services.runtime = Box::new(e.clone());
                                                    engine = Some(e);
                                                    active_mode = swarmhud::hud_cfg::LaunchMode::Mlx;
                                                }
                                            }
                                            menu_st.status = Some("Local MLX engine restarted".into());
                                        }
                                        Err(e) => menu_st.status = Some(format!("Restart failed: {e}")),
                                    }
                                }
                                MenuAction::CycleFleetTarget => menu_st.next_target(),
                                MenuAction::FleetNodeEngine { node, op } => {
                                    match fleet::fleet_node_engine(op, &node) {
                                        Ok(msg) => { menu_st.status = Some(msg); menu_st.fleet_rows = fleet::fleet_status_lines(); }
                                        Err(msg) => menu_st.status = Some(msg),
                                    }
                                }
                                MenuAction::SetFleetRole { node, role } => {
                                    match fleet::fleet_set_role(&node, role) {
                                        Ok(msg) => {
                                            menu_st.status = Some(msg);
                                            if let Some(h) = &home {
                                                live.s10_conf = swarmhud::hud_cfg::load_local_net_conf(h);
                                            }
                                            if let Some(cfg) = &live.s10_conf {
                                                live.s10_snap = Some(swarmhud::hud_cfg::poll_local_s10_status(cfg));
                                                if live.explicit_node.is_none() {
                                                    live.cfg.node = swarmhud::hud_cfg::effective_node_index(None, Some(cfg), live.s10_snap.as_ref());
                                                }
                                            }
                                            menu_st.fleet_rows = fleet::fleet_status_lines();
                                        }
                                        Err(msg) => menu_st.status = Some(msg),
                                    }
                                }
                                MenuAction::SetRemoteAdmin { node, level } => {
                                    match fleet::fleet_set_admin(&node, level) {
                                        Ok(msg) => {

                                            menu_st.status = Some(msg);
                                            if let Some(cfg) = &live.s10_conf {
                                                live.s10_snap = Some(swarmhud::hud_cfg::poll_local_s10_status(cfg));
                                            }
                                            menu_st.fleet_rows = fleet::fleet_status_lines();
                                        }
                                        Err(msg) => menu_st.status = Some(msg),
                                    }
                                }
                                MenuAction::SwitchMode(next) => {
                                    active_mode = next;
                                    defaults.mode = Some(next);
                                    match next {
                                        swarmhud::hud_cfg::LaunchMode::Sim => {
                                            engine = None;
                                            live.services.runtime = Box::new(SimRuntime::new(ctx));
                                            live.sim_swarm = !o.no_sim;
                                            menu_st.status = Some("Switched to Sim mode".into());
                                        }
                                        swarmhud::hud_cfg::LaunchMode::Mlx => {
                                            let _ = swarmhud::hud_cfg::ensure_local_engine_running(&engine_s10_conf, defaults.auto_attach);
                                            if let Some(mut cfg) = EngineConfig::from_vars(|k| if k == "SWARMHUD_ENGINE" { Some("mlx".into()) } else { None }) {
                                                cfg.url = format!("http://127.0.0.1:{}", engine_s10_conf.port);
                                                match make_engine(&cfg, &live.snap, ctx) {
                                                    Ok(e) => { live.services.runtime = Box::new(e.clone()); engine = Some(e); live.sim_swarm = false; menu_st.status = Some("Switched to MLX mode".into()); }
                                                    Err(e) => { live.services.runtime = Box::new(NoModel); engine = None; menu_st.status = Some(format!("MLX mode (engine unreachable: {e})")); }
                                                }
                                            }
                                        }
                                    }
                                }
                                MenuAction::ToggleAutoAttach => {
                                    defaults.auto_attach = !defaults.auto_attach;
                                    menu_st.status = Some(format!("Auto-attach: {}", if defaults.auto_attach { "ON" } else { "OFF" }));
                                }
                                MenuAction::ToggleLivePoll => {
                                    defaults.live_poll = !defaults.live_poll;
                                    live.live_poll = defaults.live_poll;
                                    if !live.live_poll { live.s10_snap = None; }
                                    menu_st.status = Some(format!("Live polling: {}", if defaults.live_poll { "ON" } else { "OFF" }));
                                }
                                MenuAction::ViewRemoteLogs { node } => {
                                    menu_st.detail_title = format!("REMOTE LOGS ({node})");
                                    menu_st.fleet_rows = fleet::fleet_logs_lines(&node);
                                    menu_st.status = Some(format!("Fetched redacted logs from {node}"));
                                }
                                MenuAction::ViewModelFit => {
                                    menu_st.detail_title = "MODEL-FIT ADVISOR (llmfit)".into();
                                    menu_st.fleet_rows = fleet::fleet_fit_lines();
                                    menu_st.status = Some("Loaded fleet model-fit matrix (advisory)".into());
                                }
                                MenuAction::RefreshFleet => {
                                    menu_st.detail_title = "FLEET STATUS INSPECTOR".into();
                                    if let Some(cfg) = &live.s10_conf {
                                        live.s10_snap = Some(swarmhud::hud_cfg::poll_local_s10_status(cfg));
                                    }
                                    menu_st.fleet_rows = fleet::fleet_status_lines();
                                    menu_st.status = Some("Fleet status refreshed".into());
                                }
                                MenuAction::CycleChatTimestamps => {
                                    defaults.chat_timestamps = defaults.chat_timestamps.next();
                                    ui.chat_ts = defaults.chat_timestamps;
                                    menu_st.chat_ts = defaults.chat_timestamps;
                                    if let Some(h) = home.as_deref() {
                                        let _ = swarmhud::hud_cfg::save_defaults(h, &defaults);
                                    }
                                    menu_st.status = Some(format!("Chat timestamps: {} (saved)", defaults.chat_timestamps.label()));
                                }
                                MenuAction::CycleChatRoute => {
                                    let all_hosts: Vec<String> = live.s10_conf.as_ref().map(|c| c.all_hosts.clone()).unwrap_or_default();
                                    defaults.chat_route = defaults.chat_route.next_for_host(&all_hosts, local_host.as_deref());
                                    menu_st.chat_route = defaults.chat_route.clone();
                                    if let Some(h) = home.as_deref() {
                                        let _ = swarmhud::hud_cfg::save_defaults(h, &defaults);
                                    }
                                    menu_st.status = Some(format!("Chat routing: {}", defaults.chat_route.label()));
                                }
                                MenuAction::CycleHudView => {
                                    let remote_peers: Vec<String> = live.s10_conf.as_ref()
                                        .map(|c| c.all_hosts.iter().filter(|h| !swarmhud::hud_cfg::is_self_host(h, local_host.as_deref())).cloned().collect())
                                        .unwrap_or_default();
                                    ui.hud_view = ui.hud_view.next(&remote_peers);
                                    defaults.hud_view = ui.hud_view.clone();
                                    menu_st.hud_view = ui.hud_view.clone();
                                    if let Some(h) = home.as_deref() {
                                        let _ = swarmhud::hud_cfg::save_defaults(h, &defaults);
                                    }
                                    menu_st.status = Some(format!("HUD view: {}", ui.hud_view.label()));
                                }
                                MenuAction::SaveDefaults => {
                                    defaults.mode = Some(active_mode);
                                    if let Some(h) = &home {
                                        match swarmhud::hud_cfg::save_defaults(h, &defaults) {
                                            Ok(p) => menu_st.status = Some(format!("Saved defaults (0600): {}", p.display())),
                                            Err(e) => menu_st.status = Some(format!("Save failed: {e}")),
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                match map_key(key) {
                    Action::Quit => break Ok(()),
                    Action::ScrollPageUp => { ui.chat_scroll = swarmhud::chat_scroll::up(ui.chat_scroll, (size.1 / 3).max(3) as usize); }
                    Action::ScrollPageDown => { ui.chat_scroll = swarmhud::chat_scroll::down(ui.chat_scroll, (size.1 / 3).max(3) as usize); }
                    Action::ScrollLineUp => { ui.chat_scroll = swarmhud::chat_scroll::up(ui.chat_scroll, 1); }
                    Action::ScrollLineDown => { ui.chat_scroll = swarmhud::chat_scroll::down(ui.chat_scroll, 1); }
                    Action::ScrollTop => { ui.chat_scroll = swarmhud::chat_scroll::top(); }
                    Action::ScrollBottom => { ui.chat_scroll = swarmhud::chat_scroll::bottom(); }
                    Action::ShowHud => ui.tab = Tab::Hud,
                    Action::ShowApps => ui.tab = Tab::Apps,
                    Action::ShowApp => ui.tab = Tab::App,
                    Action::ToggleMenu => { menu_st.open = true; menu_st.fleet_rows = fleet::fleet_status_lines(); }
                    Action::Input('m') if ui.focus != Focus::Chat => { menu_st.open = true; menu_st.fleet_rows = fleet::fleet_status_lines(); }
                    Action::HudViewPrev | Action::Input('[') if ui.focus == Focus::App && ui.tab == Tab::Hud => {
                        let remote_peers: Vec<String> = live.s10_conf.as_ref()
                            .map(|c| c.all_hosts.iter().filter(|h| !swarmhud::hud_cfg::is_self_host(h, local_host.as_deref())).cloned().collect())
                            .unwrap_or_default();
                        ui.hud_view = ui.hud_view.prev(&remote_peers);
                        defaults.hud_view = ui.hud_view.clone();
                        menu_st.hud_view = ui.hud_view.clone();
                    }
                    Action::HudViewNext | Action::Input(']') if ui.focus == Focus::App && ui.tab == Tab::Hud => {
                        let remote_peers: Vec<String> = live.s10_conf.as_ref()
                            .map(|c| c.all_hosts.iter().filter(|h| !swarmhud::hud_cfg::is_self_host(h, local_host.as_deref())).cloned().collect())
                            .unwrap_or_default();
                        ui.hud_view = ui.hud_view.next(&remote_peers);
                        defaults.hud_view = ui.hud_view.clone();
                        menu_st.hud_view = ui.hud_view.clone();
                    }
                    Action::ToggleFocus => ui.focus = if ui.focus == Focus::Chat { Focus::App } else { Focus::Chat },
                    Action::FocusChat => ui.focus = Focus::Chat,
                    Action::NextTheme => { theme_id = theme_id.next(); theme = Theme::new(theme_id, mode); }
                    Action::Theme(n) => { theme_id = ThemeId::ALL[n as usize % 3]; theme = Theme::new(theme_id, mode); }
                    a if swarmhud::launches_app(&ui, a) => ui.tab = Tab::App,
                    Action::HistoryPrev if ui.focus == Focus::Chat => {
                        if let Some(prev) = chat_history.up(&ui.input) { ui.input = prev; }
                    }
                    Action::HistoryNext if ui.focus == Focus::Chat => {
                        if let Some(next) = chat_history.down() { ui.input = next; }
                    }
                    Action::Input(c) if ui.focus == Focus::Chat => { ui.input.push(c); chat_history.on_edit(); }
                    Action::Backspace if ui.focus == Focus::Chat => { ui.input.pop(); chat_history.on_edit(); }
                    Action::Submit if ui.focus == Focus::Chat => {
                        let line = std::mem::take(&mut ui.input);
                        ui.chat_scroll = swarmhud::chat_scroll::bottom();
                        if !line.trim().is_empty() {
                            chat_history.push(&line);
                            if let Some(dir) = hist_dir.as_deref() {
                                let _ = chat_history.save_to_dir(dir);
                            }
                        }
                        let busy = reply_line.is_some();
                        let has_peers = live.s10_conf.as_ref().is_some_and(|c| c.peers_total > 0) && fleet::sibling().is_some();
                        let eff_route = defaults.chat_route.clone().normalize_for_host(local_host.as_deref());
                        let can_chat = !busy && match &eff_route {
                            swarmhud::hud_cfg::ChatRoute::LocalOnly => engine.is_some(),
                            swarmhud::hud_cfg::ChatRoute::Auto | swarmhud::hud_cfg::ChatRoute::Balance => engine.is_some() || has_peers,
                            swarmhud::hud_cfg::ChatRoute::Peer(_) => has_peers,
                        };
                        match submit_live(&line, &mut ui, &net_line(&vm), can_chat) {
                            Effect::OpenMenu => { menu_st.open = true; menu_st.fleet_rows = fleet::fleet_status_lines(); }
                            Effect::Timestamps(arg) => {
                                if arg.as_deref().and_then(swarmhud_tui::TsFormat::parse).is_some() {
                                    defaults.chat_timestamps = ui.chat_ts;
                                    menu_st.chat_ts = ui.chat_ts;
                                    if let Some(h) = home.as_deref() {
                                        let _ = swarmhud::hud_cfg::save_defaults(h, &defaults);
                                    }
                                }
                            }
                            Effect::HudView(arg) => {
                                let remote_peers: Vec<String> = live.s10_conf.as_ref()
                                    .map(|c| c.all_hosts.iter().filter(|h| !swarmhud::hud_cfg::is_self_host(h, local_host.as_deref())).cloned().collect())
                                    .unwrap_or_default();
                                if let Some(val) = arg {
                                    ui.hud_view = swarmhud_tui::HudView::parse_for_host(&val, local_host.as_deref());
                                    ui.tab = Tab::Hud;
                                    defaults.hud_view = ui.hud_view.clone();
                                    menu_st.hud_view = ui.hud_view.clone();
                                    if let Some(h) = home.as_deref() {
                                        let _ = swarmhud::hud_cfg::save_defaults(h, &defaults);
                                    }
                                    ui.log.push(ChatLine::new("Swarm> ", Tag::Accent, &format!("HUD view set to {} (saved)", ui.hud_view.label()), Tag::Text));
                                } else {
                                    let avail = if remote_peers.is_empty() { "local, all".into() } else { format!("local, all, {}", remote_peers.join(", ")) };
                                    ui.log.push(ChatLine::new("Swarm> ", Tag::Accent, &format!("HUD view: {} (available: {avail}; use /hud local|all|<host>)", ui.hud_view.label()), Tag::Text));
                                }
                            }
                            Effect::Route(arg) => {
                                if let Some(val) = arg {
                                    let (parsed, was_self) = swarmhud::hud_cfg::ChatRoute::parse_for_host(&val, local_host.as_deref());
                                    defaults.chat_route = parsed;
                                    menu_st.chat_route = defaults.chat_route.clone();
                                    if let Some(h) = home.as_deref() {
                                        let _ = swarmhud::hud_cfg::save_defaults(h, &defaults);
                                    }
                                    let msg = if was_self {
                                        format!("'{val}' is this node; routing set to local MLX (saved)")
                                    } else {
                                        format!("chat route set to {} (saved)", defaults.chat_route.label())
                                    };
                                    ui.log.push(ChatLine::new("Swarm> ", Tag::Accent, &msg, Tag::Text));
                                } else {
                                    ui.log.push(ChatLine::new("Swarm> ", Tag::Accent, &format!("chat route: {} (use /route local|auto|<host>)", defaults.chat_route.label()), Tag::Text));
                                }
                            }
                            Effect::ResetRuntime if engine.is_none() && !o.no_sim => live.services.runtime = Box::new(SimRuntime::new(ctx)),
                            Effect::Chat => {
                                {
                                    let mut g = reply.lock().unwrap_or_else(|e| e.into_inner());
                                    g.text.clear();
                                    g.finished = false;
                                    g.error = None;
                                    g.prefix_override = None;
                                    g.swarm_event = None;
                                }
                                let route_now = defaults.chat_route.clone().normalize_for_host(local_host.as_deref());
                                let enable_thinking = ui.effort != "OFF";
                                let init_prefix = match &route_now {
                                    swarmhud::hud_cfg::ChatRoute::Peer(h) => format!("MLX (via {h})> "),
                                    _ => engine.as_ref().map(|e| format!("{}> ", e.kind().label())).unwrap_or_else(|| "Swarm> ".into()),
                                };
                                ui.log.push(ChatLine::new(&init_prefix, Tag::Accent, "...", Tag::Text));
                                reply_line = Some(ui.log.len() - 1);
                                let cur_nodes = live.fleet_nodes.lock().map(|g| g.clone()).unwrap_or_default();
                                let me_name = local_host.clone().unwrap_or_else(|| "local".into());
                                let mut route_cands: Vec<swarmhud::hud_cfg::RouteCandidate> = Vec::new();
                                if engine.is_some() {
                                    let mem_p = match (live.snap.mem_used_bytes, live.snap.mem_total_bytes) {
                                        (Some(u), Some(t)) if t > 0 => (u as f32 / t as f32) * 100.0,
                                        _ => 0.0,
                                    };
                                    route_cands.push(swarmhud::hud_cfg::RouteCandidate {
                                        host: me_name.clone(), is_local: true, engine_running: true, verified: true,
                                        link: "LOCAL".into(), active_requests: 0,
                                        gpu_util_pct: live.snap.gpu_busy_pct.unwrap_or(0.0), mem_pressure_pct: mem_p,
                                    });
                                }
                                for n in &cur_nodes {
                                    if n.is_local || !n.online { continue; }
                                    let mem_p = match (n.mem_used_mib, n.mem_total_mib) {
                                        (Some(u), Some(t)) if t > 0 => (u as f32 / t as f32) * 100.0,
                                        _ => 0.0,
                                    };
                                    route_cands.push(swarmhud::hud_cfg::RouteCandidate {
                                        host: n.host.clone(), is_local: false, engine_running: n.engine == "running",
                                        verified: n.verified, link: n.link.clone(), active_requests: n.active_requests,
                                        gpu_util_pct: n.gpu_util_pct.unwrap_or(0.0), mem_pressure_pct: mem_p,
                                    });
                                }
                                let cur_balance = balance_cursor;
                                if matches!(route_now, swarmhud::hud_cfg::ChatRoute::Balance) {
                                    balance_cursor = balance_cursor.wrapping_add(1);
                                }
                                let (r, prompt, eng_opt, allow_failover) = (reply.clone(), line.trim().to_string(), engine.clone(), has_peers);
                                std::thread::spawn(move || {
                                    let short_model = |m: &str| -> String { fleet::short_model_label(m) };
                                    match route_now {
                                        swarmhud::hud_cfg::ChatRoute::Peer(host) => {
                                            let res = fleet::route_chat_via_s10(&prompt, Some(&host), enable_thinking);
                                            let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                            match res {
                                                Ok(pr) => {
                                                    g.prefix_override = Some(format!("{} (via {})> ", short_model(&pr.model), pr.peer));
                                                    g.text = pr.reply;
                                                }
                                                Err(err) => { g.error = Some(format!("swarm route error: {err}")); }
                                            }
                                            g.finished = true;
                                        }
                                        swarmhud::hud_cfg::ChatRoute::LocalOnly => {
                                            if let Some(e) = eng_opt {
                                                let res = e.chat(&prompt, 512, &mut |t| r.lock().unwrap_or_else(|e| e.into_inner()).text.push_str(t));
                                                let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                                g.finished = true;
                                                if let Err(err) = res { g.error = Some(format!("engine error: {err}")); }
                                            } else {
                                                let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                                g.error = Some("local MLX engine is not running".into());
                                                g.finished = true;
                                            }
                                        }
                                        swarmhud::hud_cfg::ChatRoute::Balance => {
                                            let order = swarmhud::hud_cfg::select_balance_order(&route_cands, cur_balance);
                                            let mut last_err = String::from("no healthy node available");
                                            for target in order {
                                                if target == me_name {
                                                    if let Some(ref e) = eng_opt {
                                                        match e.chat(&prompt, 512, &mut |t| r.lock().unwrap_or_else(|e| e.into_inner()).text.push_str(t)) {
                                                            Ok(_) => { r.lock().unwrap_or_else(|e| e.into_inner()).finished = true; return; }
                                                            Err(err) => { last_err = err.to_string(); continue; }
                                                        }
                                                    }
                                                } else if allow_failover {
                                                    match fleet::route_chat_via_s10(&prompt, Some(&target), enable_thinking) {
                                                        Ok(pr) => {
                                                            let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                                            g.prefix_override = Some(format!("{} (via {})> ", short_model(&pr.model), pr.peer));
                                                            g.swarm_event = Some(format!("balanced to {} via {} (HMAC-SHA256)", pr.peer, pr.link));
                                                            g.text = pr.reply;
                                                            g.finished = true;
                                                            return;
                                                        }
                                                        Err(pe) => { last_err = pe; }
                                                    }
                                                }
                                            }
                                            if allow_failover {
                                                if let Ok(pr) = fleet::route_chat_via_s10(&prompt, None, enable_thinking) {
                                                    let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                                    g.prefix_override = Some(format!("{} (via {})> ", short_model(&pr.model), pr.peer));
                                                    g.swarm_event = Some(format!("balanced to {} via {} (HMAC-SHA256)", pr.peer, pr.link));
                                                    g.text = pr.reply;
                                                    g.finished = true;
                                                    return;
                                                }
                                            }
                                            let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                            g.error = Some(format!("balance routing failed: {last_err}"));
                                            g.finished = true;
                                        }
                                        swarmhud::hud_cfg::ChatRoute::Auto => {
                                            let order = swarmhud::hud_cfg::select_auto_order(&route_cands);
                                            let mut last_err = String::from("local MLX engine unavailable");
                                            for target in order {
                                                if target == me_name {
                                                    if let Some(ref e) = eng_opt {
                                                        match e.chat(&prompt, 512, &mut |t| r.lock().unwrap_or_else(|e| e.into_inner()).text.push_str(t)) {
                                                            Ok(_) => { r.lock().unwrap_or_else(|e| e.into_inner()).finished = true; return; }
                                                            Err(err) => { last_err = err.to_string(); continue; }
                                                        }
                                                    }
                                                } else if allow_failover {
                                                    match fleet::route_chat_via_s10(&prompt, Some(&target), enable_thinking) {
                                                        Ok(pr) => {
                                                            let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                                            g.prefix_override = Some(format!("{} (via {})> ", short_model(&pr.model), pr.peer));
                                                            g.swarm_event = Some(format!("auto least-loaded -> {} via {} (HMAC-SHA256)", pr.peer, pr.link));
                                                            g.text = pr.reply;
                                                            g.finished = true;
                                                            return;
                                                        }
                                                        Err(pe) => { last_err = pe; }
                                                    }
                                                }
                                            }
                                            if allow_failover {
                                                match fleet::route_chat_via_s10(&prompt, None, enable_thinking) {
                                                    Ok(pr) => {
                                                        let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                                        g.prefix_override = Some(format!("{} (via {})> ", short_model(&pr.model), pr.peer));
                                                        g.swarm_event = Some(format!("local MLX unavailable; routed to {} via {} (HMAC-SHA256)", pr.peer, pr.link));
                                                        g.text = pr.reply;
                                                        g.finished = true;
                                                        return;
                                                    }
                                                    Err(pe) => {
                                                        let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                                        g.error = Some(format!("local MLX unavailable ({last_err}); peer failover failed: {pe}"));
                                                        g.finished = true;
                                                        return;
                                                    }
                                                }
                                            }
                                            let mut g = r.lock().unwrap_or_else(|e| e.into_inner());
                                            g.error = Some(format!("engine error: {last_err}"));
                                            g.finished = true;
                                        }
                                    }
                                });
                            },
                            _ => {}
                        }
                    }
                    Action::Redraw => { if let Err(e) = term.clear() { break Err(e); } }
                    _ => changed = false,
                }
                }
            }
            _ => {}
        }
        if changed {
            vm = { swarmhud::stamp_chat_lines(&mut ui.log); live.view(&ui, size) };
            vm.menu = menu_st.open.then(|| menu_st.to_modal(active_mode, swarmhud::hud_cfg::local_port_open(engine_s10_conf.port), defaults.auto_attach, defaults.live_poll));
            dirty = true;
        }
    };
    restore();
    result
}
