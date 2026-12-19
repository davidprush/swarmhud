//! SwarmHUD wire and log formats.
//!
//! Type definitions are a port of the fixed schemas in llm.asm
//! `00-engine/baremetal/swarm/{codec,messages,http,beacon,repair,cinema_view}.inc`
//! (branch alesha-pro/baremetal-swarm, MIT, Copyright (c) 2026 Alexey Fateev).
//! Field names, field order, enum spellings and log strings are kept byte-for-byte.
//! This crate has no dependencies and does no I/O.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt;

pub mod beacon;
pub mod net;
pub mod rpc;
pub mod serial;

/// UDP beacon port (beacon.inc `SW_PORT`).
pub const BEACON_PORT: u16 = 41435;
/// HTTP port each node serves the swarm routes on (http.inc).
pub const HTTP_PORT: u16 = 8080;
/// Swarm subnet prefix on the Thunderbolt Bridge (node N = prefix.(10+N); S1 screenshot: node 01 = 10.77.0.11).
pub const SWARM_SUBNET: &str = "10.77.0";
/// Swarm IP of node N (configuration, not a reading).
pub fn swarm_ip(node: u8) -> String { format!("{SWARM_SUBNET}.{}", 10 + node as u32) }
/// Largest JSON body the codec accepts (codec.inc `sw_json_done`: 768 bytes).
pub const MAX_BODY: usize = 768;
/// Number of tps_bar inputs a self-test covers (0..=2500).
pub const SELFTEST_INPUTS: u32 = 2501;

/// Swarm HTTP routes (http.inc `sw_paths`).
pub mod paths {
    /// Node status.
    pub const STATUS: &str = "/swarm/status";
    /// Message inbox.
    pub const MSG: &str = "/swarm/msg";
    /// Fault report.
    pub const FAULT: &str = "/swarm/fault";
    /// Patch submission.
    pub const PATCH: &str = "/swarm/patch";
}

/// HTTP header names and signature domain tags (http.inc).
pub mod headers {
    /// Pair header: src/dst/boot ids/counter.
    pub const X_SWARM: &str = "X-Swarm";
    /// HMAC-SHA256 header.
    pub const X_SWARM_AUTH: &str = "X-Swarm-Auth";
    /// Canonical request signing tag.
    pub const SIGN_REQUEST: &str = "SWM1-Q";
    /// Canonical response signing tag.
    pub const SIGN_RESPONSE: &str = "SWM1-R";
}

macro_rules! cell_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum $name { $($(#[$vm])* $v),+ }
        impl $name {
            /// All values in table order (index = wire index).
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            /// Wire spelling.
            pub fn as_str(self) -> &'static str { match self { $($name::$v => $s),+ } }
            /// Parse the wire spelling.
            pub fn parse(s: &str) -> Option<Self> { match s { $($s => Some($name::$v),)+ _ => None } }
            /// Zero-based table index.
            pub fn index(self) -> u8 { self as u8 }
            /// From a zero-based table index.
            pub fn from_index(i: u8) -> Option<Self> { Self::ALL.get(i as usize).copied() }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
        }
    };
}

cell_enum!(
    /// Node roles (codec.inc `sw_roles`). Node id N has role index N.
    Role { 
        /// Single node.
        Local = "local",
        /// Node 1.
        Doctor = "doctor",
        /// Node 2.
        Witness = "witness",
        /// Node 3.
        Owner = "owner" }
);
cell_enum!(
    /// Node health states (codec.inc `sw_states`).
    Health { 
        /// Booting.
        Boot = "BOOT",
        /// Healthy.
        Healthy = "HEALTHY",
        /// Fault detected.
        Fault = "FAULT",
        /// Patch in progress.
        Patching = "PATCHING",
        /// Healed after a patch.
        Healed = "HEALED",
        /// Repair failed.
        Failed = "FAILED",
        /// Draining.
        Drain = "DRAIN" }
);
cell_enum!(
    /// Message kinds (codec.inc `sw_kinds`).
    Kind { 
        /// Question.
        Ask = "ask",
        /// Answer.
        Reply = "reply",
        /// Note.
        Note = "note",
        /// Distress call with fault source and vectors.
        Sos = "sos",
        /// Test result.
        Result = "result",
        /// Patch proposal.
        Patch = "patch",
        /// Fault notice.
        Fault = "fault",
        /// Status.
        Status = "status" }
);

/// Peer states tracked from beacons (beacon.inc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BeaconState {
    /// Beacon seen recently.
    Seen = 1,
    /// Beacon late.
    Stale = 2,
    /// Beacon missing.
    Offline = 3,
    /// Peer rebooted; must rejoin.
    RejoinRequired = 4,
}

/// A swarm message body (messages.inc). The JSON form is fixed-order:
/// `{"v":1,"from":F,"to":T,"id":I,"reply_to":R,"incident":N,"kind":"K","hops":H,"text_hex":"..."}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwarmMsg {
    /// Sender node id (1..=3).
    pub from: u8,
    /// Receiver node id (1..=3).
    pub to: u8,
    /// Message id, unique per sender.
    pub id: u64,
    /// Id this replies to, or 0.
    pub reply_to: u64,
    /// Incident number, or 0.
    pub incident: u64,
    /// Message kind.
    pub kind: Kind,
    /// Forward count.
    pub hops: u8,
    /// UTF-8 text (hex-encoded on the wire).
    pub text: Vec<u8>,
}

/// Why a body was refused by the fixed-schema parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Body longer than [MAX_BODY].
    Oversize,
    /// A literal did not match at byte offset.
    Expected(&'static str, usize),
    /// Bad or overflowing number.
    Number(usize),
    /// Unknown enum spelling.
    Enum(usize),
    /// Bad hex text.
    Hex(usize),
    /// Text is not valid UTF-8.
    Utf8,
    /// Trailing bytes after the closing brace.
    Trailing(usize),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for ParseError {}

fn hex_lower(bytes: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(D[(b >> 4) as usize] as char);
        s.push(D[(b & 15) as usize] as char);
    }
    s
}

struct Cur<'a> { b: &'a [u8], i: usize }
impl<'a> Cur<'a> {
    fn expect(&mut self, lit: &'static str) -> Result<(), ParseError> {
        if self.b[self.i..].starts_with(lit.as_bytes()) { self.i += lit.len(); Ok(()) } else { Err(ParseError::Expected(lit, self.i)) }
    }
    fn num(&mut self, max: u64) -> Result<u64, ParseError> {
        let start = self.i;
        let mut v: u64 = 0;
        while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
            v = v.checked_mul(10).and_then(|v| v.checked_add((self.b[self.i] - b'0') as u64)).ok_or(ParseError::Number(start))?;
            self.i += 1;
            // codec.inc stops after a leading zero: "0" is a complete number.
            if v == 0 { break; }
        }
        if self.i == start || v > max { return Err(ParseError::Number(start)); }
        Ok(v)
    }
    fn until_quote(&mut self) -> &'a [u8] {
        let s = self.i;
        while self.i < self.b.len() && self.b[self.i] != b'"' { self.i += 1; }
        &self.b[s..self.i]
    }
}

impl SwarmMsg {
    /// Canonical body, byte-identical to messages.inc output.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"v\":1,\"from\":{},\"to\":{},\"id\":{},\"reply_to\":{},\"incident\":{},\"kind\":\"{}\",\"hops\":{},\"text_hex\":\"{}\"}}",
            self.from, self.to, self.id, self.reply_to, self.incident, self.kind, self.hops, hex_lower(&self.text)
        )
    }

    /// Strict fixed-schema parse (no whitespace, fixed key order, lowercase hex), as messages.inc.
    pub fn parse(body: &[u8]) -> Result<Self, ParseError> {
        if body.len() > MAX_BODY { return Err(ParseError::Oversize); }
        let mut c = Cur { b: body, i: 0 };
        c.expect("{\"v\":1,\"from\":")?;
        let from = c.num(255)? as u8;
        c.expect(",\"to\":")?;
        let to = c.num(255)? as u8;
        c.expect(",\"id\":")?;
        let id = c.num(u64::MAX)?;
        c.expect(",\"reply_to\":")?;
        let reply_to = c.num(u64::MAX)?;
        c.expect(",\"incident\":")?;
        let incident = c.num(u64::MAX)?;
        c.expect(",\"kind\":\"")?;
        let kpos = c.i;
        let kind = std::str::from_utf8(c.until_quote()).ok().and_then(Kind::parse).ok_or(ParseError::Enum(kpos))?;
        c.expect("\",\"hops\":")?;
        let hops = c.num(255)? as u8;
        c.expect(",\"text_hex\":\"")?;
        let hpos = c.i;
        let hex = c.until_quote();
        if hex.len() % 2 != 0 { return Err(ParseError::Hex(hpos)); }
        let mut text = Vec::with_capacity(hex.len() / 2);
        for pair in hex.chunks(2) {
            let h = |x: u8| match x { b'0'..=b'9' => Some(x - b'0'), b'a'..=b'f' => Some(x - b'a' + 10), _ => None };
            match (h(pair[0]), h(pair[1])) { (Some(a), Some(b)) => text.push(a << 4 | b), _ => return Err(ParseError::Hex(hpos)) }
        }
        std::str::from_utf8(&text).map_err(|_| ParseError::Utf8)?;
        c.expect("\"}")?;
        if c.i != body.len() { return Err(ParseError::Trailing(c.i)); }
        Ok(SwarmMsg { from, to, id, reply_to, incident, kind, hops, text })
    }
}

/// The leading, always-present part of a node status body (messages.inc `schema`):
/// `{"v":1,"id":N,"role":"R","health":"H","fault_code":C, ...`.
/// The hardware fields that follow are defined in S4.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusHead {
    /// Node id; must equal the role index.
    pub id: u8,
    /// Role.
    pub role: Role,
    /// Health.
    pub health: Health,
    /// Fault code (0..=65535).
    pub fault_code: u16,
}
impl StatusHead {
    /// JSON prefix up to and including fault_code.
    pub fn json_prefix(&self) -> String {
        format!("{{\"v\":1,\"id\":{},\"role\":\"{}\",\"health\":\"{}\",\"fault_code\":{}", self.id, self.role, self.health, self.fault_code)
    }
}

/// The five diagnostic vectors sent with an SOS (repair.inc): (input tps10, expected pct, staged-bug pct).
pub const DIAG_VECTORS: [(u32, u32, u32); 5] = [(0, 0, 0), (25, 1, 0), (1250, 50, 0), (2499, 99, 0), (2500, 100, 100)];

/// Fault report served at GET /swarm/fault (repair.inc), in wire field order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaultReport {
    /// Incident number.
    pub incident: u64,
    /// Health state (FAULT while open).
    pub state: Health,
    /// Fault code, e.g. 101.
    pub fault_code: u16,
    /// Slot name, "tps_bar".
    pub slot: String,
    /// Generation of the active bank.
    pub base_gen: u32,
    /// CRC32 of the active bank.
    pub base_crc: u32,
    /// SHA-256 of the active bank, hex.
    pub base_sha: String,
    /// Slot source text.
    pub source: String,
    /// Live sample (input, expected, got).
    pub live: (u32, u32, u32),
    /// Attempt count (max 3).
    pub attempt: u8,
    /// Inputs tested so far.
    pub tested: u32,
    /// Reverse pass result.
    pub reverse_ok: bool,
    /// Last error, if any.
    pub last_error: Option<String>,
}
impl FaultReport {
    /// Canonical JSON (string escaping limited to \\ and \").
    pub fn to_json(&self) -> String {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let vectors: Vec<String> = DIAG_VECTORS.iter().map(|(a, b, c)| format!("[{a},{b},{c}]")).collect();
        format!(
            "{{\"v\":1,\"incident\":{},\"state\":\"{}\",\"fault_code\":{},\"slot\":\"{}\",\"base_gen\":{},\"base_crc\":\"{}\",\"base_sha\":\"{}\",\"source\":\"{}\",\"unit\":\"tps10\",\"full\":2500,\"max_pct\":100,\"round\":\"floor\",\"vectors\":[{}],\"live\":[{},{},{}],\"attempt\":{},\"tested\":{},\"reverse_ok\":{},\"last_error\":{}}}",
            self.incident, self.state, self.fault_code, esc(&self.slot), self.base_gen, crc_text(self.base_crc), esc(&self.base_sha), esc(&self.source),
            vectors.join(","), self.live.0, self.live.1, self.live.2, self.attempt, self.tested, self.reverse_ok,
            match &self.last_error { Some(e) => format!("\"{}\"", esc(e)), None => "null".into() }
        )
    }
}

/// CRC32 as 8 lowercase hex digits (codec.inc `sw_crc_text`, big-endian).
pub fn crc_text(crc: u32) -> String { format!("{crc:08x}") }

/// Chat/log line formats from cinema_view.inc. Each returns one line without the newline.
pub mod log {
    use super::{crc_text, Kind, SELFTEST_INPUTS};
    /// `[RX <- Node N] HMAC OK`, `[RX SOS <- Node N] HMAC OK`, `[RX PATCH <- Node N] HMAC OK`.
    pub fn rx_hmac_ok(kind: Kind, node: u8) -> String {
        let k = match kind { Kind::Sos => "SOS ", Kind::Patch => "PATCH ", _ => "" };
        format!("[RX {k}<- Node {node}] HMAC OK")
    }
    /// `Node N> ` speaker prefix.
    pub fn node_prefix(node: u8) -> String { format!("Node {node}> ") }
    /// `Swarm> FAULT / TPS GRAPH`.
    pub const FAULT_BANNER: &str = "Swarm> FAULT / TPS GRAPH";
    /// `N / 2501 inputs failed`.
    pub fn inputs_failed(n: u32) -> String { format!("{n} / {SELFTEST_INPUTS} inputs failed") }
    /// Patching banner (the Tiny C slot becomes the WASM slot on macOS).
    pub const PATCHING_BANNER: &str = "Swarm> PATCHING / Tiny C / Bank B";
    /// `FORWARD n/2501 PASS`.
    pub fn forward_pass(n: u32) -> String { format!("FORWARD {n}/{SELFTEST_INPUTS} PASS") }
    /// `REVERSE n/2501 PASS`.
    pub fn reverse_pass(n: u32) -> String { format!("REVERSE {n}/{SELFTEST_INPUTS} PASS") }
    /// `Bank A -> Bank B  |  RAM`.
    pub const BANK_SWAP: &str = "Bank A -> Bank B  |  RAM";
    /// `CRC32 old -> new`.
    pub fn crc_change(old: u32, new: u32) -> String { format!("CRC32 {} -> {}", crc_text(old), crc_text(new)) }
    /// `Swarm> HEALED / GRAPH LIVE`.
    pub const HEALED_BANNER: &str = "Swarm> HEALED / GRAPH LIVE";
    /// `[VERIFIED] GET /swarm/status`.
    pub const VERIFIED: &str = "[VERIFIED] GET /swarm/status";
    /// `Node 3 / GEN g / CRC32 c`.
    pub fn verified_detail(node: u8, gen: u32, crc: u32) -> String { format!("Node {node} / GEN {gen} / CRC32 {}", crc_text(crc)) }
    /// `Live throughput bar: p%`.
    pub fn throughput_bar(pct: u32) -> String { format!("Live throughput bar: {pct}%") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SwarmMsg {
        SwarmMsg { from: 3, to: 1, id: 7, reply_to: 0, incident: 1, kind: Kind::Sos, hops: 0, text: b"tps_bar".to_vec() }
    }

    #[test]
    fn msg_json_is_fixed_order() {
        assert_eq!(sample().to_json(), r#"{"v":1,"from":3,"to":1,"id":7,"reply_to":0,"incident":1,"kind":"sos","hops":0,"text_hex":"7470735f626172"}"#);
    }
    #[test]
    fn msg_roundtrip() {
        let m = sample();
        assert_eq!(SwarmMsg::parse(m.to_json().as_bytes()).unwrap(), m);
    }
    #[test]
    fn msg_rejects_bad_input() {
        let j = sample().to_json();
        assert!(SwarmMsg::parse(j.replace("\"sos\"", "\"SOS\"").as_bytes()).is_err());
        assert!(SwarmMsg::parse(j.replace("7470", "7G70").as_bytes()).is_err());
        assert!(SwarmMsg::parse(format!("{j} ").as_bytes()).is_err());
        assert!(SwarmMsg::parse(j.replace("\"id\":7", "\"id\":07").as_bytes()).is_err());
        assert!(SwarmMsg::parse(&vec![b'{'; MAX_BODY + 1]).is_err());
    }
    #[test]
    fn enums_match_codec_tables() {
        let roles: Vec<_> = Role::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(roles, ["local", "doctor", "witness", "owner"]);
        let states: Vec<_> = Health::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(states, ["BOOT", "HEALTHY", "FAULT", "PATCHING", "HEALED", "FAILED", "DRAIN"]);
        let kinds: Vec<_> = Kind::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(kinds, ["ask", "reply", "note", "sos", "result", "patch", "fault", "status"]);
        assert_eq!(Role::from_index(3), Some(Role::Owner));
    }
    #[test]
    fn log_lines_match_cinema_view() {
        assert_eq!(log::rx_hmac_ok(Kind::Sos, 3), "[RX SOS <- Node 3] HMAC OK");
        assert_eq!(log::rx_hmac_ok(Kind::Note, 2), "[RX <- Node 2] HMAC OK");
        assert_eq!(log::inputs_failed(2475), "2475 / 2501 inputs failed");
        assert_eq!(log::crc_change(0xc88fa686, 0x0fb6e337), "CRC32 c88fa686 -> 0fb6e337");
        assert_eq!(log::verified_detail(3, 2, 0x0fb6e337), "Node 3 / GEN 2 / CRC32 0fb6e337");
    }
    #[test]
    fn fault_report_shape() {
        let f = FaultReport { incident: 1, state: Health::Fault, fault_code: 101, slot: "tps_bar".into(), base_gen: 1, base_crc: 0xc88fa686,
            base_sha: "...".into(), source: "int main(int x) { return x / 2500 * 100; }".into(), live: (1250, 50, 0), attempt: 0, tested: 0,
            reverse_ok: false, last_error: None };
        assert_eq!(f.to_json(), r#"{"v":1,"incident":1,"state":"FAULT","fault_code":101,"slot":"tps_bar","base_gen":1,"base_crc":"c88fa686","base_sha":"...","source":"int main(int x) { return x / 2500 * 100; }","unit":"tps10","full":2500,"max_pct":100,"round":"floor","vectors":[[0,0,0],[25,1,0],[1250,50,0],[2499,99,0],[2500,100,100]],"live":[1250,50,0],"attempt":0,"tested":0,"reverse_ok":false,"last_error":null}"#);
    }
    #[test]
    fn status_prefix() {
        let s = StatusHead { id: 1, role: Role::Doctor, health: Health::Healthy, fault_code: 0 };
        assert_eq!(s.json_prefix(), r#"{"v":1,"id":1,"role":"doctor","health":"HEALTHY","fault_code":0"#);
    }
}
