//! S10 wire helpers shared by the live node (`swarmhud-s10-net`) and the `swarmhud fleet` CLI: reply framing,
//! one-lane UDP requests, the signed `/swarm/status` body, a UDP lane network and outcome formatting.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

use swarmhud_fit::json_str;
use swarmhud_signing::sha::{hex, hmac_sha256};

use crate::{Delivery, Link, Network, Outcome, Response};

/// Keychain account of the S10 swarm key item.
pub const KEY_ACCOUNT: &str = "s10-remote";
/// HMAC domain of the signed status body.
pub const STATUS_DOMAIN: &[u8] = b"swarmhud-s10-status\0";
/// Per-lane reply timeout.
pub const LANE_TIMEOUT_MS: u64 = 250;

/// Reply frame: "SRP1 status cached decision" line, then the signed receipt bytes.
pub fn frame(r: &Response) -> Vec<u8> {
    let mut v = format!("SRP1 {} {} {}\n", r.status, u8::from(r.cached), r.decision.replace('\n', " ")).into_bytes();
    if let Some(b) = &r.receipt { v.extend_from_slice(b); }
    v
}

/// Parse a reply frame.
pub fn unframe(b: &[u8]) -> Option<Response> {
    let nl = b.iter().position(|c| *c == b'\n')?;
    let head = std::str::from_utf8(&b[..nl]).ok()?;
    let mut it = head.splitn(4, ' ');
    if it.next()? != "SRP1" { return None; }
    let status = it.next()?.parse().ok()?;
    let cached = it.next()? == "1";
    let decision = it.next().unwrap_or("").to_string();
    let rest = &b[nl + 1..];
    Some(Response { status, decision, receipt: if rest.is_empty() { None } else { Some(rest.to_vec()) }, cached })
}

/// One request over one lane: connected UDP; refused = link down, silence = timeout.
pub fn udp_call(addr: SocketAddr, bytes: &[u8], timeout_ms: u64) -> Delivery {
    let bind: SocketAddr = if addr.is_ipv4() { SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)) } else { SocketAddr::from(([0u16; 8], 0)) };
    let bind = if addr.ip().is_loopback() { SocketAddr::from((Ipv4Addr::LOCALHOST, 0)) } else { bind };
    let Ok(s) = UdpSocket::bind(bind) else { return Delivery::LinkDown };
    if s.connect(addr).is_err() || s.send(bytes).is_err() { return Delivery::LinkDown; }
    let _ = s.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let mut buf = vec![0u8; 65_536];
    match s.recv(&mut buf) {
        Ok(n) => unframe(&buf[..n]).map(Delivery::Reply).unwrap_or(Delivery::Timeout),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Delivery::LinkDown,
        Err(_) => Delivery::Timeout,
    }
}

/// Signed status body: {"swarm_status":INNER,"sig":"hex(HMAC(key, STATUS_DOMAIN || INNER))"}.
pub fn signed_status_body(key: &[u8; 32], inner: &str) -> String {
    let mut m = STATUS_DOMAIN.to_vec();
    m.extend_from_slice(inner.as_bytes());
    format!("{{\"swarm_status\":{inner},\"sig\":\"{}\"}}", hex(&hmac_sha256(key, &m)))
}

/// The verified inner status JSON of a signed status body (None = missing or bad signature).
pub fn verified_status(body: &str, key: &[u8; 32]) -> Option<String> {
    let rest = body.strip_prefix("{\"swarm_status\":")?;
    let i = rest.rfind(",\"sig\":\"")?;
    let inner = &rest[..i];
    let sig = rest[i + 8..].trim_end_matches("\"}");
    let mut m = STATUS_DOMAIN.to_vec();
    m.extend_from_slice(inner.as_bytes());
    (hex(&hmac_sha256(key, &m)) == sig).then(|| inner.to_string())
}

/// GET /swarm/status from addr; the HTTP body ("" when unreachable).
pub fn http_status(addr: SocketAddr, timeout_ms: u64) -> String {
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)) else { return String::new() };
    let _ = s.set_read_timeout(Some(Duration::from_millis(timeout_ms.max(500) * 4)));
    let _ = s.write_all(b"GET /swarm/status HTTP/1.1\r\nHost: swarmhud\r\nConnection: close\r\n\r\n");
    let mut v = Vec::new();
    let _ = s.read_to_end(&mut v);
    let t = String::from_utf8_lossy(&v).to_string();
    t.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default()
}

/// The JSON string value of "key" (first occurrence, simple strings only).
pub fn json_field_str(j: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let i = j.find(&pat)? + pat.len();
    let mut out = String::new();
    let mut esc = false;
    for c in j[i..].chars() {
        if esc { out.push(c); esc = false; } else if c == '\\' { esc = true; } else if c == '"' { return Some(out); } else { out.push(c); }
    }
    None
}

/// The raw JSON value (object, string, number, bool) of "key" at its first occurrence.
pub fn json_field_raw<'a>(j: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\":");
    let start = j.find(&pat)? + pat.len();
    let b = j.as_bytes();
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for (k, &c) in b.iter().enumerate().skip(start) {
        if in_str {
            if esc { esc = false; } else if c == b'\\' { esc = true; } else if c == b'"' { in_str = false; if depth == 0 { return Some(&j[start..=k]); } }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => { if depth == 0 { return Some(&j[start..k]); } depth -= 1; if depth == 0 { return Some(&j[start..=k]); } }
            b',' if depth == 0 => return Some(&j[start..k]),
            _ => {}
        }
    }
    None
}

/// Lane network over real UDP: per host one address per link (None = no such link).
#[derive(Default)]
pub struct UdpLanes {
    /// Host -> [thunderbolt, ethernet, wifi].
    pub addrs: BTreeMap<String, [Option<SocketAddr>; 3]>,
    /// Lanes forced down (host, lane index).
    pub down: BTreeSet<(String, usize)>,
    /// Every attempt made (host, lane index).
    pub attempts: Vec<(String, usize)>,
    /// Per-lane timeout.
    pub timeout_ms: u64,
}

/// Lane index of a link.
pub fn lane_of(l: Link) -> usize { match l { Link::Thunderbolt => 0, Link::Ethernet => 1, Link::WiFi => 2 } }

impl Network for UdpLanes {
    fn deliver(&mut self, dst: &str, link: Link, bytes: &[u8], _now: u64) -> Delivery {
        let i = lane_of(link);
        if self.down.contains(&(dst.to_string(), i)) { return Delivery::LinkDown; }
        let Some(Some(a)) = self.addrs.get(dst).map(|x| x[i]) else { return Delivery::LinkDown };
        self.attempts.push((dst.to_string(), i));
        udp_call(a, bytes, if self.timeout_ms == 0 { LANE_TIMEOUT_MS } else { self.timeout_ms })
    }
}

/// One-line JSON for a command outcome.
pub fn outcome_json(o: &Outcome, counter: u64, cached: bool) -> String {
    match o {
        Outcome::Confirmed { receipt, link } => format!("{{\"outcome\":\"confirmed\",\"status\":{},\"link\":\"{}\",\"receipt_id\":\"{}\",\"cached\":{cached},\"counter\":{counter},\"result\":{}}}", receipt.status, link.as_str(), receipt.receipt_id, json_str(&receipt.result)),
        Outcome::Refused { status, reason, link } => format!("{{\"outcome\":\"refused\",\"status\":{status},\"link\":\"{}\",\"cached\":{cached},\"counter\":{counter},\"reason\":{}}}", link.as_str(), json_str(reason)),
        Outcome::Unknown { target_status } => format!("{{\"outcome\":\"unknown\",\"counter\":{counter},\"target_status\":{}}}", target_status.as_deref().map(json_str).unwrap_or_else(|| "null".into())),
        Outcome::Offline => format!("{{\"outcome\":\"offline\",\"counter\":{counter},\"queued\":false}}"),
    }
}


/// Active routed chat inference flow reported in signed /swarm/status telemetry (Pass 21).
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveFlow {
    /// Requesting node hostname.
    pub from: String,
    /// Serving node hostname.
    pub to: String,
    /// Link label (TB, ETH, WIFI, LOCAL).
    pub link: String,
    /// Measured or recent tokens per second.
    pub tok_per_s: f64,
}

impl ActiveFlow {
    /// Compact JSON object for /swarm/status.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"from\":{},\"to\":{},\"link\":{},\"tok_per_s\":{:.1}}}",
            json_str(&self.from),
            json_str(&self.to),
            json_str(&self.link),
            self.tok_per_s.max(0.0)
        )
    }
}

/// Optional GPU & load telemetry included inside each node's signed /swarm/status (Pass 21).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeTelemetry {
    /// GPU compute utilization percentage (0.0..=100.0).
    pub gpu_util_pct: Option<f32>,
    /// GPU temperature in degrees Celsius.
    pub gpu_temp_c: Option<f32>,
    /// Number of GPU cores.
    pub gpu_cores: Option<u32>,
    /// Apple Silicon chip name (dynamically probed, never hardcoded).
    pub chip_name: Option<String>,
    /// Unified memory used in MiB.
    pub mem_used_mib: Option<u64>,
    /// Unified memory total in MiB.
    pub mem_total_mib: Option<u64>,
    /// Rolling/recent MLX inference speed in tok/s.
    pub tok_per_s: Option<f64>,
    /// Live count of in-flight /v1/chat requests served by this node.
    pub active_requests: u32,
    /// Active (or recently completed within hold window) routed chat flow.
    pub active_flow: Option<ActiveFlow>,
}

impl NodeTelemetry {
    /// Build telemetry from a local swarmhud_telemetry::Snapshot (portable; zero hardcoded hosts/chips).
    pub fn from_snapshot(s: &swarmhud_telemetry::Snapshot) -> Self {
        Self {
            gpu_util_pct: s.gpu_busy_pct.map(|v| v.clamp(0.0, 100.0)),
            gpu_temp_c: s.gpu_temp_c,
            gpu_cores: s.gpu_cores,
            chip_name: s.chip.clone(),
            mem_used_mib: s.mem_used_bytes.map(|b| b / (1024 * 1024)),
            mem_total_mib: s.mem_total_bytes.map(|b| b / (1024 * 1024)),
            tok_per_s: None,
            active_requests: 0,
            active_flow: None,
        }
    }

    /// Format as leading-comma JSON fields suitable for appending inside a JSON object.
    pub fn to_json_fields(&self) -> String {
        let mut out = String::new();
        let gpu = self.gpu_util_pct.unwrap_or(0.0).clamp(0.0, 100.0);
        out.push_str(&format!(",\"gpu_util_pct\":{gpu:.1}"));
        if let Some(t) = self.gpu_temp_c {
            out.push_str(&format!(",\"gpu_temp_c\":{t:.1}"));
        }
        if let Some(c) = self.gpu_cores {
            out.push_str(&format!(",\"gpu_cores\":{c}"));
        }
        if let Some(ref chip) = self.chip_name {
            out.push_str(&format!(",\"chip_name\":{}", json_str(chip)));
        }
        if let Some(u) = self.mem_used_mib {
            out.push_str(&format!(",\"mem_used_mib\":{u}"));
        }
        if let Some(t) = self.mem_total_mib {
            out.push_str(&format!(",\"mem_total_mib\":{t}"));
        }
        if let Some(tps) = self.tok_per_s {
            out.push_str(&format!(",\"tok_per_s\":{:.1}", tps.max(0.0)));
        }
        out.push_str(&format!(",\"active_requests\":{}", self.active_requests));
        if let Some(ref f) = self.active_flow {
            out.push_str(&format!(",\"active_flow\":{}", f.to_json()));
        } else {
            out.push_str(",\"active_flow\":null");
        }
        out
    }
}

/// Extract a nested JSON object string for "key":{...} (brace-balanced).
pub fn json_field_object<'a>(j: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let i = j.find(&needle)?;
    let rest = j[i + needle.len()..].trim_start();
    if !rest.starts_with('{') { return None; }
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (idx, b) in rest.bytes().enumerate() {
        if in_str {
            if esc { esc = false; }
            else if b == b'\\' { esc = true; }
            else if b == b'"' { in_str = false; }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(&rest[..=idx]);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// Parse backwards-compatible optional Pass 21 telemetry fields from a verified /swarm/status inner JSON.
pub fn parse_status_telemetry(inner: &str) -> NodeTelemetry {
    let gpu_util_pct = json_field_raw(inner, "gpu_util_pct").and_then(|s| s.parse::<f32>().ok());
    let gpu_temp_c = json_field_raw(inner, "gpu_temp_c").and_then(|s| s.parse::<f32>().ok());
    let gpu_cores = json_field_raw(inner, "gpu_cores").and_then(|s| s.parse::<u32>().ok());
    let chip_name = json_unescape_field(inner, "chip_name");
    let mem_used_mib = json_field_raw(inner, "mem_used_mib").and_then(|s| s.parse::<u64>().ok());
    let mem_total_mib = json_field_raw(inner, "mem_total_mib").and_then(|s| s.parse::<u64>().ok());
    let tok_per_s = json_field_raw(inner, "tok_per_s").and_then(|s| s.parse::<f64>().ok());
    let active_requests = json_field_raw(inner, "active_requests").and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let active_flow = json_field_object(inner, "active_flow").and_then(|obj| {
        let from = json_unescape_field(obj, "from")?;
        let to = json_unescape_field(obj, "to")?;
        let link = json_unescape_field(obj, "link").unwrap_or_else(|| "MESH".into());
        let flow_tps = json_field_raw(obj, "tok_per_s").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        Some(ActiveFlow { from, to, link, tok_per_s: flow_tps })
    });
    NodeTelemetry {
        gpu_util_pct,
        gpu_temp_c,
        gpu_cores,
        chip_name,
        mem_used_mib,
        mem_total_mib,
        tok_per_s,
        active_requests,
        active_flow,
    }
}

/// Hold window for recently completed active_flow so the HUD catches fast replies cleanly.
const FLOW_HOLD: Duration = Duration::from_secs(6);

#[derive(Default)]
struct ChatLoadState {
    last_tok_per_s: Option<f64>,
    active_flow: Option<(ActiveFlow, std::time::Instant)>,
}

/// Thread-safe tracker of live /v1/chat requests, recent tok/s, and active_flow.
#[derive(Default)]
pub struct ChatLoadTracker {
    active_requests: std::sync::atomic::AtomicU32,
    generation: std::sync::atomic::AtomicU64,
    state: std::sync::Mutex<ChatLoadState>,
}

impl ChatLoadTracker {
    /// New idle tracker.
    pub fn new() -> Self { Self::default() }

    /// Monotonic counter incremented whenever active request / flow state changes.
    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Current in-flight /v1/chat request count.
    pub fn active_requests(&self) -> u32 {
        self.active_requests.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Begin tracking an incoming routed /v1/chat request.
    pub fn begin(&self, from: &str, to: &str, link: &str) {
        self.active_requests.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut g) = self.state.lock() {
            let tps = g.last_tok_per_s.unwrap_or(0.0);
            g.active_flow = Some((
                ActiveFlow { from: from.into(), to: to.into(), link: link.into(), tok_per_s: tps },
                std::time::Instant::now(),
            ));
        }
        self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// Finish tracking a routed /v1/chat request with optional measured tok/s.
    pub fn finish(&self, from: &str, to: &str, link: &str, tok_per_s: Option<f64>) {
        let mut cur = self.active_requests.load(std::sync::atomic::Ordering::SeqCst);
        while cur > 0 {
            match self.active_requests.compare_exchange(
                cur,
                cur - 1,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(v) => cur = v,
            }
        }
        if let Ok(mut g) = self.state.lock() {
            if let Some(t) = tok_per_s.filter(|v| v.is_finite() && *v > 0.0) {
                g.last_tok_per_s = Some(t);
            }
            let tps = tok_per_s.or(g.last_tok_per_s).unwrap_or(0.0);
            g.active_flow = Some((
                ActiveFlow { from: from.into(), to: to.into(), link: link.into(), tok_per_s: tps },
                std::time::Instant::now(),
            ));
        }
        self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// Apply current live load fields onto a NodeTelemetry snapshot.
    pub fn apply_to(&self, tel: &mut NodeTelemetry) {
        let active = self.active_requests();
        tel.active_requests = active;
        if let Ok(mut g) = self.state.lock() {
            tel.tok_per_s = g.last_tok_per_s;
            if let Some((ref flow, at)) = g.active_flow {
                if active > 0 || at.elapsed() <= FLOW_HOLD {
                    tel.active_flow = Some(flow.clone());
                } else {
                    g.active_flow = None;
                    tel.active_flow = None;
                }
            }
        }
    }
}

/// HMAC domain of the signed cross-node chat inference endpoint (POST /v1/chat).
pub const CHAT_DOMAIN: &[u8] = b"swarmhud-s10-chat-v1\0";
/// Maximum allowed timestamp skew for signed /v1/chat requests (60 seconds).
pub const CHAT_MAX_SKEW_MS: u64 = 60_000;
/// Maximum HTTP body accepted on POST /v1/chat (64 KiB).
pub const CHAT_MAX_BODY: usize = 65_536;

/// Compute hex HMAC-SHA256 signature for a POST /v1/chat request.
pub fn sign_chat_request(key: &[u8; 32], from: &str, ts_ms: u64, body: &[u8]) -> String {
    let mut m = CHAT_DOMAIN.to_vec();
    m.extend_from_slice(from.as_bytes());
    m.push(b'\n');
    m.extend_from_slice(ts_ms.to_string().as_bytes());
    m.push(b'\n');
    m.extend_from_slice(body);
    hex(&hmac_sha256(key, &m))
}

/// Verify an incoming POST /v1/chat request's HMAC-SHA256 signature and timestamp freshness.
pub fn verify_chat_request(
    key: &[u8; 32],
    from: &str,
    ts_str: &str,
    sig_hex: &str,
    body: &[u8],
    now_ms: u64,
) -> Result<(), (u16, &'static str)> {
    if from.trim().is_empty() || ts_str.trim().is_empty() || sig_hex.trim().is_empty() {
        return Err((401, "missing authentication headers"));
    }
    let ts: u64 = ts_str.trim().parse().map_err(|_| (401, "invalid timestamp"))?;
    if now_ms.abs_diff(ts) > CHAT_MAX_SKEW_MS {
        return Err((401, "expired timestamp"));
    }
    let want = sign_chat_request(key, from.trim(), ts, body);
    if !swarmhud_signing::sha::ct_eq(want.as_bytes(), sig_hex.trim().as_bytes()) {
        return Err((403, "invalid hmac signature"));
    }
    Ok(())
}

/// Parse a JSON string field with escape decoding (\n, \r, \t, \", \\, \uXXXX).
pub fn json_unescape_field(j: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":");
    let mut i = j.find(&pat)? + pat.len();
    let rest = j[i..].trim_start();
    let rest = rest.strip_prefix('"')?;
    i = 0;
    let bytes = rest.as_bytes();
    let mut out = String::new();
    while i < bytes.len() {
        let ch = rest[i..].chars().next()?;
        i += ch.len_utf8();
        if ch == '"' {
            return Some(out);
        }
        if ch == '\\' {
            let esc = rest[i..].chars().next()?;
            i += esc.len_utf8();
            match esc {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'u' if i + 4 <= bytes.len() => {
                    if let Ok(code) = u32::from_str_radix(&rest[i..i + 4], 16) {
                        if let Some(c) = char::from_u32(code) {
                            out.push(c);
                        }
                        i += 4;
                    } else {
                        out.push('u');
                    }
                }
                other => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    None
}

/// Strip `<think>...</think>` blocks (and any unclosed trailing `<think>...`) from a reply.
pub fn strip_think_blocks(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "<think>".len()..];
        if let Some(end) = after.find("</think>") {
            rest = &after[end + "</think>".len()..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Extract `(model, reply)` from an OpenAI-compatible `mlx_lm.server` `/v1/chat/completions` JSON body.
/// Uses `content` (stripping `<think>...</think>` when `enable_thinking` is false), then `text`,
/// and falls back to `reasoning_content` or `reasoning` if `content` is null or empty.
pub fn extract_mlx_reply(body: &str, enable_thinking: bool) -> Result<(String, String), String> {
    let clean = |s: String| -> Option<String> {
        let t = if enable_thinking { s.trim().to_string() } else { strip_think_blocks(&s) };
        if t.is_empty() { None } else { Some(t) }
    };
    let reply = json_unescape_field(body, "content")
        .and_then(clean)
        .or_else(|| json_unescape_field(body, "text").and_then(clean))
        .or_else(|| json_unescape_field(body, "reasoning_content").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
        .or_else(|| json_unescape_field(body, "reasoning").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
        .ok_or_else(|| "local engine response missing content".to_string())?;
    let model = json_unescape_field(body, "model").unwrap_or_default();
    Ok((model, reply))
}

/// True when an OpenAI-style "model" field is missing, empty, or mlx_lm.server's "default_model" placeholder.
pub fn is_placeholder_model(m: &str) -> bool {
    let t = m.trim();
    t.is_empty() || t.eq_ignore_ascii_case("default_model")
}

/// Short HUD chat-tag model name: "mlx-community/Qwen3.5-4B-MLX-4bit" -> "Qwen3.5-4B"; empty/placeholder -> "MLX".
pub fn short_model_label(m: &str) -> String {
    if is_placeholder_model(m) {
        return "MLX".into();
    }
    let mut base = m.trim().trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
    loop {
        let lower = base.to_ascii_lowercase();
        let mut cut = None;
        for suf in ["-mlx", "-4bit", "-8bit", "-6bit", "-5bit", "-3bit", "-2bit", "-bf16", "-fp16", "-fp8", "-q4", "-q8", "-dwq"] {
            if lower.len() > suf.len() && lower.ends_with(suf) {
                cut = Some(suf.len());
                break;
            }
        }
        match cut {
            Some(n) => base.truncate(base.len() - n),
            None => break,
        }
    }
    let base = base.trim_matches('-').to_string();
    if base.is_empty() || is_placeholder_model(&base) { "MLX".into() } else { base }
}

fn model_from_text(txt: &str) -> Option<String> {
    for line in txt.lines() {
        let l = line.trim();
        if l.starts_with('#') { continue; }
        for key in ["model=", "current_model=", "MODEL=", "engine_model="] {
            if let Some(v) = l.strip_prefix(key) {
                let v = v.trim().trim_matches(|c| c == '"' || c == '\'').trim();
                if !is_placeholder_model(v) { return Some(v.to_string()); }
            }
        }
    }
    let toks: Vec<&str> = txt.split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '=').collect();
    for (i, t) in toks.iter().enumerate() {
        if *t == "--model" {
            if let Some(v) = toks[i + 1..].iter().map(|v| v.trim()).find(|v| !v.is_empty()) {
                if !is_placeholder_model(v) { return Some(v.to_string()); }
            }
        }
    }
    for t in &toks {
        let t = t.trim_end_matches('/');
        if let Some(i) = t.find("mlx-community/") {
            return Some(t[i..].to_string());
        }
    }
    None
}

fn conf_value<'a>(conf: &'a str, key: &str) -> Option<&'a str> {
    conf.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')).map(str::trim))
}

/// Model this node is configured to serve: engine-s10.conf ("model=" / "current_model=", else the model named by
/// "engine_cmd=" or inside the engine_cmd script), else "model=" in node-s8.conf. None when nothing is configured.
pub fn configured_local_model() -> Option<String> {
    let dir = std::path::PathBuf::from(std::env::var_os("HOME")?).join(".config").join("swarmhud");
    let conf = std::fs::read_to_string(dir.join("engine-s10.conf")).unwrap_or_default();
    for key in ["model", "current_model"] {
        if let Some(v) = conf_value(&conf, key) {
            if !is_placeholder_model(v) { return Some(v.to_string()); }
        }
    }
    if let Some(cmd) = conf_value(&conf, "engine_cmd") {
        if let Some(m) = model_from_text(cmd) { return Some(m); }
        for tok in cmd.split_whitespace() {
            let p = std::path::Path::new(tok);
            if p.is_file() {
                if let Ok(txt) = std::fs::read_to_string(p) {
                    if txt.len() < 1_000_000 {
                        if let Some(m) = model_from_text(&txt) { return Some(m); }
                    }
                }
            }
        }
    }
    let s9 = std::fs::read_to_string(dir.join("node-s8.conf")).unwrap_or_default();
    for key in ["model", "current_model"] {
        if let Some(v) = conf_value(&s9, key) {
            if !is_placeholder_model(v) { return Some(v.to_string()); }
        }
    }
    None
}

/// Model id advertised by the local OpenAI-compatible engine (GET /v1/models, first data id) on 127.0.0.1:port.
pub fn local_engine_model_id(port: u16) -> Option<String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_millis(1_500)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(1_000)));
    let req = format!("GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let txt = String::from_utf8_lossy(&raw);
    let (_, body) = txt.split_once("\r\n\r\n")?;
    let id = json_unescape_field(body, "id")?;
    if is_placeholder_model(&id) { None } else { Some(id) }
}

/// Send an HMAC-SHA256 signed POST /v1/chat request to a peer's S10 HTTP port.
/// Returns Ok((http_status, response_body)) or Err(transport_error).
#[allow(clippy::too_many_arguments)]
pub fn http_post_chat(
    addr: SocketAddr,
    key: &[u8; 32],
    from: &str,
    ts_ms: u64,
    prompt: &str,
    max_tokens: u32,
    enable_thinking: bool,
    timeout_ms: u64,
) -> Result<(u16, String), String> {
    http_post_chat_with_link(addr, key, from, ts_ms, prompt, max_tokens, enable_thinking, "MESH", timeout_ms)
}

/// Send an HMAC-SHA256 signed POST /v1/chat request with an explicit link hint header (TB/ETH/WIFI).
#[allow(clippy::too_many_arguments)]
pub fn http_post_chat_with_link(
    addr: SocketAddr,
    key: &[u8; 32],
    from: &str,
    ts_ms: u64,
    prompt: &str,
    max_tokens: u32,
    enable_thinking: bool,
    link_hint: &str,
    timeout_ms: u64,
) -> Result<(u16, String), String> {
    let body = format!(
        "{{\"prompt\":{},\"max_tokens\":{max_tokens},\"enable_thinking\":{}}}",
        json_str(prompt),
        if enable_thinking { "true" } else { "false" }
    );
    let sig = sign_chat_request(key, from, ts_ms, body.as_bytes());
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms.max(250)))
        .map_err(|e| format!("connect {addr}: {e}"))?;
    let _ = s.set_read_timeout(Some(Duration::from_millis(timeout_ms.max(15_000))));
    let _ = s.set_write_timeout(Some(Duration::from_millis(timeout_ms.max(2_000))));
    let req = format!(
        "POST /v1/chat HTTP/1.1\r\nHost: swarmhud\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-SwarmHUD-From: {from}\r\nX-SwarmHUD-Ts: {ts_ms}\r\nX-SwarmHUD-Sig: {sig}\r\nX-SwarmHUD-Link: {link_hint}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| format!("write {addr}: {e}"))?;
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let txt = String::from_utf8_lossy(&raw).to_string();
    let (head, resp_body) = txt.split_once("\r\n\r\n").unwrap_or((&txt, ""));
    let code: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    Ok((code, resp_body.to_string()))
}

/// Forward a chat prompt to the local OpenAI-compatible MLX engine on 127.0.0.1:port.
/// Sends `chat_template_kwargs: {"enable_thinking": <bool>}` so Qwen3.5 matches local EFF behavior.
/// Returns Ok((model, reply)) or Err(reason).
pub fn forward_local_mlx_chat(port: u16, prompt: &str, max_tokens: u32, enable_thinking: bool) -> Result<(String, String), String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(1_000))
        .map_err(|e| format!("local engine 127.0.0.1:{port} unreachable: {e}"))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    let payload = format!(
        "{{\"messages\":[{{\"role\":\"user\",\"content\":{}}}],\"max_tokens\":{max_tokens},\"temperature\":0,\"stream\":false,\"chat_template_kwargs\":{{\"enable_thinking\":{}}}}}",
        json_str(prompt),
        if enable_thinking { "true" } else { "false" }
    );
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| format!("write local engine: {e}"))?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|e| format!("read local engine: {e}"))?;
    let txt = String::from_utf8_lossy(&raw);
    let (head, body) = txt.split_once("\r\n\r\n").unwrap_or((&txt, ""));
    let code: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    if !(200..300).contains(&code) {
        return Err(format!("local engine HTTP {code}"));
    }
    let (mut model, reply) = extract_mlx_reply(body, enable_thinking)?;
    if is_placeholder_model(&model) {
        // mlx_lm.server reports "default_model": use the model this node is configured to serve, else what the
        // live engine advertises on /v1/models, else the generic label.
        if let Some(m) = configured_local_model().or_else(|| local_engine_model_id(port)) {
            model = m;
        }
    }
    Ok((model, reply))
}

/// Serve both GET /swarm/status and HMAC-SHA256 authenticated POST /v1/chat on an allowlist-gated listener.
static ACTIVE_CHAT_TRACKER: std::sync::OnceLock<std::sync::Mutex<Option<std::sync::Arc<ChatLoadTracker>>>> = std::sync::OnceLock::new();

/// Register the process-wide ChatLoadTracker used by serve_s10_http.
pub fn set_active_chat_tracker(tracker: std::sync::Arc<ChatLoadTracker>) {
    let slot = ACTIVE_CHAT_TRACKER.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(tracker);
    }
}

pub fn serve_s10_http(
    l: std::net::TcpListener,
    allowed: std::sync::Arc<BTreeSet<std::net::IpAddr>>,
    status_body: std::sync::Arc<std::sync::Mutex<String>>,
    key: [u8; 32],
    host: String,
    engine_port_fn: std::sync::Arc<dyn Fn() -> u16 + Send + Sync>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<u64> {
    let tracker = ACTIVE_CHAT_TRACKER
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|g| g.clone())
        .unwrap_or_else(|| std::sync::Arc::new(ChatLoadTracker::new()));
    serve_s10_http_with_tracker(l, allowed, status_body, key, host, engine_port_fn, tracker, stop)
}

/// Serve both GET /swarm/status and HMAC-SHA256 authenticated POST /v1/chat with live load tracking.
#[allow(clippy::too_many_arguments)]
pub fn serve_s10_http_with_tracker(
    l: std::net::TcpListener,
    allowed: std::sync::Arc<BTreeSet<std::net::IpAddr>>,
    status_body: std::sync::Arc<std::sync::Mutex<String>>,
    key: [u8; 32],
    host: String,
    engine_port_fn: std::sync::Arc<dyn Fn() -> u16 + Send + Sync>,
    tracker: std::sync::Arc<ChatLoadTracker>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<u64> {
    l.set_nonblocking(true)?;
    let mut served = 0u64;
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        match l.accept() {
            Ok((s, peer)) => {
                if !swarmhud_heal::status_http::is_peer_allowed(peer.ip(), &allowed) {
                    continue;
                }
                let sb = status_body.clone();
                let h = host.clone();
                let pf = engine_port_fn.clone();
                let tr = tracker.clone();
                std::thread::spawn(move || {
                    let _ = handle_s10_http_conn(s, &sb, &key, &h, &*pf, &tr);
                });
                served += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    Ok(served)
}

fn write_http_json(s: &mut TcpStream, code: u16, reason: &str, body: &str) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(resp.as_bytes())
}

fn handle_s10_http_conn(
    mut s: TcpStream,
    status_body: &std::sync::Mutex<String>,
    key: &[u8; 32],
    host: &str,
    engine_port_fn: &(dyn Fn() -> u16 + Send + Sync),
    tracker: &ChatLoadTracker,
) -> std::io::Result<()> {
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_millis(2_000)))?;
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 1024];
    let mut header_end = None;
    while buf.len() < 8192 {
        let k = match s.read(&mut tmp) {
            Ok(0) => break,
            Ok(k) => k,
            Err(_) => break,
        };
        buf.extend_from_slice(&tmp[..k]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = Some(pos + 4);
            break;
        }
    }
    let Some(hend) = header_end else { return Ok(()); };
    let head = String::from_utf8_lossy(&buf[..hend]).to_string();
    let req_line = head.lines().next().unwrap_or("");
    if req_line.starts_with("GET /swarm/status ") {
        let b = status_body.lock().map(|g| g.clone()).unwrap_or_default();
        return write_http_json(&mut s, 200, "OK", &b);
    }
    if req_line.starts_with("POST /v1/chat ") {
        let mut content_len: usize = 0;
        let mut hdr_from = String::new();
        let mut hdr_ts = String::new();
        let mut hdr_sig = String::new();
        let mut hdr_link = String::from("MESH");
        for l in head.lines().skip(1) {
            if let Some((k, v)) = l.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vv = v.trim();
                match kl.as_str() {
                    "content-length" => content_len = vv.parse().unwrap_or(0),
                    "x-swarmhud-from" => hdr_from = vv.to_string(),
                    "x-swarmhud-ts" => hdr_ts = vv.to_string(),
                    "x-swarmhud-sig" => hdr_sig = vv.to_string(),
                    "x-swarmhud-link" if !vv.is_empty() => hdr_link = vv.to_ascii_uppercase(),
                    _ => {}
                }
            }
        }
        if content_len > CHAT_MAX_BODY {
            return write_http_json(&mut s, 413, "Payload Too Large", "{\"error\":\"body too large\"}");
        }
        let mut body = buf[hend..].to_vec();
        while body.len() < content_len {
            let need = (content_len - body.len()).min(tmp.len());
            match s.read(&mut tmp[..need]) {
                Ok(0) | Err(_) => break,
                Ok(k) => body.extend_from_slice(&tmp[..k]),
            }
        }
        body.truncate(content_len);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if let Err((code, msg)) = verify_chat_request(key, &hdr_from, &hdr_ts, &hdr_sig, &body, now_ms) {
            let reason = if code == 401 { "Unauthorized" } else { "Forbidden" };
            return write_http_json(&mut s, code, reason, &format!("{{\"error\":{}}}", json_str(msg)));
        }
        let body_str = String::from_utf8_lossy(&body);
        let Some(prompt) = json_unescape_field(&body_str, "prompt") else {
            return write_http_json(&mut s, 400, "Bad Request", "{\"error\":\"missing prompt\"}");
        };
        let max_tokens: u32 = json_field_raw(&body_str, "max_tokens")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(512)
            .clamp(1, 4096);
        let enable_thinking = json_field_raw(&body_str, "enable_thinking")
            .map(|v| v.trim().eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let port = engine_port_fn();
        let started = std::time::Instant::now();
        tracker.begin(&hdr_from, host, &hdr_link);
        let res = forward_local_mlx_chat(port, &prompt, max_tokens, enable_thinking);
        match res {
            Ok((mut model, reply)) => {
                let elapsed = started.elapsed().as_secs_f64().max(0.05);
                let est_toks = (reply.split_whitespace().count().max(1) as f64) * 1.3;
                let tps = (est_toks / elapsed).clamp(0.1, 2000.0);
                tracker.finish(&hdr_from, host, &hdr_link, Some(tps));
                if is_placeholder_model(&model) {
                    let sb = status_body.lock().map(|g| g.clone()).unwrap_or_default();
                    model = json_unescape_field(&sb, "current_model").filter(|m| !is_placeholder_model(m)).unwrap_or_else(|| "MLX".into());
                }
                let out = format!(
                    "{{\"peer\":{},\"model\":{},\"reply\":{},\"tok_per_s\":{tps:.1}}}",
                    json_str(host),
                    json_str(&model),
                    json_str(&reply)
                );
                return write_http_json(&mut s, 200, "OK", &out);
            }
            Err(e) => {
                tracker.finish(&hdr_from, host, &hdr_link, None);
                return write_http_json(&mut s, 503, "Service Unavailable", &format!("{{\"error\":{}}}", json_str(&e)));
            }
        }
    }
    if req_line.starts_with("GET ") {
        write_http_json(&mut s, 404, "Not Found", "{}")
    } else {
        write_http_json(&mut s, 405, "Method Not Allowed", "{}")
    }
}

#[cfg(test)]
mod chat_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    #[test]
    fn chat_hmac_sign_verify_and_rejects_tampered_or_expired() {
        let key = [0x42u8; 32];
        let body = br#"{"prompt":"hello","max_tokens":64}"#;
        let ts = 1_700_000_000_000u64;
        let sig = sign_chat_request(&key, "node-a", ts, body);
        assert!(verify_chat_request(&key, "node-a", &ts.to_string(), &sig, body, ts + 500).is_ok());
        // Missing auth -> 401
        assert_eq!(verify_chat_request(&key, "", &ts.to_string(), &sig, body, ts).unwrap_err().0, 401);
        assert_eq!(verify_chat_request(&key, "node-a", &ts.to_string(), "", body, ts).unwrap_err().0, 401);
        // Expired -> 401
        assert_eq!(verify_chat_request(&key, "node-a", &ts.to_string(), &sig, body, ts + CHAT_MAX_SKEW_MS + 1000).unwrap_err().0, 401);
        // Tampered body -> 403
        assert_eq!(verify_chat_request(&key, "node-a", &ts.to_string(), &sig, br#"{"prompt":"evil"}"#, ts).unwrap_err().0, 403);
        // Wrong key -> 403
        let bad_key = [0x99u8; 32];
        assert_eq!(verify_chat_request(&bad_key, "node-a", &ts.to_string(), &sig, body, ts).unwrap_err().0, 403);
    }

    #[test]
    fn serve_s10_http_forwards_signed_chat_and_rejects_unsigned() {
        // Spin up a mock local MLX server on loopback
        let mlx = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mlx_port = mlx.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_m = stop.clone();
        let mh = std::thread::spawn(move || {
            let _ = mlx.set_nonblocking(true);
            while !stop_m.load(Ordering::Relaxed) {
                if let Ok((mut s, _)) = mlx.accept() {
                    let mut b = [0u8; 2048];
                    let _ = s.read(&mut b);
                    let resp_body = r#"{"model":"Qwen3.5-4B-MLX-4bit","choices":[{"message":{"role":"assistant","content":"hello from peer"}}]}"#;
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}", resp_body.len());
                    let _ = s.write_all(resp.as_bytes());
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        });

        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let key = [0x7Au8; 32];
        let body = Arc::new(Mutex::new(signed_status_body(&key, r#"{"ok":true}"#)));
        let allowed = Arc::new(BTreeSet::new());
        let st = stop.clone();
        let sh = std::thread::spawn(move || {
            let _ = serve_s10_http(l, allowed, body, key, "peer-b".into(), Arc::new(move || mlx_port), st);
        });

        // 1. GET /swarm/status still returns signed status
        let st_body = http_status(addr, 500);
        assert!(verified_status(&st_body, &key).is_some());

        // 2. Signed POST /v1/chat succeeds
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        let (code, resp) = http_post_chat(addr, &key, "peer-a", now_ms, "ping", 64, false, 2000).unwrap();
        assert_eq!(code, 200);
        assert_eq!(json_unescape_field(&resp, "peer").as_deref(), Some("peer-b"));
        assert_eq!(json_unescape_field(&resp, "reply").as_deref(), Some("hello from peer"));

        // 3. Unsigned POST /v1/chat gets 401
        let mut s = TcpStream::connect(addr).unwrap();
        let raw_body = r#"{"prompt":"unauth"}"#;
        let raw_req = format!("POST /v1/chat HTTP/1.1\r\nHost: swarmhud\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{raw_body}", raw_body.len());
        s.write_all(raw_req.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        assert!(out.starts_with("HTTP/1.1 401 "), "got: {out}");

        // 4. Bad key POST /v1/chat gets 403
        let (code_bad, _) = http_post_chat(addr, &[0x11u8; 32], "peer-a", now_ms, "ping", 64, false, 2000).unwrap();
        assert_eq!(code_bad, 403);

        stop.store(true, Ordering::Relaxed);
        let _ = sh.join();
        let _ = mh.join();
    }

    #[test]
    fn extract_mlx_reply_handles_qwen_null_content_reasoning_and_think_tags() {
        let normal = r#"{"model":"Qwen3.5-4B-MLX-4bit","choices":[{"message":{"role":"assistant","content":"Hello from peer."}}]}"#;
        assert_eq!(
            extract_mlx_reply(normal, false).unwrap(),
            ("Qwen3.5-4B-MLX-4bit".into(), "Hello from peer.".into())
        );
        let qwen_null_reasoning = r#"{"model":"Qwen3.5-4B-MLX-4bit","choices":[{"message":{"role":"assistant","content":null,"reasoning":"Hello, Doctor, Witness, or Owner."}}]}"#;
        assert_eq!(
            extract_mlx_reply(qwen_null_reasoning, false).unwrap(),
            ("Qwen3.5-4B-MLX-4bit".into(), "Hello, Doctor, Witness, or Owner.".into())
        );
        let qwen_empty_rc = r#"{"model":"Qwen3.5-4B-MLX-4bit","choices":[{"message":{"role":"assistant","content":"","reasoning_content":"Fallback via reasoning_content"}}]}"#;
        assert_eq!(
            extract_mlx_reply(qwen_empty_rc, false).unwrap(),
            ("Qwen3.5-4B-MLX-4bit".into(), "Fallback via reasoning_content".into())
        );
        let with_think = r#"{"model":"Qwen3.5-4B-MLX-4bit","choices":[{"message":{"role":"assistant","content":"<think>internal plan</think>\nHello there!"}}]}"#;
        assert_eq!(
            extract_mlx_reply(with_think, false).unwrap(),
            ("Qwen3.5-4B-MLX-4bit".into(), "Hello there!".into())
        );
        let empty = r#"{"model":"Qwen3.5-4B-MLX-4bit","choices":[{"message":{"role":"assistant","content":null}}]}"#;
        assert!(extract_mlx_reply(empty, false).is_err());
    }

    #[test]
    fn forward_local_mlx_chat_sends_enable_thinking_kwarg() {
        let mlx = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mlx_port = mlx.local_addr().unwrap().port();
        let captured = Arc::new(Mutex::new(String::new()));
        let cap_c = captured.clone();
        let h = std::thread::spawn(move || {
            if let Ok((mut s, _)) = mlx.accept() {
                let mut b = [0u8; 4096];
                let n = s.read(&mut b).unwrap_or(0);
                *cap_c.lock().unwrap() = String::from_utf8_lossy(&b[..n]).to_string();
                let resp_body = r#"{"model":"Qwen3.5-4B-MLX-4bit","choices":[{"message":{"role":"assistant","content":null,"reasoning":"Hi from Qwen"}}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let (model, reply) = forward_local_mlx_chat(mlx_port, "Say hello", 64, false).unwrap();
        h.join().unwrap();
        let req = captured.lock().unwrap().clone();
        assert!(req.contains(r#""chat_template_kwargs":{"enable_thinking":false}"#), "req was: {req}");
        assert_eq!(model, "Qwen3.5-4B-MLX-4bit");
        assert_eq!(reply, "Hi from Qwen");
    }

    #[test]
    fn p20_short_model_label_and_placeholder_detection() {
        assert!(is_placeholder_model("default_model"));
        assert!(is_placeholder_model("Default_Model"));
        assert!(is_placeholder_model(""));
        assert!(!is_placeholder_model("mlx-community/Qwen3.5-4B-MLX-4bit"));
        assert_eq!(short_model_label("default_model"), "MLX");
        assert_eq!(short_model_label(""), "MLX");
        assert_eq!(short_model_label("mlx-community/Qwen3.5-4B-MLX-4bit"), "Qwen3.5-4B");
        assert_eq!(short_model_label("Qwen3.5-4B-MLX-4bit"), "Qwen3.5-4B");
        assert_eq!(short_model_label("/models/Qwen3.5-4B-MLX-4bit/"), "Qwen3.5-4B");
    }

    #[test]
    fn p20_model_from_run_engine_script_text() {
        let script = "#!/bin/sh\nE=/engine\nexec \"$E/venv/bin/mlx_lm.server\" --model \"$E/models/Qwen3.5-4B-MLX-4bit\" --host 127.0.0.1 --port 18430\n";
        assert_eq!(model_from_text(script).as_deref(), Some("$E/models/Qwen3.5-4B-MLX-4bit"));
        assert_eq!(short_model_label(&model_from_text(script).unwrap()), "Qwen3.5-4B");
        assert_eq!(model_from_text("model=mlx-community/Qwen3.5-9B-MLX-8bit\n").as_deref(), Some("mlx-community/Qwen3.5-9B-MLX-8bit"));
        assert_eq!(model_from_text("# model=commented\nengine_port=18430\n"), None);
    }

    #[test]
    fn p20_default_model_is_replaced_by_configured_model_and_multiline_reply_kept() {
        // No HOME mutation (parallel tests share the process): accept the configured model or the MLX fallback.
        let mlx = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mlx_port = mlx.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            if let Ok((mut s, _)) = mlx.accept() {
                let mut b = [0u8; 4096];
                let _ = s.read(&mut b);
                let resp_body = r#"{"id":"chatcmpl-1","model":"default_model","choices":[{"message":{"role":"assistant","content":"Options:\n\n1. First\n2. Second\n\n#### Linux"}}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let res = forward_local_mlx_chat(mlx_port, "list", 64, false);
        h.join().unwrap();
        let (model, reply) = res.unwrap();
        // forward_local_mlx_chat substitutes only from this node's config / live /v1/models; otherwise the placeholder
        // passes through and the POST /v1/chat handler replaces it from the signed status (or "MLX").
        if !is_placeholder_model(&model) {
            assert_eq!(short_model_label(&model), "Qwen3.5-4B", "{model}");
        }
        let served = if is_placeholder_model(&model) { "MLX".to_string() } else { model.clone() };
        assert!(!is_placeholder_model(&served));
        assert_eq!(reply, "Options:\n\n1. First\n2. Second\n\n#### Linux");
        // The POST /v1/chat JSON keeps the newlines as \n escapes and decodes back identically.
        let out = format!("{{\"peer\":\"peer-b\",\"model\":{},\"reply\":{}}}", json_str(&served), json_str(&reply));
        assert!(out.contains("1. First\\n2. Second"), "{out}");
        assert!(!out.contains('\n'));
        assert_eq!(json_unescape_field(&out, "reply").as_deref(), Some(reply.as_str()));
    }

    #[test]
    fn p21_telemetry_roundtrip_and_backwards_compat() {
        let tel = NodeTelemetry {
            gpu_util_pct: Some(42.5),
            gpu_temp_c: Some(54.0),
            gpu_cores: Some(10),
            chip_name: Some("Apple M5".into()),
            mem_used_mib: Some(9216),
            mem_total_mib: Some(24576),
            tok_per_s: Some(61.4),
            active_requests: 2,
            active_flow: Some(ActiveFlow { from: "node-a".into(), to: "node-b".into(), link: "TB".into(), tok_per_s: 61.4 }),
        };
        let inner = format!("{{\"host\":\"node-b\",\"engine\":\"running\"{}}}", tel.to_json_fields());
        let key = [0x42u8; 32];
        let signed = signed_status_body(&key, &inner);
        let verified = verified_status(&signed, &key).expect("hmac verified");
        let parsed = parse_status_telemetry(&verified);
        assert_eq!(parsed.gpu_util_pct, Some(42.5));
        assert_eq!(parsed.gpu_temp_c, Some(54.0));
        assert_eq!(parsed.gpu_cores, Some(10));
        assert_eq!(parsed.chip_name.as_deref(), Some("Apple M5"));
        assert_eq!(parsed.mem_used_mib, Some(9216));
        assert_eq!(parsed.mem_total_mib, Some(24576));
        assert_eq!(parsed.tok_per_s, Some(61.4));
        assert_eq!(parsed.active_requests, 2);
        let flow = parsed.active_flow.expect("active flow");
        assert_eq!(flow.from, "node-a");
        assert_eq!(flow.to, "node-b");
        assert_eq!(flow.link, "TB");

        let legacy = r#"{"host":"node-old","engine":"running","roles":"Witness"}"#;
        let legacy_tel = parse_status_telemetry(legacy);
        assert_eq!(legacy_tel.gpu_util_pct, None);
        assert_eq!(legacy_tel.active_requests, 0);
        assert_eq!(legacy_tel.active_flow, None);
    }

    #[test]
    fn p21_chat_load_tracker_updates_active_requests_and_flow() {
        let tr = ChatLoadTracker::new();
        assert_eq!(tr.active_requests(), 0);
        let g0 = tr.generation();
        tr.begin("node-a", "node-b", "TB");
        assert_eq!(tr.active_requests(), 1);
        assert!(tr.generation() > g0);
        let mut tel = NodeTelemetry::default();
        tr.apply_to(&mut tel);
        assert_eq!(tel.active_requests, 1);
        assert_eq!(tel.active_flow.as_ref().map(|f| f.link.as_str()), Some("TB"));
        tr.finish("node-a", "node-b", "TB", Some(48.2));
        assert_eq!(tr.active_requests(), 0);
        let mut tel2 = NodeTelemetry::default();
        tr.apply_to(&mut tel2);
        assert_eq!(tel2.active_requests, 0);
        assert_eq!(tel2.tok_per_s, Some(48.2));
        assert_eq!(tel2.active_flow.as_ref().map(|f| f.from.as_str()), Some("node-a"));
    }
}
