//! SwarmHUD app wiring: builds the TUI ViewModel from its sources.
//!
//! Sources (S2):
//! - telemetry: live from this Mac ([swarmhud_telemetry::MacTelemetry]) or a recording of it
//! - model runtime: [swarmhud_runtime::SimRuntime], a labelled SIMULATION until mlx-lm is wired
//! - swarm (link, CRC, health, transcript): [sim::SwarmSim], a labelled SIMULATION until networking
//! - node identity (node number, role, swarm IP, port): configuration
//! - uptime: this process; terminal size: the terminal
//!
//! No number shown on screen is hard-coded in the render path (tests/sources.rs enforces it).
#![forbid(unsafe_code)]

pub mod hud_cfg;
pub mod init;
pub mod menu;
pub mod sim;

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use swarmhud_proto::{swarm_ip, Role};
use swarmhud_runtime::{default_model, ram_tier, ModelSpec, RuntimeStats};
use swarmhud_telemetry::Snapshot;
use swarmhud_tui::{ChatLine, Focus, GlyphSet, NodeScreen, RtView, SimFlags, Tab, Tag, Theme, ViewModel};

pub use sim::{SwarmSim, SwarmState};

/// Reference terminal grid: Ghostty window of about 1024x672 pt with an 8x16 cell
/// (PxPlus IBM VGA 8x16 at 1x) = 128 columns; 672 pt minus the ~28 pt title bar and
/// ~2x8 pt padding leaves 628 pt = 39 rows, rounded to 40 with zero padding. See docs/S1_REPORT.md.
pub const REF_COLS: u16 = 128;
/// Reference rows.
pub const REF_ROWS: u16 = 40;
/// TEMP bar full scale, C (a scale label; Apple does not publish a GPU Tj max).
pub const TEMP_SCALE_MAX_C: f32 = 95.0;
/// COMPUTE UTIL plot axis top, %.
pub const BUSY_AXIS_MAX: f32 = 100.0;

/// Round a plot maximum up to 1, 2, 2.5, 4 or 5 x 10^k (so the mid label is a round number).
pub fn axis_max(v: f32) -> f32 {
    if v.is_nan() || v <= 0.0 || v.is_infinite() { return 1.0; }
    let e = 10f32.powf(v.log10().floor());
    [1.0, 2.0, 2.5, 4.0, 5.0, 10.0].iter().map(|m| m * e).find(|m| *m >= v).unwrap_or(10.0 * e)
}

/// GPU busy history length (one sample per telemetry tick).
pub const BUSY_HISTORY_LEN: usize = 64;

/// Node identity (configuration).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeConfig {
    /// Node number 1..=3.
    pub node: u8,
    /// Swarm number.
    pub swarm: u8,
}
impl Default for NodeConfig {
    fn default() -> Self { NodeConfig { node: 1, swarm: 1 } }
}
impl NodeConfig {
    /// Role for this node number.
    pub fn role(&self) -> Role { Role::from_index(self.node).unwrap_or(Role::Local) }
}

/// The node's pluggable services. In S2 transport, signing and the slot are still inert stubs.
pub struct Services {
    /// Link layer.
    pub transport: Box<dyn swarmhud_transport::Transport>,
    /// Message signing.
    pub signer: Box<dyn swarmhud_signing::Signer>,
    /// Local model runtime (S2: the labelled simulation, or none).
    pub runtime: Box<dyn swarmhud_runtime::ModelRuntime>,
    /// Hot-swap repair slot.
    pub slot: Box<dyn swarmhud_repair::Slot>,
}

impl Services {
    /// S2 wiring: stubs plus the given runtime.
    pub fn s2(runtime: Box<dyn swarmhud_runtime::ModelRuntime>) -> Self {
        Services {
            transport: Box::new(swarmhud_transport::NullTransport),
            signer: Box::new(swarmhud_signing::UnimplementedSigner),
            runtime,
            slot: Box::new(swarmhud_repair::UnimplementedSlot),
        }
    }
}

/// Terminal name for the I/O line.
pub fn terminal_name(term_program: Option<&str>) -> &'static str {
    match term_program { Some("ghostty") => "Ghostty", Some("Apple_Terminal") => "Terminal.app", _ => "TTY" }
}

/// I/O line text from the terminal and its size.
pub fn io_desc(term_program: Option<&str>, cols: u16, rows: u16) -> String {
    format!("{} {cols}x{rows} + TTY", terminal_name(term_program))
}

/// Glyph set: --glyphs flag, then SWARMHUD_GLYPHS, then Terminal.app auto-detect (basic), else full.
pub fn glyph_mode(flag: Option<&str>, env: Option<&str>, term_program: Option<&str>) -> GlyphSet {
    flag.and_then(GlyphSet::parse)
        .or_else(|| env.and_then(GlyphSet::parse))
        .unwrap_or(if term_program == Some("Apple_Terminal") { GlyphSet::Basic } else { GlyphSet::Full })
}

/// Model choice from the live memory size.
pub fn model_for(snap: &Snapshot) -> Option<ModelSpec> { snap.mem_total_bytes.map(ram_tier).and_then(default_model) }

/// GPU busy ring buffer (live samples, oldest first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BusyHistory(pub Vec<f32>);
impl BusyHistory {
    /// Add a sample; unavailable samples are skipped, never stored as 0.
    pub fn push(&mut self, v: Option<f32>) {
        if let Some(v) = v {
            self.0.push(v.clamp(0.0, 100.0));
            if self.0.len() > BUSY_HISTORY_LEN { self.0.remove(0); }
        }
    }
}

/// A recorded telemetry fixture: one snapshot, the busy history and process uptime at record time.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    /// Snapshot (Origin::Recorded).
    pub snap: Snapshot,
    /// Busy history.
    pub busy: Vec<f32>,
    /// Process uptime at record time.
    pub uptime_s: Option<u64>,
}

impl Fixture {
    /// Parse; '#' lines are comments.
    pub fn parse(text: &str, label: &str) -> Fixture {
        let mut busy = Vec::new();
        let mut uptime_s = None;
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            match line.split_once('=') {
                Some(("busy_history", v)) => busy = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
                Some(("uptime_s", v)) => uptime_s = v.trim().parse().ok(),
                _ => {}
            }
        }
        Fixture { snap: Snapshot::from_record(text, label), busy, uptime_s }
    }
    /// Serialise.
    pub fn to_record(&self) -> String {
        let b: Vec<String> = self.busy.iter().map(|v| format!("{v:.1}")).collect();
        format!("{}busy_history={}\nuptime_s={}\n", self.snap.to_record(), b.join(","), self.uptime_s.map(|u| u.to_string()).unwrap_or_default())
    }
}

/// UI state the user changes (kept across rebuilds).
#[derive(Clone, Debug, PartialEq)]
pub struct UiState {
    /// Active tab.
    pub tab: Tab,
    /// Focus.
    pub focus: Focus,
    /// Input line.
    pub input: String,
    /// Reasoning effort.
    pub effort: &'static str,
    /// Agent tools.
    pub tools: bool,
    /// Lines added by commands.
    pub log: Vec<ChatLine>,
    /// The source transcript was cleared (/clear, /reset).
    pub cleared: bool,
    /// Pass 20: chat timestamp format shown in the chat pane.
    pub chat_ts: swarmhud_tui::TsFormat,
    /// Pass 20: chat scroll offset in wrapped rows above the live bottom (0 = bottom-follow).
    pub chat_scroll: usize,
    /// Pass 21: active F1:HUD view mode (default Local keeps every golden byte-exact).
    pub hud_view: swarmhud_tui::HudView,
}
impl Default for UiState {
    fn default() -> Self { UiState { tab: Tab::Hud, focus: Focus::Chat, input: String::new(), effort: "OFF", tools: false, log: Vec::new(), cleared: false, chat_ts: swarmhud_tui::TsFormat::Off, chat_scroll: 0, hud_view: swarmhud_tui::HudView::Local } }
}

/// Pass 20: stamp chat log lines that have no creation time yet with the current local hour:minute.
/// Called once per frame before building the view; already-stamped lines keep their original time (never recomputed).
pub fn stamp_chat_lines(log: &mut [ChatLine]) {
    let mut now: Option<(u8, u8)> = None;
    for l in log.iter_mut() {
        if l.hm.is_none() {
            l.hm = Some(*now.get_or_insert_with(swarmhud_telemetry::local_hm));
        }
    }
}

/// Pass 20: chat transcript scroll state helper (offset in wrapped rows above the live bottom).
pub mod chat_scroll {
    /// Scroll up by n rows (PageUp etc.).
    pub fn up(off: usize, n: usize) -> usize { off.saturating_add(n.max(1)) }
    /// Scroll down by n rows (PageDown etc.); 0 = live bottom.
    pub fn down(off: usize, n: usize) -> usize { off.saturating_sub(n.max(1)) }
    /// Jump to the oldest rows.
    pub fn top() -> usize { usize::MAX / 2 }
    /// Snap back to the live bottom (End, or submitting a new prompt).
    pub fn bottom() -> usize { 0 }
}

/// Reasoning effort levels (/effort cycles).
pub const EFFORTS: [&str; 4] = ["OFF", "LOW", "MED", "HIGH"];

/// /help text. Theme keys are documented here, not on the footer (Brainstorm decision 6).
pub const HELP: [&str; 7] = [
    "Commands: /help /menu /settings /route /timestamps /clear /reset /effort /tools /apps /net",
    "Keys: TAB/Ctrl+W focus  F1 HUD  F2 Apps  F3 sysmon  F4 Menu  m Menu (outside Chat)",
    "Controls: ESC Chat/Close  Ctrl+L Redraw  Ctrl+C Quit  (Menu: Engine/Fleet/Logs/Fit/Defaults)",
    "Themes: Ctrl+T (next theme) F5 (HUDdy) F6 (Matrix) F7 (Fault)",
    "CLI: swarmhud init | swarmhud --help | swarmhud --sim | swarmhud fleet --help (status|fit|logs|start|stop|restart)",
    "SIM tags mark simulated values; all other values are read live from this Mac.",
    "Timestamps: /timestamps [off|hhmm|24h|12h]  Scroll chat: PageUp/PageDown, Shift+Up/Down, Home/End",
];

/// What a submitted line asks the app to do besides changing [UiState].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Nothing more.
    None,
    /// Reset the runtime session.
    ResetRuntime,
    /// Send the line to the live engine (only from [submit_live] with a live engine).
    Chat,
    /// Open the btop-style Settings & Control modal (/menu or /settings).
    OpenMenu,
    /// Query or update chat routing policy (`/route [local|auto|<host>]`).
    Route(Option<String>),
    /// Query or set chat timestamps (/timestamps [off|hhmm|24h|12h]); the argument as typed, if any.
    Timestamps(Option<String>),
    /// Pass 21: query or set F1:HUD view (/hud local, all, or host).
    HudView(Option<String>),
}

/// Handle a submitted input line (pure). The net argument is the current NET line text for /net.
pub fn submit(line: &str, ui: &mut UiState, net: &str) -> Effect { submit_live(line, ui, net, false) }

/// Characters beyond printable ASCII that the default font (PxPlus IBM VGA 8x16) draws: the CP437 upper half plus
/// common typographic punctuation (tests/glyphs.rs checks every one against the font's cmap).
pub const FONT_SAFE_EXTRA: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■—–‘’“”…•¦";

/// Model text made safe for the font: printable ASCII, newlines and [FONT_SAFE_EXTRA] pass; tabs become spaces;
/// anything else (emoji, CJK, control characters) becomes '?', so the TUI never emits a glyph the font lacks.
pub fn font_safe(s: &str) -> String {
    s.chars().map(|c| match c {
        ' '..='~' | '\n' => c,
        '\t' => ' ',
        c if FONT_SAFE_EXTRA.contains(c) => c,
        _ => '?',
    }).collect()
}

/// F2 APPS with the app list focused: "1" (the only installed app) or Enter opens it in F3 (as the F2 hint says).
pub fn launches_app(ui: &UiState, a: swarmhud_tui::Action) -> bool {
    ui.tab == Tab::Apps && ui.focus == Focus::App && matches!(a, swarmhud_tui::Action::Input('1') | swarmhud_tui::Action::Submit)
}

/// As [submit]; with a live engine a chat line returns [Effect::Chat] so the app sends it.
pub fn submit_live(line: &str, ui: &mut UiState, net: &str, engine_live: bool) -> Effect {
    let line = line.trim();
    let sys = |t: &str| ChatLine::new("Swarm> ", Tag::Accent, t, Tag::Text);
    if line.is_empty() { return Effect::None; }
    if !line.starts_with('/') {
        ui.log.push(ChatLine::new("You> ", Tag::Amber, line, Tag::Text));
        if engine_live { return Effect::Chat; }
        ui.log.push(ChatLine::new("Swarm> ", Tag::Accent, "chat needs a local engine: start swarmhud with --engine mlx or --engine llamacpp", Tag::Muted));
        return Effect::None;
    }
    let cmd = line.split_whitespace().next().unwrap_or("");
    match cmd {
        "/help" => { for h in HELP { ui.log.push(sys(h)); } Effect::None }
        "/clear" => { ui.log.clear(); ui.cleared = true; Effect::None }
        "/reset" => { ui.log.clear(); ui.cleared = true; ui.log.push(sys("session reset")); Effect::ResetRuntime }
        "/menu" | "/settings" => Effect::OpenMenu,
        "/timestamps" => {
            let arg = line.split_whitespace().nth(1).map(|s| s.to_ascii_lowercase());
            match arg {
                None => ui.log.push(sys(&format!("chat timestamps: {} (use /timestamps off|hhmm|24h|12h)", ui.chat_ts.label()))),
                Some(ref a) => match swarmhud_tui::TsFormat::parse(a) {
                    Some(f) => {
                        ui.chat_ts = f;
                        ui.log.push(sys(&format!("chat timestamps: {} (saved)", f.label())));
                    }
                    None => ui.log.push(ChatLine::new("Swarm> ", Tag::Red, &format!("Unknown timestamp format: {a} (use off|hhmm|24h|12h)"), Tag::Red)),
                },
            }
            Effect::Timestamps(arg.clone())
        }
        "/route" => {
            let arg = line.split_whitespace().nth(1).map(str::to_string);
            Effect::Route(arg)
        }
        "/hud" => {
            let arg = line.split_whitespace().nth(1).map(str::to_string);
            Effect::HudView(arg)
        }
        "/effort" => {
            let i = EFFORTS.iter().position(|e| *e == ui.effort).unwrap_or(0);
            ui.effort = EFFORTS[(i + 1) % EFFORTS.len()];
            ui.log.push(sys(&format!("effort {}", ui.effort)));
            Effect::None
        }
        "/tools" => { ui.tools = !ui.tools; ui.log.push(sys(if ui.tools { "tools ON" } else { "tools OFF" })); Effect::None }
        "/apps" => { ui.tab = Tab::Apps; Effect::None }
        "/net" => { ui.log.push(sys(net)); Effect::None }
        other => { ui.log.push(ChatLine::new("Swarm> ", Tag::Red, &format!("Unknown command: {other} (try /help)"), Tag::Red)); Effect::None }
    }
}

/// Everything a ViewModel is built from.
pub struct Inputs<'a> {
    /// Node identity.
    pub cfg: NodeConfig,
    /// Telemetry snapshot.
    pub snap: &'a Snapshot,
    /// GPU busy history.
    pub busy: &'a [f32],
    /// Process uptime.
    pub uptime_s: Option<u64>,
    /// Runtime stats and whether they are simulated; None = no runtime source.
    pub runtime: Option<(RuntimeStats, bool)>,
    /// Swarm state and whether it is simulated; None = no swarm source.
    pub swarm: Option<(SwarmState, bool)>,
    /// I/O line.
    pub io_desc: String,
    /// Glyph set.
    pub glyphs: GlyphSet,
}

/// Model labels: (short, full, chat prefix).
pub fn model_labels(spec: Option<&ModelSpec>) -> (String, String, String) {
    match spec {
        Some(m) => (m.short.into(), m.id.rsplit('/').next().unwrap_or(m.id).into(), format!("{}> ", m.short.split('-').next().unwrap_or("Model"))),
        None => ("no model".into(), "no model".into(), "Model> ".into()),
    }
}

/// Build the ViewModel.
pub fn build_view(inp: &Inputs, ui: &UiState) -> ViewModel {
    let snap = inp.snap;
    let spec = model_for(snap);
    let (model_short, model_full, model_prefix) = model_labels(spec.as_ref());
    let mib = |b: u64| b >> 20;
    let rt = inp.runtime.as_ref().map(|(s, _)| RtView {
        tps: s.tps, peak_tps: s.peak_tps, tps_history: s.tps_history.clone(),
        tps_axis_max: axis_max(s.tps_history.iter().cloned().fold(s.peak_tps, f32::max)), ctx_pos: s.ctx_pos,
        gen_tokens: s.gen_tokens, turns: s.turns, mem_split_mib: (mib(s.weights_bytes), mib(s.kv_bytes), mib(s.act_bytes)), inferring: s.inferring,
        engine: s.engine.map(str::to_string),
    });
    // Model facts: the live engine's model as read from its files (S3-KV-LABEL), the labelled simulation's
    // spec values, or nothing ("--") when there is no runtime.
    let sim_rt = inp.runtime.as_ref().is_some_and(|r| r.1);
    let info = inp.runtime.as_ref().filter(|r| !r.1).and_then(|r| r.0.model.as_ref());
    let engine = inp.runtime.as_ref().filter(|r| !r.1).and_then(|r| r.0.engine);
    let ctx_max = inp.runtime.as_ref().map(|r| r.0.ctx_max).filter(|c| *c > 0);
    let native_ctx = if sim_rt { ctx_max } else { info.and_then(|i| i.native_ctx) };
    let kv_desc = match (sim_rt, engine, info) {
        (true, _, _) => Some(swarmhud_runtime::model_info::KV_ROW_SIM.to_string()),
        (false, Some(e), Some(i)) => Some(i.kv_row(e)),
        (false, Some(e), None) => Some(format!("-- ({e})")),
        (false, None, _) => None,
    };
    let kv_type = info.map(|i| i.kv_type.clone());
    // S3-POLISH-5: the chat title names the live engine's model, the SIM spec model, or "--" with no engine.
    let model_full = match (&inp.runtime, info) {
        (None, _) => "--".to_string(),
        (Some(_), Some(i)) => i.name.clone(),
        (Some(_), None) => model_full,
    };
    // S3-POLISH-5 follow-up (8:11 PM ET): the top bar's model tag is "--" too when there is no engine; views with a
    // runtime (live engine or the labelled SIM) keep the spec's short name.
    let model_short = if inp.runtime.is_none() { "--".to_string() } else { model_short };
    let swarm = inp.swarm.as_ref();
    let mut chat = if ui.cleared { Vec::new() } else { swarm.map(|(s, _)| s.transcript.clone()).unwrap_or_default() };
    chat.extend(ui.log.iter().cloned());
    let arch = snap.arch.clone();
    ViewModel {
        s9_net: None,
        s10_net: None,
        menu: None,
        node: inp.cfg.node,
        role: inp.cfg.role().as_str().to_ascii_uppercase(),
        swarm: inp.cfg.swarm,
        ip: swarm_ip(inp.cfg.node),
        port: swarmhud_proto::HTTP_PORT,
        model_short,
        model_full,
        model_prefix,
        ctx_max,
        native_ctx,
        kv_desc,
        kv_type,
        chip: snap.chip.clone().unwrap_or_else(|| "unknown chip".into()),
        gpu_cores: snap.gpu_cores,
        arch: arch.clone().unwrap_or_else(|| "--".into()),
        gpu_temp_c: snap.gpu_temp_c,
        gpu_temp_idle: matches!((snap.gpu_temp_c, snap.gpu_busy_pct), (Some(t), Some(b)) if t == 30.0 && b < 3.0),
        temp_max_c: TEMP_SCALE_MAX_C,
        thermal: snap.thermal.map(|t| (t.short().to_string(), t.long().to_string())),
        // CORE follows the live sample: shown only when this snapshot has a reading AND the plot holds live
        // samples; otherwise "--" (never a stale or one-off value over an empty plot).
        gpu_busy_pct: snap.gpu_busy_pct.filter(|_| !inp.busy.is_empty()),
        busy_history: inp.busy.to_vec(),
        busy_axis_max: BUSY_AXIS_MAX,
        mem_total_mib: snap.mem_total_bytes.map(mib),
        mem_used_mib: snap.mem_used_bytes.map(mib),
        page_kib: snap.page_size.map(|b| b / 1024),
        rt,
        host_desc: format!("{} macOS {} (userland)", arch.as_deref().unwrap_or("--"), snap.os_version.as_deref().unwrap_or("--")),
        io_desc: inp.io_desc.clone(),
        uptime_s: inp.uptime_s,
        link: swarm.and_then(|(s, _)| s.link.map(|l| l.label().to_string())),
        crc: swarm.and_then(|(s, _)| s.crc),
        health: swarm.and_then(|(s, _)| s.health.map(|h| h.as_str().to_string())),
        effort: ui.effort.into(),
        tools: ui.tools,
        app_name: "sysmon".into(),
        app_count: 1,
        app_active: false,
        app_slot: None,
        chat,
        chat_ts: ui.chat_ts,
        chat_scroll: ui.chat_scroll,
        input: ui.input.clone(),
        tab: ui.tab,
        focus: ui.focus,
        sim: SimFlags { runtime: inp.runtime.as_ref().is_some_and(|r| r.1), swarm: swarm.is_some_and(|s| s.1) },
        glyphs: inp.glyphs,
        hud_view: ui.hud_view.clone(),
        fleet_nodes: Vec::new(),
    }
}

/// S5: show the active link on the HUD NET line with the existing tokens: "TB" / "ETH" / "WIFI" ... LIVE, or
/// OFFLINE ... DOWN when no link is up (None). Offline, no peer can confirm the swarm CRC or health, so those show
/// the existing unknown tokens ("CRC -------- --", exactly as the locked --no-sim OFFLINE row). Nothing else changes.
pub fn apply_link(vm: &mut ViewModel, link: Option<swarmhud_transport::LinkKind>) {
    vm.link = link.map(|l| l.label().to_string());
    if link.is_none() {
        vm.crc = None;
        vm.health = None;
    }
}

/// Parse a link name: "tb", "eth", "wifi" (Some(link)) or "offline" (None). Case-insensitive.
pub fn parse_link(s: &str) -> Option<Option<swarmhud_transport::LinkKind>> {
    use swarmhud_transport::LinkKind;
    match s.to_ascii_lowercase().as_str() {
        "tb" => Some(Some(LinkKind::Thunderbolt)),
        "eth" => Some(Some(LinkKind::Ethernet)),
        "wifi" => Some(Some(LinkKind::WiFi)),
        "offline" => Some(None),
        _ => None,
    }
}

/// The latest active link in a node's link log (lines "`<ms>` HUD TB|ETH|WIFI|OFFLINE"), if any.
pub fn link_from_log(text: &str) -> Option<Option<swarmhud_transport::LinkKind>> {
    text.lines().rev().find_map(|l| l.split_once(" HUD ").and_then(|(_, v)| parse_link(v.trim())))
}

/// The golden-render ViewModel: recorded BotMachine telemetry (rendered like live, no SIM tag on
/// telemetry), the labelled runtime and swarm simulations at tick 0, Ghostty at the reference size.
pub fn golden_view(fx: &Fixture, glyphs: GlyphSet) -> ViewModel { golden_view_sized(fx, glyphs, REF_COLS, REF_ROWS) }

/// Golden view for a given terminal size (only the I/O line depends on it).
pub fn golden_view_sized(fx: &Fixture, glyphs: GlyphSet, cols: u16, rows: u16) -> ViewModel {
    let cfg = NodeConfig::default();
    let spec = model_for(&fx.snap);
    let (_, model_full, prefix) = model_labels(spec.as_ref());
    let ctx = spec.as_ref().map(|m| m.ctx_max).unwrap_or(0);
    use swarmhud_runtime::ModelRuntime;
    let rt = swarmhud_runtime::SimRuntime::new(ctx).stats();
    let swarm = SwarmSim::state(&cfg, &fx.snap, &model_full, &prefix);
    let inp = Inputs {
        cfg, snap: &fx.snap, busy: &fx.busy, uptime_s: fx.uptime_s, runtime: Some((rt, true)), swarm: Some((swarm, true)),
        io_desc: io_desc(Some("ghostty"), cols, rows), glyphs,
    };
    build_view(&inp, &UiState::default())
}

/// Path of the recorded BotMachine fixture in the source tree.
pub fn golden_fixture_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/fixtures/botmachine_telemetry.txt")
}

/// Render the screen into an off-screen buffer.
pub fn render_buffer(vm: &ViewModel, theme: &Theme, cols: u16, rows: u16) -> Buffer {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).expect("test backend");
    term.draw(|f| f.render_widget(NodeScreen { vm, theme }, f.area())).expect("draw");
    term.backend().buffer().clone()
}

/// Plain-text snapshot: one line per row.
pub fn buffer_text(buf: &Buffer) -> String {
    let a = buf.area;
    let mut s = String::new();
    for y in 0..a.height {
        for x in 0..a.width { s.push_str(buf[(x, y)].symbol()); }
        s.push('\n');
    }
    s
}

fn color_hex(c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("{r:02x}{g:02x}{b:02x}"),
        Color::Indexed(i) => format!("i{i}"),
        Color::Reset => "reset".into(),
        other => format!("{other:?}"),
    }
}

/// Style snapshot: a legend of distinct (fg, bg, bold) styles and one letter per cell.
pub fn buffer_styles(buf: &Buffer) -> String {
    const KEYS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let a = buf.area;
    let mut legend: Vec<String> = Vec::new();
    let mut grid = String::new();
    for y in 0..a.height {
        for x in 0..a.width {
            let c = &buf[(x, y)];
            let key = format!("fg={} bg={}{}", color_hex(c.fg), color_hex(c.bg), if c.modifier.contains(Modifier::BOLD) { " bold" } else { "" });
            let idx = legend.iter().position(|k| *k == key).unwrap_or_else(|| { legend.push(key); legend.len() - 1 });
            grid.push(KEYS.chars().nth(idx).unwrap_or('?'));
        }
        grid.push('\n');
    }
    let mut out = String::new();
    for (i, k) in legend.iter().enumerate() { out.push_str(&format!("{} {}\n", KEYS.chars().nth(i).unwrap_or('?'), k)); }
    out.push_str("--\n");
    out.push_str(&grid);
    out
}

/// JSON cell dump for the PNG renderer (tools/render_png.py).
pub fn buffer_json(buf: &Buffer, theme: &Theme) -> String {
    let a = buf.area;
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut rows = Vec::with_capacity(a.height as usize);
    for y in 0..a.height {
        let mut cells = Vec::with_capacity(a.width as usize);
        for x in 0..a.width {
            let c = &buf[(x, y)];
            cells.push(format!("[\"{}\",\"{}\",\"{}\",{}]", esc(c.symbol()), color_hex(c.fg), color_hex(c.bg), u8::from(c.modifier.contains(Modifier::BOLD))));
        }
        rows.push(format!("[{}]", cells.join(",")));
    }
    format!("{{\"theme\":\"{}\",\"cols\":{},\"rows\":{},\"canvas\":\"{}\",\"cells\":[\n{}\n]}}\n",
        theme.id.name(), a.width, a.height, theme.id.tokens().canvas.to_hex().trim_start_matches('#'), rows.join(",\n"))
}

/// S8d: the repair-slot state file name inside the slot directory.
pub const SLOT_STATE_FILE: &str = "repair-slot.state";

/// S8d: where the HUD reads the S6/S7 repair slot: $SWARMHUD_SLOT_DIR/repair-slot.state, else
/// ~/Library/Application Support/SwarmHUD/repair-slot.state; None (no slot, inactive) when neither is set.
pub fn slot_state_path(get: impl Fn(&str) -> Option<String>) -> Option<std::path::PathBuf> {
    let dir = match get("SWARMHUD_SLOT_DIR").filter(|d| !d.is_empty()) {
        Some(d) => std::path::PathBuf::from(d),
        None => std::path::PathBuf::from(get("HOME").filter(|h| !h.is_empty())?)
            .join("Library")
            .join("Application Support")
            .join("SwarmHUD"),
    };
    Some(dir.join(SLOT_STATE_FILE))
}

/// S8d: read the live S6/S7 repair slot state from disk (None when inactive, missing, unreadable, corrupt, or failed self-test).
pub fn read_slot(path: &std::path::Path) -> Option<swarmhud_tui::LiveSlot> {
    let live = swarmhud_repair::read_live(path, None).ok()??;
    let bank = match live.bank {
        swarmhud_repair::Bank::A => 'A',
        swarmhud_repair::Bank::B => 'B',
    };
    Some(swarmhud_tui::LiveSlot {
        bank,
        generation: live.generation,
        crc32: live.crc32,
        forward_pass: live.report.forward_pass,
        reverse_pass: live.report.reverse_pass,
    })
}

/// S8d: apply a live slot to [ViewModel] (None leaves inactive wording untouched).
pub fn apply_slot(vm: &mut ViewModel, slot: Option<swarmhud_tui::LiveSlot>) {
    vm.app_slot = slot;
    vm.app_active = slot.is_some();
}

/// S8d: mtime/size-guarded watcher for the repair-slot state file so the 1 Hz tick only re-reads on change.
pub struct SlotWatch {
    path: Option<std::path::PathBuf>,
    stamp: Option<(std::time::SystemTime, u64)>,
    live: Option<swarmhud_tui::LiveSlot>,
    reads: u64,
}

impl SlotWatch {
    /// Create a new watcher and perform the initial read (if path is Some).
    pub fn new(path: Option<std::path::PathBuf>) -> Self {
        let mut w = Self { path, stamp: None, live: None, reads: 0 };
        if w.path.is_some() {
            w.stamp = w.stat();
            w.live = w.path.as_deref().and_then(read_slot);
            w.reads = 1;
        }
        w
    }

    fn stat(&self) -> Option<(std::time::SystemTime, u64)> {
        let m = std::fs::metadata(self.path.as_deref()?).ok()?;
        Some((m.modified().ok()?, m.len()))
    }

    /// Re-stat on tick; only re-reads the file when mtime or length changed.
    pub fn refresh(&mut self) {
        let Some(p) = self.path.as_deref() else { return };
        let cur = self.stat();
        if cur != self.stamp {
            self.stamp = cur;
            self.live = read_slot(p);
            self.reads += 1;
        }
    }

    /// Currently cached live slot state.
    pub fn live(&self) -> Option<swarmhud_tui::LiveSlot> {
        self.live
    }

    /// Number of full reads performed so far.
    pub fn reads(&self) -> u64 {
        self.reads
    }
}

/// S9: parse a `--s9-net` CLI value (local | hold:doctor | hold:witness | hold:doctor+witness | hold:both).
pub fn parse_s9_net(s: &str) -> Option<swarmhud_tui::S9Net> {
    let t = s.trim().to_ascii_lowercase();
    if t == "local" {
        return Some(swarmhud_tui::S9Net::Local);
    }
    let rest = t.strip_prefix("hold:")?;
    let label = match rest {
        "doctor" => "DOCTOR",
        "witness" => "WITNESS",
        "doctor+witness" | "witness+doctor" | "doctor,witness" | "witness,doctor" | "both" | "doctor or witness" => "DOCTOR OR WITNESS",
        _ => return None,
    };
    Some(swarmhud_tui::S9Net::Hold(label.into()))
}

/// S9: derive the NET-line override from a `/swarm/status` JSON body (None keeps the normal NET line).
pub fn s9_net_from_status(body: &str) -> Option<swarmhud_tui::S9Net> {
    if body.contains("\"mode\": \"local\"") || body.contains("\"mode\":\"local\"") {
        return Some(swarmhud_tui::S9Net::Local);
    }
    if !(body.contains("\"self_heal\": \"held\"") || body.contains("\"self_heal\":\"held\"")) {
        return None;
    }
    let pat = "\"missing_roles\"";
    let i = body.find(pat)? + pat.len();
    let rest = body[i..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('[')?;
    let end = rest.find(']')?;
    let inner = &rest[..end];
    let doc = inner.contains("Doctor") || inner.contains("doctor");
    let wit = inner.contains("Witness") || inner.contains("witness");
    match (doc, wit) {
        (true, true) => Some(swarmhud_tui::S9Net::Hold("DOCTOR OR WITNESS".into())),
        (true, false) => Some(swarmhud_tui::S9Net::Hold("DOCTOR".into())),
        (false, true) => Some(swarmhud_tui::S9Net::Hold("WITNESS".into())),
        (false, false) => None,
    }
}
