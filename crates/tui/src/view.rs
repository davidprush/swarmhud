//! The data a Node screen shows. Plain values; the renderer formats them.

/// Right-pane tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// F1: GPU HUD.
    Hud,
    /// F2: apps list.
    Apps,
    /// F3: the open app (sysmon).
    App,
}

/// Keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// Chat input.
    Chat,
    /// Right pane.
    App,
}

/// Chat colour tags (llm.asm os/theme.inc CTAG_*).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    /// Body text.
    Text,
    /// Swarm / node / user speaker.
    You,
    /// Model speaker.
    Ai,
    /// Amber.
    Amber,
    /// Teal (HMAC receipts).
    Teal,
    /// Muted.
    Muted,
    /// Lime (test passes).
    Lime,
    /// Red (faults).
    Red,
    /// Accent (cyan).
    Accent,
    /// Strongest text (model reply body).
    Ink,
}

/// One chat line: optional coloured prefix ("Swarm> ", "Qwen3.5> ") and text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatLine {
    /// Speaker prefix, may be empty.
    pub prefix: String,
    /// Prefix colour.
    pub prefix_tag: Tag,
    /// Text.
    pub text: String,
    /// Text colour.
    pub text_tag: Tag,
    /// Local creation time (hour, minute) captured when the line was created (Pass 20 chat timestamps).
    pub hm: Option<(u8, u8)>,
}

/// Pass 20: optional chat timestamp format (default Off keeps every golden render byte-exact).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TsFormat {
    /// No timestamps.
    #[default]
    Off,
    /// Compact 24-hour without colon, e.g. 1732.
    Hhmm,
    /// 24-hour with colon, e.g. 17:32.
    H24,
    /// Compact 12-hour with am/pm, e.g. 5:32p.
    H12,
}

impl TsFormat {
    /// Config / command label.
    pub fn label(self) -> &'static str {
        match self { Self::Off => "off", Self::Hhmm => "hhmm", Self::H24 => "24h", Self::H12 => "12h" }
    }
    /// Parse a config / command label.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "hhmm" => Some(Self::Hhmm),
            "24h" | "24" => Some(Self::H24),
            "12h" | "12" => Some(Self::H12),
            _ => None,
        }
    }
    /// Next format in the F4 cycle: off -> hhmm -> 24h -> 12h -> off.
    pub fn next(self) -> Self {
        match self { Self::Off => Self::Hhmm, Self::Hhmm => Self::H24, Self::H24 => Self::H12, Self::H12 => Self::Off }
    }
    /// Render a stored (hour, minute) in this format; empty when Off.
    pub fn format(self, (h, m): (u8, u8)) -> String {
        let h = h % 24;
        let m = m % 60;
        match self {
            Self::Off => String::new(),
            Self::Hhmm => format!("{h:02}{m:02}"),
            Self::H24 => format!("{h:02}:{m:02}"),
            Self::H12 => {
                let h12 = match h % 12 { 0 => 12, x => x };
                format!("{h12}:{m:02}{}", if h < 12 { "a" } else { "p" })
            }
        }
    }
}

impl ChatLine {
    /// Line with a prefix.
    pub fn new(prefix: &str, prefix_tag: Tag, text: &str, text_tag: Tag) -> Self {
        ChatLine { prefix: prefix.into(), prefix_tag, text: text.into(), text_tag, hm: None }
    }
    /// Line without a prefix.
    pub fn plain(text: &str, tag: Tag) -> Self { Self::new("", tag, text, tag) }
}

/// Chart glyph set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GlyphSet {
    /// Eighth blocks (▁▂▃▄▅▆▇█). Default; Ghostty draws block elements itself.
    #[default]
    Full,
    /// Only glyphs PxPlus IBM VGA 8x16 has (CP437): charts use " ", "▄", "█".
    Basic,
}

impl GlyphSet {
    /// Parse "full" / "basic".
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() { "full" => Some(GlyphSet::Full), "basic" => Some(GlyphSet::Basic), _ => None }
    }
    /// Name.
    pub fn name(self) -> &'static str { match self { GlyphSet::Full => "full", GlyphSet::Basic => "basic" } }
}

/// Which parts of the screen come from a simulation source (shown with SIM labels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimFlags {
    /// Model runtime values (INFERENCE card, memory split, GR line, t/s, CTX) are simulated.
    pub runtime: bool,
    /// Swarm values (NET line link/CRC/health, chat transcript) are simulated.
    pub swarm: bool,
}

/// Model-runtime values. None in [ViewModel::rt] means no runtime source: shown as "--".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RtView {
    /// Decode speed, tok/s.
    pub tps: f32,
    /// Peak decode speed.
    pub peak_tps: f32,
    /// Decode speed history, oldest first.
    pub tps_history: Vec<f32>,
    /// Top of the history plot axis, tok/s (rounded up from the data).
    pub tps_axis_max: f32,
    /// Context position, tokens.
    pub ctx_pos: u32,
    /// Tokens generated.
    pub gen_tokens: u64,
    /// Chat turns.
    pub turns: u32,
    /// Weights, KV and other (activations + runtime) in MiB, for the stacked bar.
    pub mem_split_mib: (u64, u64, u64),
    /// A generation is running.
    pub inferring: bool,
    /// Live engine label shown instead of SIM (S3); None for the simulation.
    pub engine: Option<String>,
}

/// S8d: the live sandboxed repair slot as the HUD shows it (read by the app from the S6/S7 slot state).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveSlot {
    /// Active bank letter (A or B).
    pub bank: char,
    /// Activation counter.
    pub generation: u64,
    /// CRC32 of the active bank module.
    pub crc32: u32,
    /// Self-test passes walking 0..=2500.
    pub forward_pass: u32,
    /// Self-test passes walking 2500..=0.
    pub reverse_pass: u32,
}

/// Everything the Node screen draws. Every dynamic value is an Option (None = "--") or comes from
/// a source named in [SimFlags]; the renderer itself holds no numbers (S2 rule, see tests).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewModel {
    /// Node number (1..=3), configuration.
    pub node: u8,
    /// Role, upper case ("DOCTOR"), configuration.
    pub role: String,
    /// Swarm number, configuration.
    pub swarm: u8,
    /// Swarm IP of this node, configuration.
    pub ip: String,
    /// HTTP port, configuration.
    pub port: u16,
    /// Model short name ("Qwen3.5-4B"), or "no model".
    pub model_short: String,
    /// Model name for the chat header.
    pub model_full: String,
    /// Chat speaker prefix for the model ("Qwen3.5> ").
    pub model_prefix: String,
    /// Model context limit, tokens (model spec).
    pub ctx_max: Option<u32>,
    /// Model's native (trained) context length, tokens: read from the loaded model's files (live), or the
    /// simulation's spec value (SIM).
    pub native_ctx: Option<u32>,
    /// RING-0 RUNTIME KV row: "32L (8 KV) BF16 (MLX)" from the loaded model and the live engine (S3-KV-LABEL),
    /// "-- (SIM)" for the simulation, "-- (MLX)" when the engine is live but its model files could not be read.
    pub kv_desc: Option<String>,
    /// KV cache type in use ("BF16", "Q4_0") for the INFERENCE card; None = "--".
    pub kv_type: Option<String>,
    /// Chip name ("Apple M1"), or "unknown chip".
    pub chip: String,
    /// GPU core count.
    pub gpu_cores: Option<u32>,
    /// CPU architecture, or "--".
    pub arch: String,
    /// GPU temperature, C.
    pub gpu_temp_c: Option<f32>,
    /// GPU temperature is the sensor floor (exactly 30.00 C) while the GPU is idle (busy < 3 %):
    /// shown with a dim "idle" tag after the reading.
    pub gpu_temp_idle: bool,
    /// Temperature scale maximum for the TEMP bar (a scale label, not a reading).
    pub temp_max_c: f32,
    /// Thermal state short ("NOM") and long ("nominal").
    pub thermal: Option<(String, String)>,
    /// GPU busy %.
    pub gpu_busy_pct: Option<f32>,
    /// GPU busy history (0..=100), oldest first, one sample per telemetry tick.
    pub busy_history: Vec<f32>,
    /// Top of the COMPUTE UTIL plot axis, % (axis label, configuration).
    pub busy_axis_max: f32,
    /// Unified memory total, MiB.
    pub mem_total_mib: Option<u64>,
    /// Unified memory used, MiB.
    pub mem_used_mib: Option<u64>,
    /// VM page size, KiB.
    pub page_kib: Option<u64>,
    /// Model runtime values.
    pub rt: Option<RtView>,
    /// Host description.
    pub host_desc: String,
    /// I/O description (terminal name and size).
    pub io_desc: String,
    /// Uptime, seconds.
    pub uptime_s: Option<u64>,
    /// Active link label ("TB", "ETH", "WIFI") or None when offline.
    pub link: Option<String>,
    /// Slot CRC32.
    pub crc: Option<u32>,
    /// Health state text ("HEALTHY").
    pub health: Option<String>,
    /// S9-NET-LINE (approved by David 2026-12-17 07:49 ET; locked in golden/s9_locked): replaces the RING-0 NET line only when
    /// the S9 cluster reports Local or a missing role. None (default) renders today's exact NET line.
    pub s9_net: Option<S9Net>,
    /// S10 live network status (real IP/link/peers/HMAC) when provisioned and live; None preserves exact S2/S9 goldens.
    pub s10_net: Option<S10Net>,
    /// Optional btop-style Settings & Control modal overlay; None leaves the main HUD 100% byte-identical.
    pub menu: Option<MenuModal>,
    /// Reasoning effort ("OFF", "LOW", ...).
    pub effort: String,
    /// Agent tools on.
    pub tools: bool,
    /// Open app name for F3.
    pub app_name: String,
    /// Number of installed apps (F2 title range).
    pub app_count: usize,
    /// The sandboxed app slot is running the app (S6). False shows a muted "OFF".
    pub app_active: bool,
    /// S8d: the live repair slot read by the app; F2/F3 show the live wording only when app_active and Some.
    pub app_slot: Option<LiveSlot>,
    /// Chat transcript.
    pub chat: Vec<ChatLine>,
    /// Pass 20 chat timestamp format (Off = unchanged rendering).
    pub chat_ts: TsFormat,
    /// Pass 20 chat scroll offset in wrapped rows above the live bottom (0 = bottom-follow, unchanged rendering).
    pub chat_scroll: usize,
    /// Current input line.
    pub input: String,
    /// Active tab.
    pub tab: Tab,
    /// Focus.
    pub focus: Focus,
    /// Simulated parts.
    pub sim: SimFlags,
    /// Chart glyph set.
    pub glyphs: GlyphSet,
    /// Pass 21: active F1:HUD view mode (Local keeps goldens byte-exact).
    pub hud_view: HudView,
    /// Pass 21: live fleet node snapshots for ALL and single-host multi-view HUD.
    pub fleet_nodes: Vec<FleetNodeHud>,
}

impl ViewModel {
    /// A generation is running (from the runtime source).
    pub fn inferring(&self) -> bool { self.rt.as_ref().is_some_and(|r| r.inferring) }
}

/// S9 cluster state the HUD shows on the RING-0 NET line (proposal; see golden/png/s9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum S9Net {
    /// Single Mac: "NET: LOCAL  SELF-HEAL UNAVAILABLE".
    Local,
    /// Owner held safe: `NET: LINK IP HOLD: NO ROLES` (roles "DOCTOR", "WITNESS" or "DOCTOR OR WITNESS"; S9 wording approved by David 2026-12-17 07:49 ET).
    Hold(String),
}

/// S10 Pass 16 live network status shown on the RING-0 RUNTIME NET row when provisioned and live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S10Net {
    /// ONLINE, DEGRADED, or OFFLINE.
    pub state: String,
    /// Real active node IP (e.g. 192.0.2.10 or 198.51.100.3).
    pub ip: String,
    /// Active link label (TB, ETH, WIFI, or LOCAL).
    pub link: String,
    /// Number of remote peers currently alive.
    pub peers_alive: usize,
    /// Total enrolled remote peers.
    pub peers_total: usize,
    /// True when status is HMAC-SHA256 signed/verified.
    pub verified: bool,
}

/// One selectable row in the Settings & Control modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow {
    /// Left label.
    pub label: String,
    /// Right status/value string.
    pub value: String,
}

/// btop-style Settings & Control modal overlay rendered on top of the HUD when open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuModal {
    /// Modal header title.
    pub title: String,
    /// Actionable menu rows.
    pub items: Vec<MenuRow>,
    /// Index of currently highlighted row.
    pub selected: usize,
    /// Title for the lower detail pane (Fleet Status Inspector, Remote Logs, or Model-Fit Advisor).
    pub detail_title: String,
    /// Compact detail lines shown in the lower pane.
    pub fleet_rows: Vec<String>,
    /// When Some, an inline "Proceed? [y/n]" confirmation is active for this summary.
    pub confirm: Option<String>,
    /// Optional status feedback line from the last action.
    pub status: Option<String>,
}


/// Pass 21: active right-hand F1:HUD view mode (default Local keeps every golden byte-exact).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HudView {
    /// Local node nvtop HUD (Option C default; 100% byte-identical to Pass 20 goldens).
    #[default]
    Local,
    /// Fleet Overview: TB4/mesh Dataflow Topology + synchronized all-node critical graphs.
    All,
    /// Single-node Option C nvtop drill-down for a specific peer hostname.
    Peer(String),
}

impl HudView {
    /// Config / slash command label.
    pub fn label(&self) -> String {
        match self {
            HudView::Local => "local".into(),
            HudView::All => "all".into(),
            HudView::Peer(h) => h.clone(),
        }
    }

    /// Config file value (local, all, or host name).
    pub fn as_conf(&self) -> String {
        self.label()
    }

    /// Parse from config or /hud argument (normalizing self-host to Local).
    pub fn parse_for_host(s: &str, local_host: Option<&str>) -> Self {
        let t = s.trim().to_ascii_lowercase();
        let t = t.strip_prefix("peer:").unwrap_or(&t);
        match t {
            "" | "local" | "self" => HudView::Local,
            "all" | "fleet" | "overview" => HudView::All,
            other => {
                if local_host.is_some_and(|lh| lh.trim().eq_ignore_ascii_case(other)) {
                    HudView::Local
                } else {
                    HudView::Peer(other.to_string())
                }
            }
        }
    }

    /// Cycle forward: Local -> All -> Peer(0) -> Peer(1) -> ... -> Local.
    pub fn next(&self, remote_peers: &[String]) -> Self {
        match self {
            HudView::Local => HudView::All,
            HudView::All => remote_peers.first().cloned().map(HudView::Peer).unwrap_or(HudView::Local),
            HudView::Peer(cur) => {
                if let Some(pos) = remote_peers.iter().position(|p| p.eq_ignore_ascii_case(cur)) {
                    if let Some(nxt) = remote_peers.get(pos + 1) {
                        return HudView::Peer(nxt.clone());
                    }
                }
                HudView::Local
            }
        }
    }

    /// Cycle backward: Local -> Peer(last) -> ... -> All -> Local.
    pub fn prev(&self, remote_peers: &[String]) -> Self {
        match self {
            HudView::Local => remote_peers.last().cloned().map(HudView::Peer).unwrap_or(HudView::All),
            HudView::All => HudView::Local,
            HudView::Peer(cur) => {
                if let Some(pos) = remote_peers.iter().position(|p| p.eq_ignore_ascii_case(cur)) {
                    if pos > 0 {
                        return HudView::Peer(remote_peers[pos - 1].clone());
                    }
                }
                HudView::All
            }
        }
    }
}

/// Active routed chat inference flow shown in Multi-View GPU HUD (Pass 21).
#[derive(Clone, Debug, PartialEq)]
pub struct HudFlow {
    /// Requesting node hostname.
    pub from: String,
    /// Serving node hostname.
    pub to: String,
    /// Link label (TB, ETH, WIFI, LOCAL).
    pub link: String,
    /// Measured or recent tok/s.
    pub tok_per_s: f32,
}

/// Live signed telemetry snapshot + rolling history for one fleet node in the Multi-View GPU HUD (Pass 21).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FleetNodeHud {
    /// Normalized node hostname.
    pub host: String,
    /// True when this row represents the local Mac.
    pub is_local: bool,
    /// Node roles string (e.g. "Doctor,Owner" or "Witness").
    pub roles: String,
    /// Apple Silicon chip name (dynamically detected).
    pub chip: String,
    /// Engine state ("running", "stopped", "draining", "offline").
    pub engine: String,
    /// Active link label ("TB", "ETH", "WIFI", "LOCAL", "OFFLINE").
    pub link: String,
    /// True when reachable.
    pub online: bool,
    /// True when /swarm/status HMAC-SHA256 verified.
    pub verified: bool,
    /// GPU compute utilization percentage (0..=100).
    pub gpu_util_pct: Option<f32>,
    /// GPU temperature in degrees Celsius.
    pub gpu_temp_c: Option<f32>,
    /// GPU core count.
    pub gpu_cores: Option<u32>,
    /// Unified memory used in MiB.
    pub mem_used_mib: Option<u64>,
    /// Unified memory total in MiB.
    pub mem_total_mib: Option<u64>,
    /// Rolling/recent MLX inference tok/s.
    pub tok_per_s: Option<f32>,
    /// Current in-flight routed /v1/chat requests.
    pub active_requests: u32,
    /// Active or recently completed routed chat flow.
    pub active_flow: Option<HudFlow>,
    /// Rolling GPU utilization history (0..=100), oldest first.
    pub gpu_history: Vec<f32>,
    /// Rolling tok/s history, oldest first.
    pub tps_history: Vec<f32>,
}
