//! S10 Pass 16 HUD configuration, default operational launch, local engine attach/start,
//! and loopback S10 status polling. Uses only stdlib + swarmhud-runtime (zero S10 crate deps).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use swarmhud_runtime::engines::EngineConfig;
use swarmhud_tui::S10Net;

/// Saved or active engine mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    /// Local MLX engine (operational default when engine-s10.conf is present).
    Mlx,
    /// Simulated runtime.
    Sim,
}

impl LaunchMode {
    /// Display label.
    pub fn label(self) -> &'static str {
        match self {
            LaunchMode::Mlx => "MLX",
            LaunchMode::Sim => "Sim",
        }
    }
    /// Parse from config value.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mlx" => Some(LaunchMode::Mlx),
            "sim" => Some(LaunchMode::Sim),
            _ => None,
        }
    }
}

/// Chat inference routing policy (persisted in hud-defaults.conf as chat_route=...).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ChatRoute {
    /// Smart least-loaded routing across local + healthy peers (lowest active_requests, GPU %, mem pressure; slight local idle tie-breaker + failover).
    #[default]
    Auto,
    /// Round-robin / balanced distribution across healthy nodes (preferring TB > ETH > WIFI + failover).
    Balance,
    /// Local MLX engine only (never route cross-node).
    LocalOnly,
    /// Explicitly route chat inference to a specific enrolled peer host.
    Peer(String),
}

impl ChatRoute {
    /// Parse from config or /route argument.
    pub fn parse(s: &str) -> Self {
        let t = s.trim();
        let low = t.to_ascii_lowercase();
        match low.as_str() {
            "" | "auto" | "local-first" | "least-loaded" => ChatRoute::Auto,
            "balance" | "balanced" | "rr" | "round-robin" => ChatRoute::Balance,
            "local" | "local-only" => ChatRoute::LocalOnly,
            other => {
                let host = other.strip_prefix("peer:").unwrap_or(other).trim();
                if host.is_empty() { ChatRoute::Auto } else { ChatRoute::Peer(host.to_string()) }
            }
        }
    }

    /// Config file value (auto, balance, local, or peer:host).
    pub fn as_conf(&self) -> String {
        match self {
            ChatRoute::Auto => "auto".into(),
            ChatRoute::Balance => "balance".into(),
            ChatRoute::LocalOnly => "local".into(),
            ChatRoute::Peer(h) => h.clone(),
        }
    }

    /// Human-readable label for F4 menu and /route output.
    pub fn label(&self) -> String {
        match self {
            ChatRoute::Auto => "auto (least-loaded)".into(),
            ChatRoute::Balance => "balance (round-robin)".into(),
            ChatRoute::LocalOnly => "local (local-only)".into(),
            ChatRoute::Peer(h) => format!("peer:{h}"),
        }
    }

    /// Cycle auto -> balance -> local -> peer0 -> peer1 -> ... -> auto.
    pub fn next(&self, remote_peers: &[String]) -> Self {
        match self {
            ChatRoute::Auto => ChatRoute::Balance,
            ChatRoute::Balance => ChatRoute::LocalOnly,
            ChatRoute::LocalOnly => {
                if let Some(first) = remote_peers.first() {
                    ChatRoute::Peer(first.clone())
                } else {
                    ChatRoute::Auto
                }
            }
            ChatRoute::Peer(cur) => {
                if let Some(pos) = remote_peers.iter().position(|p| p == cur) {
                    if let Some(nxt) = remote_peers.get(pos + 1) {
                        return ChatRoute::Peer(nxt.clone());
                    }
                }
                ChatRoute::Auto
            }
        }
    }

    /// Parse from config or `/route` argument, resolving self-host to [ChatRoute::LocalOnly].
    /// Returns `(route, was_self)`.
    pub fn parse_for_host(s: &str, local_host: Option<&str>) -> (Self, bool) {
        let parsed = Self::parse(s);
        if let ChatRoute::Peer(ref h) = parsed {
            if is_self_host(h, local_host) {
                return (ChatRoute::LocalOnly, true);
            }
        }
        (parsed, false)
    }

    /// Normalize an existing route so a persisted `peer:<self>` resolves to [ChatRoute::LocalOnly].
    pub fn normalize_for_host(self, local_host: Option<&str>) -> Self {
        match self {
            ChatRoute::Peer(ref h) if is_self_host(h, local_host) => ChatRoute::LocalOnly,
            other => other,
        }
    }

    /// Cycle `auto -> local -> remote_peer0 -> ... -> auto`, always excluding `local_host`.
    pub fn next_for_host(&self, all_hosts: &[String], local_host: Option<&str>) -> Self {
        let mut remote: Vec<String> = Vec::new();
        for h in all_hosts {
            if is_self_host(h, local_host) { continue; }
            let norm = normalize_host_id(h);
            if !norm.is_empty() && !remote.iter().any(|r| normalize_host_id(r) == norm) {
                remote.push(h.clone());
            }
        }
        let cur = self.clone().normalize_for_host(local_host);
        cur.next(&remote)
    }
}

/// Normalize a node hostname for case-insensitive comparison (trims and strips trailing `.local`).
pub fn normalize_host_id(s: &str) -> String {
    let low = s.trim().trim_end_matches('.').to_ascii_lowercase();
    low.strip_suffix(".local").unwrap_or(&low).to_string()
}

/// True if `candidate` refers to `local_host` (case-insensitive, ignoring `.local` suffix).
pub fn is_self_host(candidate: &str, local_host: Option<&str>) -> bool {
    let c = normalize_host_id(candidate);
    if c.is_empty() { return false; }
    if matches!(c.as_str(), "localhost" | "127.0.0.1" | "::1") { return true; }
    let Some(me) = local_host else { return false };
    let m = normalize_host_id(me);
    !m.is_empty() && c == m
}

/// Persisted HUD defaults (~/.config/swarmhud/hud-defaults.conf, mode 0600).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudDefaults {
    /// Preferred engine mode (None = auto-detect from engine-s10.conf).
    pub mode: Option<LaunchMode>,
    /// Auto-attach / auto-start local MLX engine on bare swarmhud launch.
    pub auto_attach: bool,
    /// Poll local S10 node status for live IP / peer state.
    pub live_poll: bool,
    /// Chat routing policy (auto = local-first, local = local-only, or explicit peer host).
    pub chat_route: ChatRoute,
    /// Pass 20: chat timestamp format (chat_timestamps=off|hhmm|24h|12h), default off.
    pub chat_timestamps: swarmhud_tui::TsFormat,
    /// Pass 21: active F1:HUD view (hud_view=local, all, or host), default local.
    pub hud_view: swarmhud_tui::HudView,
}

impl Default for HudDefaults {
    fn default() -> Self {
        Self {
            mode: None,
            auto_attach: true,
            live_poll: true,
            chat_route: ChatRoute::Auto,
            chat_timestamps: swarmhud_tui::TsFormat::Off,
            hud_view: swarmhud_tui::HudView::Local,
        }
    }
}

/// Candidate node for Pass 21 smart least-loaded (auto) and balanced (balance) chat routing.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteCandidate {
    /// Normalized node hostname.
    pub host: String,
    /// True when this candidate is the local Mac.
    pub is_local: bool,
    /// True when the node's MLX engine is running.
    pub engine_running: bool,
    /// True when local or HMAC-SHA256 verified.
    pub verified: bool,
    /// Active link label (LOCAL, TB, ETH, WIFI).
    pub link: String,
    /// Current in-flight routed /v1/chat requests.
    pub active_requests: u32,
    /// GPU compute utilization percentage (0..=100).
    pub gpu_util_pct: f32,
    /// Unified memory pressure percentage (0..=100).
    pub mem_pressure_pct: f32,
}

fn link_rank(link: &str, is_local: bool) -> u8 {
    if is_local { return 0; }
    match link.to_ascii_uppercase().as_str() {
        "TB" => 1,
        "ETH" => 2,
        "WIFI" => 3,
        _ => 4,
    }
}

/// Pass 21: order healthy candidates for smart least-loaded (auto) routing with failover.
/// Prefers lowest active_requests, then lowest gpu_util_pct and mem_pressure_pct, with a slight
/// local tie-breaker when idle so single idle prompts stay ultra-fast.
pub fn select_auto_order(candidates: &[RouteCandidate]) -> Vec<String> {
    let mut scored: Vec<(f32, u8, String)> = candidates
        .iter()
        .filter(|c| c.engine_running && c.verified)
        .map(|c| {
            let link_pen = match link_rank(&c.link, c.is_local) {
                0 => 0.0,
                1 => 1.0,
                2 => 3.0,
                3 => 6.0,
                _ => 8.0,
            };
            let idle_local_bonus = if c.is_local && c.active_requests == 0 && c.gpu_util_pct < 25.0 {
                -12.0
            } else {
                0.0
            };
            let score = (c.active_requests as f32) * 100.0
                + c.gpu_util_pct.clamp(0.0, 100.0)
                + c.mem_pressure_pct.clamp(0.0, 100.0) * 0.25
                + link_pen
                + idle_local_bonus;
            (score, link_rank(&c.link, c.is_local), c.host.clone())
        })
        .collect();
    scored.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    scored.into_iter().map(|(_, _, h)| h).collect()
}

/// Pass 21: order healthy candidates for balanced (round-robin / LRU) routing with failover.
/// Prefers TB > ETH > WIFI among peers, rotates by rr_cursor so consecutive prompts distribute across healthy nodes.
pub fn select_balance_order(candidates: &[RouteCandidate], rr_cursor: usize) -> Vec<String> {
    let mut healthy: Vec<(u8, String)> = candidates
        .iter()
        .filter(|c| c.engine_running && c.verified)
        .map(|c| (link_rank(&c.link, c.is_local), c.host.clone()))
        .collect();
    if healthy.is_empty() { return Vec::new(); }
    healthy.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let start = rr_cursor % healthy.len();
    healthy.rotate_left(start);
    healthy.into_iter().map(|(_, h)| h).collect()
}

/// Parsed ~/.config/swarmhud/engine-s10.conf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineS10Conf {
    /// Whether engine-s10.conf exists with a configured command or port.
    pub configured: bool,
    /// Local engine TCP port (default 18430).
    pub port: u16,
    /// Optional launch command (engine_cmd=...).
    pub cmd: Option<String>,
}

impl Default for EngineS10Conf {
    fn default() -> Self {
        Self { configured: false, port: 18430, cmd: None }
    }
}

/// Local node network info parsed from node-s8.conf + fleet-s10-peers.txt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalNetConf {
    /// Normalized local hostname (e.g. airclient).
    pub host: String,
    /// Real active/configured IP for this node (e.g. 192.0.2.10 or 198.51.100.3).
    pub ip: String,
    /// Local S10 HTTP status port (default 18453).
    pub http_port: u16,
    /// Total enrolled remote peers (excluding self).
    pub peers_total: usize,
    /// All enrolled hostnames (for the Fleet Engine Control menu).
    pub all_hosts: Vec<String>,
    /// Local node S10 role string from node-s8.conf (e.g. Doctor, Witness, Owner).
    pub role: Option<String>,
}

/// Live S10 network snapshot applied to the HUD ViewModel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveNetSnap {
    /// Real node IP for the top bar and window title.
    pub ip: String,
    /// Real node HTTP port for the top bar.
    pub http_port: u16,
    /// Structured NET row for RING-0 RUNTIME.
    pub s10_net: S10Net,
    /// Real S10 role string from /swarm/status or node-s8.conf.
    pub role: Option<String>,
    /// Cumulative self-heal count from live S10 status.
    pub heals: u64,
}

/// Consecutive poll ticks required on a new link before emitting a `Swarm> link switched` event.
pub const LINK_SWITCH_HYSTERESIS_TICKS: usize = 3;

/// Updates that must pass after a link switched event before another link switch may be emitted (cooldown).
pub const LINK_SWITCH_COOLDOWN_TICKS: usize = 3;
/// Consecutive poll ticks required on a new peer count before emitting a peers changed event.
pub const PEERS_HYSTERESIS_TICKS: usize = 3;

/// Deduplicated tracker for live S10 state transitions surfaced as Swarm chat events.
/// Applies 3-tick hysteresis on link changes plus a short cooldown after each emitted link switch, and 3-tick
/// hysteresis on peers_alive changes, so transient jitter (including Wi-Fi fallback UDP jitter) never spams chat.
#[derive(Clone, Debug, Default)]
pub struct SwarmEventTracker {
    prev: Option<(usize, String, u64)>,
    pending_link: Option<(String, usize)>,
    link_cooldown: usize,
    pending_peers: Option<(usize, usize)>,
}

impl SwarmEventTracker {
    /// Compare a newly polled [LiveNetSnap] against the prior snapshot.
    /// First call establishes the baseline (returns empty); subsequent real transitions emit concise event strings.
    pub fn update(&mut self, snap: &LiveNetSnap) -> Vec<String> {
        let cur_peers = snap.s10_net.peers_alive;
        let cur_link = snap.s10_net.link.clone();
        let cur_heals = snap.heals;
        let mut events = Vec::new();
        if let Some((prev_peers, prev_link, prev_heals)) = self.prev.as_mut() {
            // peers_alive: 3 consecutive ticks at the same new count before emitting.
            if cur_peers == *prev_peers {
                self.pending_peers = None;
            } else {
                let count = match &mut self.pending_peers {
                    Some((p, c)) if *p == cur_peers => { *c += 1; *c }
                    slot => { *slot = Some((cur_peers, 1)); 1 }
                };
                if count >= PEERS_HYSTERESIS_TICKS {
                    events.push(format!("peers changed: {prev_peers} -> {cur_peers} alive (link={cur_link})"));
                    *prev_peers = cur_peers;
                    self.pending_peers = None;
                }
            }
            if self.link_cooldown > 0 {
                self.link_cooldown -= 1;
            }
            if !cur_link.is_empty() {
                if prev_link.is_empty() {
                    *prev_link = cur_link;
                    self.pending_link = None;
                } else if cur_link == *prev_link {
                    self.pending_link = None;
                } else {
                    let count = match &mut self.pending_link {
                        Some((p, c)) if *p == cur_link => { *c += 1; *c }
                        slot => { *slot = Some((cur_link.clone(), 1)); 1 }
                    };
                    if count >= LINK_SWITCH_HYSTERESIS_TICKS && self.link_cooldown == 0 {
                        events.push(format!("link switched: {prev_link} -> {cur_link}"));
                        *prev_link = cur_link;
                        self.pending_link = None;
                        self.link_cooldown = LINK_SWITCH_COOLDOWN_TICKS;
                    }
                }
            }
            if cur_heals > *prev_heals {
                events.push(format!("self-heal completed (heals={cur_heals})"));
                *prev_heals = cur_heals;
            } else {
                *prev_heals = cur_heals;
            }
        } else {
            self.prev = Some((cur_peers, cur_link, cur_heals));
            self.pending_link = None;
            self.pending_peers = None;
            self.link_cooldown = 0;
        }
        events
    }
}

/// Maximum number of persisted chat command history entries.
pub const CHAT_HISTORY_MAX: usize = 200;

fn escape_history_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape_history_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => { out.push('\\'); out.push(other); }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Terminal-style Up/Down chat prompt & slash command history with draft preservation and 0600 persistence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatHistory {
    entries: Vec<String>,
    cursor: Option<usize>,
    draft: String,
}

impl ChatHistory {
    /// Recorded entries (oldest first, capped at [CHAT_HISTORY_MAX]).
    pub fn entries(&self) -> &[String] { &self.entries }

    /// Record a submitted line (skips empty/whitespace-only and consecutive duplicates, caps at 200).
    pub fn push(&mut self, line: &str) {
        let trimmed = line.trim();
        self.cursor = None;
        self.draft.clear();
        if trimmed.is_empty() { return; }
        if self.entries.last().map(String::as_str) == Some(trimmed) { return; }
        self.entries.push(trimmed.to_string());
        if self.entries.len() > CHAT_HISTORY_MAX {
            let drop_n = self.entries.len() - CHAT_HISTORY_MAX;
            self.entries.drain(0..drop_n);
        }
    }

    /// Step backward (Up arrow). Saves `current_input` as draft when leaving the bottom.
    pub fn up(&mut self, current_input: &str) -> Option<String> {
        if self.entries.is_empty() { return None; }
        let next_idx = match self.cursor {
            None => {
                self.draft = current_input.to_string();
                self.entries.len() - 1
            }
            Some(0) => return None,
            Some(i) => i - 1,
        };
        self.cursor = Some(next_idx);
        Some(self.entries[next_idx].clone())
    }

    /// Step forward (Down arrow). Restores saved draft when moving past the newest entry.
    pub fn down(&mut self) -> Option<String> {
        match self.cursor {
            None => None,
            Some(i) if i + 1 < self.entries.len() => {
                self.cursor = Some(i + 1);
                Some(self.entries[i + 1].clone())
            }
            Some(_) => {
                self.cursor = None;
                Some(std::mem::take(&mut self.draft))
            }
        }
    }

    /// Reset navigation cursor when the user manually edits the input line.
    pub fn on_edit(&mut self) {
        self.cursor = None;
    }

    /// Load `<dir>/chat-history` if present.
    pub fn load_from_dir(dir: &Path) -> Self {
        let mut h = Self::default();
        let Ok(txt) = std::fs::read_to_string(dir.join("chat-history")) else { return h; };
        for line in txt.lines() {
            if line.is_empty() { continue; }
            h.push(&unescape_history_line(line));
        }
        h
    }

    /// Atomically save `<dir>/chat-history` with mode 0600.
    pub fn save_to_dir(&self, dir: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
        let path = dir.join("chat-history");
        let tmp = dir.join(format!("chat-history.tmp.{}", std::process::id()));
        let mut body = String::new();
        for e in &self.entries {
            body.push_str(&escape_history_line(e));
            body.push('\n');
        }
        std::fs::write(&tmp, body).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("chmod {}: {e}", tmp.display()))?;
        }
        std::fs::rename(&tmp, &path).map_err(|e| format!("rename {}: {e}", path.display()))?;
        Ok(path)
    }
}

/// Config directory under a given home (HOME/.config/swarmhud).
pub fn config_dir(home: &Path) -> PathBuf {
    home.join(".config").join("swarmhud")
}

/// Current user's home directory from HOME.
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// Load ~/.config/swarmhud/hud-defaults.conf if present.
pub fn load_defaults(home: &Path) -> HudDefaults {
    let mut d = HudDefaults::default();
    let Ok(txt) = std::fs::read_to_string(config_dir(home).join("hud-defaults.conf")) else {
        return d;
    };
    for line in txt.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "mode" => d.mode = LaunchMode::parse(v),
            "auto_attach" => d.auto_attach = !matches!(v.trim(), "false" | "0" | "no" | "off"),
            "live_poll" => d.live_poll = !matches!(v.trim(), "false" | "0" | "no" | "off"),
            "chat_route" => d.chat_route = ChatRoute::parse(v),
            "chat_timestamps" => d.chat_timestamps = swarmhud_tui::TsFormat::parse(v).unwrap_or(swarmhud_tui::TsFormat::Off),
            "hud_view" => d.hud_view = swarmhud_tui::HudView::parse_for_host(v, None),
            _ => {}
        }
    }
    d
}

/// Atomically save ~/.config/swarmhud/hud-defaults.conf with mode 0600.
pub fn save_defaults(home: &Path, d: &HudDefaults) -> Result<PathBuf, String> {
    let dir = config_dir(home);
    std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let path = dir.join("hud-defaults.conf");
    let tmp = dir.join(format!("hud-defaults.conf.tmp.{}", std::process::id()));
    let mode_str = d.mode.map(LaunchMode::label).unwrap_or("mlx").to_ascii_lowercase();
    let body = format!(
        "# SwarmHUD HUD defaults (saved by Settings & Control menu)\nmode={mode_str}\nauto_attach={}\nlive_poll={}\nchat_route={}\nchat_timestamps={}\nhud_view={}\n",
        if d.auto_attach { "true" } else { "false" },
        if d.live_poll { "true" } else { "false" },
        d.chat_route.as_conf(),
        d.chat_timestamps.label(),
        d.hud_view.as_conf(),
    );
    std::fs::write(&tmp, body).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {}: {e}", path.display())
    })?;
    Ok(path)
}

/// Load ~/.config/swarmhud/engine-s10.conf.
pub fn load_engine_conf(home: &Path) -> EngineS10Conf {
    let mut c = EngineS10Conf::default();
    let Ok(txt) = std::fs::read_to_string(config_dir(home).join("engine-s10.conf")) else {
        return c;
    };
    for line in txt.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "engine_port" => {
                if let Ok(p) = v.parse::<u16>() {
                    c.port = p;
                    c.configured = true;
                }
            }
            "engine_cmd" if !v.is_empty() => {
                c.cmd = Some(v.to_string());
                c.configured = true;
            }
            _ => {}
        }
    }
    c
}

/// Pure launch-mode resolver for bare swarmhud vs explicit flags.
/// Returns (engine_config, sim_swarm).
pub fn resolve_launch_mode(
    explicit_engine: Option<EngineConfig>,
    explicit_no_sim: bool,
    explicit_sim: bool,
    env_engine: Option<EngineConfig>,
    defaults: &HudDefaults,
    engine_conf: &EngineS10Conf,
) -> (Option<EngineConfig>, bool) {
    if explicit_sim {
        return (None, !explicit_no_sim);
    }
    if let Some(cfg) = explicit_engine.or(env_engine) {
        return (Some(cfg), !explicit_no_sim);
    }
    if defaults.mode == Some(LaunchMode::Sim) {
        return (None, !explicit_no_sim);
    }
    if engine_conf.configured || defaults.mode == Some(LaunchMode::Mlx) {
        let mut cfg = EngineConfig::from_vars(|k| {
            if k == "SWARMHUD_ENGINE" { Some("mlx".into()) } else { None }
        })
        .expect("mlx engine config");
        cfg.url = format!("http://127.0.0.1:{}", engine_conf.port);
        return (Some(cfg), false);
    }
    (None, !explicit_no_sim)
}

/// Check if a TCP listener is accepting on 127.0.0.1:PORT.
pub fn local_port_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
}

/// Cold-start wait timeout (ms) for local MLX engine launch (default 20_000 ms; override via SWARMHUD_ENGINE_START_TIMEOUT_MS).
pub fn engine_start_timeout_ms() -> u64 {
    std::env::var("SWARMHUD_ENGINE_START_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|ms| ms.clamp(100, 60_000))
        .unwrap_or(20_000)
}

/// Attach to running local engine or spawn engine_cmd if auto_attach is enabled, reporting status progress.
/// Waits up to engine_start_timeout_ms() (default 20 s, polling every 250 ms) for cold MLX model loads.
pub fn ensure_local_engine_running_with_status(
    conf: &EngineS10Conf,
    auto_attach: bool,
    mut on_status: impl FnMut(&str),
) -> Result<bool, String> {
    if local_port_open(conf.port) {
        return Ok(false);
    }
    if !auto_attach {
        return Err(format!("local engine on 127.0.0.1:{} is stopped (auto-attach off)", conf.port));
    }
    let Some(cmd) = &conf.cmd else {
        return Err(format!("engine_cmd not configured in engine-s10.conf (port {})", conf.port));
    };
    on_status(&format!("Starting local MLX engine on 127.0.0.1:{}...", conf.port));
    Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to launch local engine: {e}"))?;
    let timeout = Duration::from_millis(engine_start_timeout_ms());
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if local_port_open(conf.port) {
            return Ok(true);
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(rem.min(Duration::from_millis(250)));
    }
    Ok(true)
}

/// Attach to running local engine or spawn engine_cmd if auto_attach is enabled.
/// Returns Ok(true) if we started a new process, Ok(false) if already running.
pub fn ensure_local_engine_running(conf: &EngineS10Conf, auto_attach: bool) -> Result<bool, String> {
    ensure_local_engine_running_with_status(conf, auto_attach, |_| {})
}

/// Stop any local listener on 127.0.0.1:PORT cleanly via SIGTERM.
pub fn stop_local_engine(port: u16) -> Result<bool, String> {
    let out = Command::new("/usr/sbin/lsof")
        .args(["-nP", &format!("-iTCP@127.0.0.1:{port}"), "-sTCP:LISTEN", "-t"])
        .output()
        .map_err(|e| format!("lsof failed: {e}"))?;
    let pids: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if pids.is_empty() {
        return Ok(false);
    }
    for pid in &pids {
        let _ = Command::new("/bin/kill").args(["-TERM", pid]).status();
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !local_port_open(port) {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for pid in &pids {
        let _ = Command::new("/bin/kill").args(["-KILL", pid]).status();
    }
    Ok(true)
}

fn split_ip_port(tok: &str) -> Option<(String, u16)> {
    if tok == "-" || tok.is_empty() { return None; }
    let (ip, p) = tok.rsplit_once(':')?;
    let port: u16 = p.parse().ok()?;
    Some((ip.to_string(), port))
}

/// Load local node's real IP, HTTP port, and enrolled peer count from node-s8.conf + fleet-s10-peers.txt.
pub fn load_local_net_conf(home: &Path) -> Option<LocalNetConf> {
    let dir = config_dir(home);
    let peers_path = std::env::var_os("SWARMHUD_S10_PEERS")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("fleet-s10-peers.txt"));
    let table = std::fs::read_to_string(peers_path).ok()?;
    let node_conf_txt = std::fs::read_to_string(dir.join("node-s8.conf")).ok();
    let my_host = node_conf_txt
        .as_deref()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("mac=").map(|v| v.trim().to_ascii_lowercase())));
    let my_role = node_conf_txt
        .as_deref()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("roles=").map(|v| v.trim().to_string())))
        .filter(|r| !r.is_empty());

    let mut all_hosts = Vec::new();
    let mut own: Option<(String, String, u16)> = None;
    for line in table.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() != 5 { continue; }
        let h = f[0].to_ascii_lowercase();
        all_hosts.push(h.clone());
        let is_me = my_host.as_deref().map(|m| m == h).unwrap_or(own.is_none());
        if is_me {
            let http = split_ip_port(f[4]);
            let http_port = http.as_ref().map(|x| x.1).unwrap_or(18453);
            let best_ip = http
                .as_ref()
                .filter(|(ip, _)| ip != "127.0.0.1")
                .map(|(ip, _)| ip.clone())
                .or_else(|| split_ip_port(f[1]).map(|x| x.0))
                .or_else(|| split_ip_port(f[2]).map(|x| x.0))
                .or_else(|| split_ip_port(f[3]).map(|x| x.0))
                .or_else(|| http.map(|x| x.0))
                .unwrap_or_else(|| "127.0.0.1".into());
            own = Some((h, best_ip, http_port));
        }
    }
    let (host, ip, http_port) = own?;
    let peers_total = all_hosts.iter().filter(|h| **h != host).count();
    Some(LocalNetConf { host, ip, http_port, peers_total, all_hosts, role: my_role })
}

fn json_str_field(s: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let i = s.find(&pat)? + pat.len();
    let rest = s[i..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn json_u64_field(s: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\"");
    let i = s.find(&pat)? + pat.len();
    let rest = s[i..].trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() { None } else { digits.parse().ok() }
}

fn json_array_len(s: &str, key: &str) -> Option<usize> {
    let pat = format!("\"{key}\"");
    let i = s.find(&pat)? + pat.len();
    let rest = s[i..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('[')?;
    let end = rest.find(']')?;
    let inner = rest[..end].trim();
    if inner.is_empty() { return Some(0); }
    Some(inner.split(',').filter(|x| !x.trim().is_empty()).count())
}

/// Parse a /swarm/status JSON payload (signed envelope or plain status JSON) into a [LiveNetSnap].
pub fn parse_s10_status_json(body: &str, cfg: &LocalNetConf) -> Option<LiveNetSnap> {
    if !body.contains('{') { return None; }
    let verified = body.contains("\"hmac\"") || body.contains("\"sig\"");
    let link = json_str_field(body, "link")
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "ONLINE".into())
        .to_ascii_uppercase();
    let peers_alive = json_array_len(body, "peers_alive").unwrap_or(0);
    let state = if cfg.peers_total == 0 || peers_alive >= cfg.peers_total {
        "ONLINE"
    } else if peers_alive > 0 {
        "DEGRADED"
    } else {
        "OFFLINE"
    };
    let role = json_str_field(body, "roles")
        .filter(|r| !r.is_empty())
        .or_else(|| cfg.role.clone());
    let heals = json_u64_field(body, "heals").unwrap_or(0);
    Some(LiveNetSnap {
        ip: cfg.ip.clone(),
        http_port: cfg.http_port,
        s10_net: S10Net {
            state: state.into(),
            ip: cfg.ip.clone(),
            link,
            peers_alive,
            peers_total: cfg.peers_total,
            verified,
        },
        role,
        heals,
    })
}

/// Poll http://127.0.0.1:HTTP_PORT/swarm/status over loopback TCP (200 ms timeout).
pub fn poll_local_s10_status(cfg: &LocalNetConf) -> LiveNetSnap {
    let addr = SocketAddr::from(([127, 0, 0, 1], cfg.http_port));
    if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let req = format!("GET /swarm/status HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", cfg.http_port);
        if stream.write_all(req.as_bytes()).is_ok() {
            let mut raw = String::new();
            let _ = stream.read_to_string(&mut raw);
            let body = raw.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or(&raw);
            if let Some(snap) = parse_s10_status_json(body, cfg) {
                return snap;
            }
        }
    }
    LiveNetSnap {
        ip: cfg.ip.clone(),
        http_port: cfg.http_port,
        s10_net: S10Net {
            state: "OFFLINE".into(),
            ip: cfg.ip.clone(),
            link: "DOWN".into(),
            peers_alive: 0,
            peers_total: cfg.peers_total,
            verified: false,
        },
        role: cfg.role.clone(),
        heals: 0,
    }
}


/// Map an S10 role string (e.g. "Doctor", "Witness", "Owner", or comma-separated) to its NodeConfig index (1..=3).
pub fn role_to_node_index(role_str: &str) -> Option<u8> {
    let first = role_str.split(',').next()?.trim().to_ascii_lowercase();
    match first.as_str() {
        "doctor" => Some(1),
        "witness" => Some(2),
        "owner" => Some(3),
        _ => None,
    }
}

/// Resolve the local node index (1=DOCTOR, 2=WITNESS, 3=OWNER) from explicit --node, live /swarm/status role, or node-s8.conf.
pub fn effective_node_index(
    explicit_node: Option<u8>,
    s10_conf: Option<&LocalNetConf>,
    s10_snap: Option<&LiveNetSnap>,
) -> u8 {
    explicit_node
        .or_else(|| s10_snap.and_then(|s| s.role.as_deref()).and_then(role_to_node_index))
        .or_else(|| s10_conf.and_then(|c| c.role.as_deref()).and_then(role_to_node_index))
        .unwrap_or(1)
}

/// Concise operational quick-start lines shown in the live chat pane on initial launch (non-SIM, non-dump).
pub fn startup_guidance_lines(
    host: Option<&str>,
    role: &str,
    engine_up: bool,
    engine_port: u16,
    s10_snap: Option<&LiveNetSnap>,
) -> Vec<swarmhud_tui::ChatLine> {
    use swarmhud_tui::{ChatLine, Tag};
    let node_name = host.unwrap_or("local");
    let eng_str = if engine_up {
        format!("RUNNING (127.0.0.1:{engine_port})")
    } else {
        format!("STARTING/STOPPED (127.0.0.1:{engine_port})")
    };
    let fleet_str = match s10_snap {
        Some(s) => format!("{} ({}, {}/{} peers)", s.s10_net.state, s.s10_net.link, s.s10_net.peers_alive, s.s10_net.peers_total),
        None => "LOCAL".into(),
    };
    vec![
        ChatLine::new(
            "Swarm> ",
            Tag::Accent,
            &format!("Node: {node_name} ({role}) | Engine: {eng_str} | Fleet: {fleet_str}"),
            Tag::Text,
        ),
        ChatLine::new(
            "Guide> ",
            Tag::Teal,
            "Type a prompt and press Enter to chat with your local MLX model.",
            Tag::Muted,
        ),
        ChatLine::new(
            "Guide> ",
            Tag::Teal,
            "Press F4 (or /menu) for Settings, Role Assignment, Engine & Fleet Control.",
            Tag::Muted,
        ),
        ChatLine::new(
            "Guide> ",
            Tag::Teal,
            "Press F2 (Apps) / F3 (sysmon) to switch views, Tab for focus, /help for commands.",
            Tag::Muted,
        ),
    ]
}

/// Apply a [LiveNetSnap] onto a [swarmhud_tui::ViewModel] (replacing stale 10.77.0.11:8080 and NET: OFFLINE).
pub fn apply_s10_net(vm: &mut swarmhud_tui::ViewModel, snap: &LiveNetSnap) {
    vm.ip = snap.ip.clone();
    vm.port = snap.http_port;
    vm.s10_net = Some(snap.s10_net.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarmhud_runtime::engines::EngineKind;

    #[test]
    fn bare_launch_auto_selects_mlx_when_engine_conf_present() {
        let conf = EngineS10Conf { configured: true, port: 18430, cmd: Some("mlx_lm".into()) };
        let (eng, sim) = resolve_launch_mode(None, false, false, None, &HudDefaults::default(), &conf);
        let eng = eng.expect("expected auto MLX");
        assert_eq!(eng.kind, EngineKind::Mlx);
        assert_eq!(eng.url, "http://127.0.0.1:18430");
        assert!(!sim);
    }

    #[test]
    fn explicit_sim_flag_overrides_engine_conf() {
        let conf = EngineS10Conf { configured: true, port: 18430, cmd: Some("mlx_lm".into()) };
        let (eng, sim) = resolve_launch_mode(None, false, true, None, &HudDefaults::default(), &conf);
        assert!(eng.is_none());
        assert!(sim);
    }

    #[test]
    fn unprovisioned_defaults_stay_sim() {
        let (eng, sim) = resolve_launch_mode(None, false, false, None, &HudDefaults::default(), &EngineS10Conf::default());
        assert!(eng.is_none());
        assert!(sim);
    }

    #[test]
    fn parse_signed_status_replaces_stale_ip_and_offline() {
        let cfg = LocalNetConf {
            host: "airclient".into(),
            ip: "192.0.2.10".into(),
            http_port: 18453,
            peers_total: 2,
            all_hosts: vec!["node-a".into(), "node-b".into(), "node-c".into()],
            role: Some("Owner".into()),
        };
        let body = r#"{"status":{"host":"airclient","live":{"link":"WIFI","peers_alive":["alphapro","airhub"],"health":"HEALTHY"}},"hmac":"abcd"}"#;
        let snap = parse_s10_status_json(body, &cfg).expect("parsed");
        assert_eq!(snap.ip, "192.0.2.10");
        assert_eq!(snap.http_port, 18453);
        assert_eq!(snap.s10_net.state, "ONLINE");
        assert_eq!(snap.s10_net.link, "WIFI");
        assert_eq!(snap.s10_net.peers_alive, 2);
        assert_eq!(snap.s10_net.peers_total, 2);
        assert!(snap.s10_net.verified);
    }

    #[test]
    fn defaults_roundtrip_0600() {
        let dir = std::env::temp_dir().join(format!("swarmhud-p16-def-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = HudDefaults { mode: Some(LaunchMode::Mlx), auto_attach: false, live_poll: true, chat_route: ChatRoute::Peer("node-b".into()), ..Default::default() };
        let path = save_defaults(&dir, &d).expect("save");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(load_defaults(&dir), d);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swarm_event_tracker_hysteresis_suppresses_jitter_and_emits_sustained_switch() {
        let mk = |peers: usize, link: &str, heals: u64| LiveNetSnap {
            ip: "192.0.2.10".into(),
            http_port: 18453,
            s10_net: S10Net { state: "ONLINE".into(), ip: "192.0.2.10".into(), link: link.into(), peers_alive: peers, peers_total: 2, verified: true },
            role: Some("Owner".into()),
            heals,
        };
        let mut tr = SwarmEventTracker::default();
        assert!(tr.update(&mk(2, "TB", 0)).is_empty());
        // 1-tick transient flip TB -> WIFI -> TB emits 0 link switch events
        assert!(tr.update(&mk(2, "WIFI", 0)).is_empty());
        assert!(tr.update(&mk(2, "TB", 0)).is_empty());
        // 2-tick transient flip TB -> ETH -> ETH -> TB emits 0 link switch events
        assert!(tr.update(&mk(2, "ETH", 0)).is_empty());
        assert!(tr.update(&mk(2, "ETH", 0)).is_empty());
        assert!(tr.update(&mk(2, "TB", 0)).is_empty());
        // 3 consecutive ticks TB -> ETH -> ETH -> ETH emits exactly 1 link switched event
        assert!(tr.update(&mk(2, "ETH", 0)).is_empty());
        assert!(tr.update(&mk(2, "ETH", 0)).is_empty());
        let ev = tr.update(&mk(2, "ETH", 0));
        assert_eq!(ev, vec!["link switched: TB -> ETH"]);
        // Repeated poll deduplicated
        assert!(tr.update(&mk(2, "ETH", 0)).is_empty());
        // Pass 20: peer drop needs 3 consecutive ticks (1-2 tick blips emit nothing)
        assert!(tr.update(&mk(1, "ETH", 0)).is_empty());
        assert!(tr.update(&mk(1, "ETH", 0)).is_empty());
        let ev_p = tr.update(&mk(1, "ETH", 0));
        assert_eq!(ev_p.len(), 1);
        assert!(ev_p[0].contains("2 -> 1"));
        let ev2 = tr.update(&mk(1, "ETH", 1));
        assert_eq!(ev2, vec!["self-heal completed (heals=1)"]);
    }

    #[test]
    fn chat_route_self_routing_normalizes_and_cycle_excludes_self() {
        let (r, was_self) = ChatRoute::parse_for_host("Node-A.local", Some("node-a"));
        assert!(was_self);
        assert_eq!(r, ChatRoute::LocalOnly);

        let (r2, was_self2) = ChatRoute::parse_for_host("node-b", Some("node-a"));
        assert!(!was_self2);
        assert_eq!(r2, ChatRoute::Peer("node-b".into()));

        let persisted = ChatRoute::Peer("node-a".into()).normalize_for_host(Some("node-a"));
        assert_eq!(persisted, ChatRoute::LocalOnly);

        let all = vec!["node-a".into(), "node-b".into(), "node-c".into()];
        let r = ChatRoute::Auto.next_for_host(&all, Some("node-a"));
        assert_eq!(r, ChatRoute::Balance);
        let r = r.next_for_host(&all, Some("node-a"));
        assert_eq!(r, ChatRoute::LocalOnly);
        let r = r.next_for_host(&all, Some("node-a"));
        assert_eq!(r, ChatRoute::Peer("node-b".into()));
        let r = r.next_for_host(&all, Some("node-a"));
        assert_eq!(r, ChatRoute::Peer("node-c".into()));
        let r = r.next_for_host(&all, Some("node-a"));
        assert_eq!(r, ChatRoute::Auto);
    }

    #[test]
    fn chat_history_nav_draft_dedup_cap_and_0600_persistence() {
        let mut h = ChatHistory::default();
        assert_eq!(h.up("draft"), None);
        h.push("/route node-b");
        h.push("/route node-b"); // consecutive duplicate ignored
        h.push("Say hello");
        assert_eq!(h.entries().len(), 2);

        // Up preserves draft and walks back
        assert_eq!(h.up("in-progress"), Some("Say hello".into()));
        assert_eq!(h.up("ignored"), Some("/route node-b".into()));
        assert_eq!(h.up("ignored"), None); // already at oldest

        // Down walks forward and restores draft
        assert_eq!(h.down(), Some("Say hello".into()));
        assert_eq!(h.down(), Some("in-progress".into()));
        assert_eq!(h.down(), None);

        // Cap at 200 entries
        for i in 0..250 {
            h.push(&format!("prompt-{i}"));
        }
        assert_eq!(h.entries().len(), CHAT_HISTORY_MAX);
        assert_eq!(h.entries().first().map(String::as_str), Some("prompt-50"));
        assert_eq!(h.entries().last().map(String::as_str), Some("prompt-249"));

        // 0600 persistence roundtrip (including multi-line escape)
        h.push("line1\nline2\\tail");
        let dir = std::env::temp_dir().join(format!("swarmhud-p19-hist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = h.save_to_dir(&dir).expect("save history");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let loaded = ChatHistory::load_from_dir(&dir);
        assert_eq!(loaded.entries(), h.entries());
        assert_eq!(loaded.entries().last().map(String::as_str), Some("line1\nline2\\tail"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chat_route_cycles_cleanly() {
        let peers = vec!["node-a".into(), "node-b".into()];
        let r = ChatRoute::Auto;
        let r = r.next(&peers);
        assert_eq!(r, ChatRoute::Balance);
        let r = r.next(&peers);
        assert_eq!(r, ChatRoute::LocalOnly);
        let r = r.next(&peers);
        assert_eq!(r, ChatRoute::Peer("node-a".into()));
        let r = r.next(&peers);
        assert_eq!(r, ChatRoute::Peer("node-b".into()));
        let r = r.next(&peers);
        assert_eq!(r, ChatRoute::Auto);
    }

    #[test]
    fn p20_peers_alive_hysteresis_suppresses_wifi_blips_and_emits_sustained_change() {
        let mk = |peers: usize, link: &str| LiveNetSnap {
            ip: "192.0.2.10".into(),
            http_port: 18453,
            s10_net: S10Net { state: "ONLINE".into(), ip: "192.0.2.10".into(), link: link.into(), peers_alive: peers, peers_total: 2, verified: true },
            role: Some("Owner".into()),
            heals: 0,
        };
        let mut tr = SwarmEventTracker::default();
        assert!(tr.update(&mk(2, "WIFI")).is_empty());
        // 4-6 flaps of 1-2 tick blips: 0 events
        for _ in 0..6 {
            assert!(tr.update(&mk(1, "WIFI")).is_empty());
            assert!(tr.update(&mk(2, "WIFI")).is_empty());
            assert!(tr.update(&mk(1, "WIFI")).is_empty());
            assert!(tr.update(&mk(1, "WIFI")).is_empty());
            assert!(tr.update(&mk(2, "WIFI")).is_empty());
        }
        // sustained 3-tick drop emits exactly 1
        assert!(tr.update(&mk(1, "WIFI")).is_empty());
        assert!(tr.update(&mk(1, "WIFI")).is_empty());
        assert_eq!(tr.update(&mk(1, "WIFI")), vec!["peers changed: 2 -> 1 alive (link=WIFI)"]);
        assert!(tr.update(&mk(1, "WIFI")).is_empty());
        // sustained recovery emits exactly 1
        assert!(tr.update(&mk(2, "WIFI")).is_empty());
        assert!(tr.update(&mk(2, "WIFI")).is_empty());
        assert_eq!(tr.update(&mk(2, "WIFI")), vec!["peers changed: 1 -> 2 alive (link=WIFI)"]);
    }

    #[test]
    fn p20_link_cooldown_single_unplug_replug_logs_one_degrade_and_one_recover() {
        let mk = |link: &str| LiveNetSnap {
            ip: "192.0.2.10".into(),
            http_port: 18453,
            s10_net: S10Net { state: "ONLINE".into(), ip: "192.0.2.10".into(), link: link.into(), peers_alive: 2, peers_total: 2, verified: true },
            role: Some("Witness".into()),
            heals: 0,
        };
        let mut tr = SwarmEventTracker::default();
        let mut evs = Vec::new();
        for _ in 0..5 { evs.extend(tr.update(&mk("TB"))); }
        // unplug: degrade held for >= 3 ticks
        for _ in 0..12 { evs.extend(tr.update(&mk("WIFI"))); }
        // replug
        for _ in 0..12 { evs.extend(tr.update(&mk("TB"))); }
        assert_eq!(evs, vec!["link switched: TB -> WIFI", "link switched: WIFI -> TB"]);
        // alternating 3-tick runs are rate-limited by the cooldown but still settle on the final link
        let mut tr2 = SwarmEventTracker::default();
        let mut ev2 = Vec::new();
        for _ in 0..3 { ev2.extend(tr2.update(&mk("TB"))); }
        for _ in 0..10 {
            for _ in 0..3 { ev2.extend(tr2.update(&mk("WIFI"))); }
            for _ in 0..3 { ev2.extend(tr2.update(&mk("TB"))); }
        }
        for _ in 0..6 { ev2.extend(tr2.update(&mk("TB"))); }
        // Cooldown rate-limits sustained alternation (>= 3 ticks per side) to fewer events than transitions.
        assert!(ev2.len() <= 20, "{ev2:?}");
        assert!(ev2.len() >= 2, "{ev2:?}");
    }
}
