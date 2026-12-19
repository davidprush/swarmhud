//! Discovery and transport: the S1 link-choice policy, plus (S4) signed messaging over one link: link (length-prefixed
//! Ethernet frames over a local Unix-domain switch) and node (beacons, SWM1-Q/R messages, replay protection).
//!
//! S5 adds multi-link failover ([multilink]) and S5b read-only interface discovery ([discover]). The S8 real-socket
//! node (UDP over IPv4, one socket per link and peer) is swarmhud-heal's swarmhud-s8-net and reuses these frames and
//! the S5 selector; [Transport] over the Thunderbolt Bridge, Ethernet and Wi-Fi of the real fleet is the fleet stage.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt;

pub mod discover;
pub mod link;
pub mod multilink;
pub mod node;
pub mod simkit;
pub mod switch;

/// Key file text for the simulations ("run `<hex>`", "beacon `<hex>`", "pair-a-b `<hex>`" lines).
pub fn keys_hex(k: &swarmhud_signing::SwarmKeys) -> String {
    use swarmhud_signing::sha::hex;
    let p = |a, b| swarmhud_signing::keys::pair_index(a, b).map(|i| hex(&k.pairs[i])).unwrap_or_default();
    format!("run {}\nbeacon {}\npair-1-2 {}\npair-1-3 {}\npair-2-3 {}\n", hex(&k.run), hex(&k.beacon), p(1, 2), p(1, 3), p(2, 3))
}

/// Swarm node id (1 Doctor, 2 Witness, 3 Owner).
pub type NodeId = u8;

/// Physical link kinds, in preference order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LinkKind {
    /// Thunderbolt Bridge (bridge0), preferred.
    Thunderbolt,
    /// Wired Ethernet.
    Ethernet,
    /// Wi-Fi, last resort.
    WiFi,
}

impl LinkKind {
    /// Preference order: Thunderbolt, then Ethernet, then Wi-Fi.
    pub const PRIORITY: [LinkKind; 3] = [LinkKind::Thunderbolt, LinkKind::Ethernet, LinkKind::WiFi];
    /// Short label shown on the NET line.
    pub fn label(self) -> &'static str {
        match self { LinkKind::Thunderbolt => "TB", LinkKind::Ethernet => "ETH", LinkKind::WiFi => "WIFI" }
    }
}

impl fmt::Display for LinkKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.label()) }
}

/// Health of one link to one peer.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkHealth {
    /// Which link.
    pub kind: LinkKind,
    /// Link is up and the peer answered its last health check.
    pub up: bool,
    /// Last round-trip time in microseconds, if measured.
    pub rtt_us: Option<u32>,
}

/// A received datagram or request body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Datagram {
    /// Sender.
    pub peer: NodeId,
    /// Link it arrived on.
    pub link: LinkKind,
    /// Raw signed bytes (verified by the signing crate, not here).
    pub bytes: Vec<u8>,
}

/// Transport errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// No link to the peer is up.
    NoLink,
    /// Transport shut down.
    Closed,
    /// Payload too large.
    Oversize,
    /// OS-level error text.
    Io(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for TransportError {}

/// The link layer. Moves opaque bytes; knows nothing about signing or message schemas.
pub trait Transport {
    /// Send bytes to a peer on the best available link; returns the link used.
    fn send(&mut self, peer: NodeId, bytes: &[u8]) -> Result<LinkKind, TransportError>;
    /// Next received datagram, if any (non-blocking).
    fn recv(&mut self) -> Result<Option<Datagram>, TransportError>;
    /// Current health of every link to a peer.
    fn links(&self, peer: NodeId) -> Vec<LinkHealth>;
}

/// Failover / failback policy: the first link in [LinkKind::PRIORITY] that is up.
/// Because it is re-evaluated on every health change, a recovered Thunderbolt link wins back (failback).
pub fn choose_link(links: &[LinkHealth]) -> Option<LinkKind> {
    LinkKind::PRIORITY.into_iter().find(|k| links.iter().any(|l| l.kind == *k && l.up))
}

/// S1 stub: no links. Every send fails with [TransportError::NoLink].
#[derive(Debug, Default)]
pub struct NullTransport;

impl Transport for NullTransport {
    fn send(&mut self, _peer: NodeId, _bytes: &[u8]) -> Result<LinkKind, TransportError> { Err(TransportError::NoLink) }
    fn recv(&mut self) -> Result<Option<Datagram>, TransportError> { Ok(None) }
    fn links(&self, _peer: NodeId) -> Vec<LinkHealth> { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(kind: LinkKind, up: bool) -> LinkHealth { LinkHealth { kind, up, rtt_us: None } }

    #[test]
    fn failover_and_failback_order() {
        let all = [h(LinkKind::WiFi, true), h(LinkKind::Ethernet, true), h(LinkKind::Thunderbolt, true)];
        assert_eq!(choose_link(&all), Some(LinkKind::Thunderbolt));
        let no_tb = [h(LinkKind::WiFi, true), h(LinkKind::Ethernet, true), h(LinkKind::Thunderbolt, false)];
        assert_eq!(choose_link(&no_tb), Some(LinkKind::Ethernet));
        let wifi_only = [h(LinkKind::WiFi, true), h(LinkKind::Ethernet, false)];
        assert_eq!(choose_link(&wifi_only), Some(LinkKind::WiFi));
        assert_eq!(choose_link(&[h(LinkKind::WiFi, false)]), None);
        assert_eq!(choose_link(&all), Some(LinkKind::Thunderbolt), "failback once TB is up again");
    }
    #[test]
    fn null_transport_has_no_links() {
        let mut t = NullTransport;
        assert_eq!(t.send(1, b"x"), Err(TransportError::NoLink));
        assert_eq!(t.recv(), Ok(None));
        assert!(t.links(1).is_empty());
    }
    #[test]
    fn labels() {
        let l: Vec<_> = LinkKind::PRIORITY.iter().map(|k| k.label()).collect();
        assert_eq!(l, ["TB", "ETH", "WIFI"]);
    }
}
