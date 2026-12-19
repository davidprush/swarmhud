//! Node log lines in the upstream formats.
//!
//! Serial (COM1) lines, swarm/sim.inc and tests/swarm_ci.py (commit 70add6f8):
//!   "SW READY `<pci vendor:device>` `<node>`"  (upstream device is the e1000, "8086:100E")
//!   "SW OFFLINE"
//!   "SW STAT" followed by 32 space-separated unsigned decimals in the FIELDS order of swarm_ci.py / wire.py:
//!   ms dd frames bad overflow busy residual rechecks peak max_gap probes last missing accepted rejected skipped
//!   rendered stale_age offline_age stack records tcbs p99, then s/t/q for nodes 1..3 (peer state byte, last beacon
//!   time in ms, last beacon sequence; sim.inc sw_stats).
//! Cinema transcript lines, swarm/cinema_view.inc:
//!   "[RX <- Node N] HMAC OK", "[RX SOS <- Node N] HMAC OK", "[RX PATCH <- Node N] HMAC OK",
//!   "[TX SOS -> NODE 01] HMAC-SHA256", "[TX PATCH -> NODE 03] HMAC-SHA256".

use crate::Kind;
use std::fmt;

/// SW STAT field names, in order (swarm_ci.py FIELDS).
pub const STAT_FIELDS: [&str; 32] = [
    "ms", "dd", "frames", "bad", "overflow", "busy", "residual", "rechecks", "peak", "max_gap", "probes", "last",
    "missing", "accepted", "rejected", "skipped", "rendered", "stale_age", "offline_age", "stack", "records", "tcbs",
    "p99", "s1", "t1", "q1", "s2", "t2", "q2", "s3", "t3", "q3",
];

/// "SW READY `<dev>` `<node>`".
pub fn ready_line(dev: &str, node: u8) -> String { format!("SW READY {dev} {node}") }
/// "SW OFFLINE".
pub const OFFLINE: &str = "SW OFFLINE";

/// One SW STAT row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwStat {
    /// Values in [STAT_FIELDS] order.
    pub values: [u64; 32],
}

/// A SW STAT line that does not parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatError;

impl fmt::Display for StatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("not a SW STAT line with 32 values") }
}
impl std::error::Error for StatError {}

impl SwStat {
    fn index(name: &str) -> usize { STAT_FIELDS.iter().position(|f| *f == name).unwrap_or_else(|| panic!("unknown SW STAT field {name}")) }
    /// Value of a named field (panics on an unknown name: field names are compile-time constants).
    pub fn get(&self, name: &str) -> u64 { self.values[Self::index(name)] }
    /// Set a named field.
    pub fn set(&mut self, name: &str, v: u64) { self.values[Self::index(name)] = v; }
    /// The line, without the newline.
    pub fn line(&self) -> String {
        let mut s = String::from("SW STAT");
        for v in self.values { s.push(' '); s.push_str(&v.to_string()); }
        s
    }
    /// Parse the part after "SW STAT " anywhere in the line (swarm_ci.py: `line.split(b'SW STAT ')[1]`).
    pub fn parse(line: &str) -> Result<SwStat, StatError> {
        let rest = line.split_once("SW STAT ").ok_or(StatError)?.1;
        let mut values = [0u64; 32];
        let mut n = 0;
        for w in rest.split_ascii_whitespace() {
            if n == 32 { return Err(StatError); }
            values[n] = w.parse().map_err(|_| StatError)?;
            n += 1;
        }
        if n != 32 { return Err(StatError); }
        Ok(SwStat { values })
    }
}

/// "[TX SOS -> NODE 01] HMAC-SHA256" (cinema_view.inc). Upstream prints TX lines for SOS and PATCH only; other
/// kinds use the same pattern with the kind name in upper case.
pub fn tx_hmac(kind: Kind, dst: u8) -> String { format!("[TX {} -> NODE {dst:02}] HMAC-SHA256", kind.as_str().to_ascii_uppercase()) }

/// A parsed cinema RX/TX line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cinema {
    /// Verified incoming message from node (kind Sos / Patch, or None for the plain form).
    Rx(Option<Kind>, u8),
    /// Signed outgoing message to node.
    Tx(Kind, u8),
}

/// Parse "[RX ... <- Node N] HMAC OK" or "[TX K -> NODE NN] HMAC-SHA256".
pub fn parse_cinema(line: &str) -> Option<Cinema> {
    if let Some(r) = line.strip_prefix("[RX ").and_then(|r| r.strip_suffix("] HMAC OK")) {
        let (k, n) = r.split_once("<- Node ")?;
        let kind = match k { "" => None, "SOS " => Some(Kind::Sos), "PATCH " => Some(Kind::Patch), _ => return None };
        return Some(Cinema::Rx(kind, n.parse().ok()?));
    }
    let r = line.strip_prefix("[TX ")?.strip_suffix("] HMAC-SHA256")?;
    let (k, n) = r.split_once(" -> NODE ")?;
    if n.len() != 2 { return None; }
    Some(Cinema::Tx(Kind::parse(&k.to_ascii_lowercase())?, n.parse().ok()?))
}
