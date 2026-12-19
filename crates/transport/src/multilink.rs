//! S5: link choice, failover and failback with hysteresis, over several links per node.
//!
//! Each node has up to three links (Thunderbolt Bridge, Ethernet, Wi-Fi). For every peer, a link is healthy when its
//! carrier is up and a verified beacon from that peer arrived on it within dead_ms. Policy per peer:
//! - failover: the moment the active link is unhealthy (carrier lost, or no beacon for dead_ms), switch to the best
//!   healthy link, or to none (offline);
//! - recovery: from offline, take the best healthy link at once (and a better one that turns healthy within one
//!   heartbeat, so links that come up together settle on the best);
//! - failback: move to a better link only after it has been healthy for hold_ms with at least min_probes beacons in a
//!   row; a better link that loses health before that is a suppressed flap and resets its clock.
//!
//! Signing state is per node, not per link: [MultiLinkNode] wraps one [SwarmNode] (one beacon guard, one request
//! counter and message ledger per peer), so a frame accepted on one link is a replay on every other link, and an
//! in-flight request is resent byte for byte on the new link (the peer answers an exact retry from its cache).

use crate::node::{SendError, SwarmNode};
use crate::LinkKind;
use swarmhud_proto::net::{BEACON_FRAME_LEN, BROADCAST};
use swarmhud_proto::Kind;

/// Timing policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkPolicy {
    /// Beacon (heartbeat) interval on every link.
    pub heartbeat_ms: u64,
    /// A link with no verified beacon from a peer for this long is unhealthy for that peer.
    pub dead_ms: u64,
    /// A better link must stay healthy this long before failback.
    pub hold_ms: u64,
    /// ...and deliver at least this many beacons in a row.
    pub min_probes: u32,
    /// The same beacon arriving on another link within this window is a copy (health only), not a replay.
    pub copy_window_ms: u64,
}

impl Default for LinkPolicy {
    fn default() -> Self { LinkPolicy { heartbeat_ms: 50, dead_ms: 200, hold_ms: 1000, min_probes: 10, copy_window_ms: 150 } }
}

impl LinkPolicy {
    /// Worst-case failover time when the link dies silently: dead_ms plus one heartbeat of tick granularity.
    pub fn timeout_bound_ms(&self) -> u64 { self.dead_ms + self.heartbeat_ms }
    /// Worst-case failover time on carrier loss (link-down event): one heartbeat of tick granularity.
    pub fn carrier_bound_ms(&self) -> u64 { self.heartbeat_ms }
}

/// Index of a link kind in [LinkKind::PRIORITY].
pub fn rank(k: LinkKind) -> usize { LinkKind::PRIORITY.iter().position(|x| *x == k).unwrap_or(2) }

/// Why the active link changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchReason {
    /// Carrier lost on the active link.
    Carrier,
    /// No beacon on the active link for dead_ms.
    Timeout,
    /// A better link passed the hysteresis.
    Failback,
    /// First link after being offline.
    Recover,
}

/// One change of the active link to a peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    /// Peer.
    pub peer: u8,
    /// Previous link (None = offline).
    pub from: Option<LinkKind>,
    /// New link (None = offline).
    pub to: Option<LinkKind>,
    /// When.
    pub at_ms: u64,
    /// Why.
    pub reason: SwitchReason,
}

/// Label of an optional link ("TB", "ETH", "WIFI", "OFFLINE").
pub fn label(k: Option<LinkKind>) -> &'static str { k.map(LinkKind::label).unwrap_or("OFFLINE") }

impl std::fmt::Display for Switch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SWITCH peer={} from={} to={} reason={:?}", self.peer, label(self.from), label(self.to), self.reason)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct LinkStat { last_rx: Option<u64>, healthy_since: Option<u64>, probes: u32 }

/// A link that went silent (no verified beacon from a peer for more than dead_ms): when the last beacon arrived and
/// when the silence was detected. S5b: lets a live run check the real invariant (silent_ms > dead_ms) independently of
/// scheduling delays in the simulated switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Silence {
    /// Peer.
    pub peer: u8,
    /// Link.
    pub link: LinkKind,
    /// Last verified beacon on that link (ms).
    pub last_rx_ms: u64,
    /// Detection time (ms).
    pub at_ms: u64,
}

/// Per-peer link choice.
#[derive(Clone, Debug)]
pub struct LinkSelector {
    /// Policy.
    pub policy: LinkPolicy,
    me: u8,
    carrier: [bool; 3],
    stats: [[LinkStat; 3]; 3],
    active: [Option<LinkKind>; 3],
    recovered_at: [Option<u64>; 3],
    /// Every switch so far.
    pub switches: Vec<Switch>,
    /// Failback candidates that lost health before passing the hysteresis.
    pub suppressed: u64,
    /// Every silent-link expiry so far.
    pub silences: Vec<Silence>,
}

impl LinkSelector {
    /// New selector for node me; all carriers down, all peers offline.
    pub fn new(me: u8, policy: LinkPolicy) -> LinkSelector {
        LinkSelector { policy, me, carrier: [false; 3], stats: Default::default(), active: [None; 3], recovered_at: [None; 3], switches: Vec::new(), suppressed: 0, silences: Vec::new() }
    }

    /// Active link to a peer.
    pub fn active(&self, peer: u8) -> Option<LinkKind> { self.active.get(usize::from(peer.wrapping_sub(1))).copied().flatten() }

    /// Carrier state of a link.
    pub fn carrier_up(&self, k: LinkKind) -> bool { self.carrier[rank(k)] }

    /// The link the HUD shows: the best link in use to any peer, None when offline to all.
    pub fn hud_link(&self) -> Option<LinkKind> { self.active.iter().flatten().min_by_key(|k| rank(**k)).copied() }

    fn peers(&self) -> impl Iterator<Item = usize> + '_ { (0..3usize).filter(move |p| *p + 1 != usize::from(self.me)) }

    fn healthy(&self, p: usize, k: usize, now: u64) -> bool {
        let s = &self.stats[p][k];
        self.carrier[k] && s.healthy_since.is_some() && s.last_rx.is_some_and(|t| now.saturating_sub(t) <= self.policy.dead_ms)
    }

    fn stable(&self, p: usize, k: usize, now: u64) -> bool {
        let s = &self.stats[p][k];
        self.healthy(p, k, now) && s.probes >= self.policy.min_probes && s.healthy_since.is_some_and(|t| now.saturating_sub(t) >= self.policy.hold_ms)
    }

    fn note_silence(&mut self, p: usize, k: usize, last_rx: u64, now: u64) {
        let (peer, link) = (p as u8 + 1, LinkKind::PRIORITY[k]);
        if !self.silences.iter().rev().take(9).any(|s| s.peer == peer && s.link == link && s.last_rx_ms == last_rx) {
            self.silences.push(Silence { peer, link, last_rx_ms: last_rx, at_ms: now });
        }
    }

    fn lose(&mut self, p: usize, k: usize) {
        let s = &mut self.stats[p][k];
        if s.healthy_since.is_some() && self.active[p].is_some_and(|a| k < rank(a)) { self.suppressed += 1; }
        self.stats[p][k] = LinkStat::default();
    }

    /// Carrier change on a link (link-down event, socket closed, or link up again).
    pub fn carrier(&mut self, k: LinkKind, up: bool, now: u64) -> Vec<Switch> {
        let i = rank(k);
        self.carrier[i] = up;
        if !up { for p in self.peers().collect::<Vec<_>>() { self.lose(p, i); } }
        self.evaluate(now)
    }

    /// A verified beacon from peer arrived on link k.
    pub fn heard(&mut self, peer: u8, k: LinkKind, now: u64) -> Vec<Switch> {
        let (p, i) = (usize::from(peer.wrapping_sub(1)), rank(k));
        if p > 2 || !self.carrier[i] { return Vec::new(); }
        let dead = self.policy.dead_ms;
        let s = &mut self.stats[p][i];
        if s.healthy_since.is_some() && s.last_rx.is_some_and(|t| now.saturating_sub(t) <= dead) {
            s.probes += 1;
        } else {
            s.healthy_since = Some(now);
            s.probes = 1;
        }
        s.last_rx = Some(now);
        self.evaluate(now)
    }

    /// Expire silent links and apply the policy.
    pub fn tick(&mut self, now: u64) -> Vec<Switch> {
        for p in self.peers().collect::<Vec<_>>() {
            for k in 0..3 {
                let s = self.stats[p][k];
                if let (Some(_), Some(t)) = (s.healthy_since, s.last_rx) {
                    if now.saturating_sub(t) > self.policy.dead_ms {
                        self.note_silence(p, k, t, now);
                        self.lose(p, k);
                    }
                }
            }
        }
        self.evaluate(now)
    }

    fn evaluate(&mut self, now: u64) -> Vec<Switch> {
        let mut out = Vec::new();
        for p in self.peers().collect::<Vec<_>>() {
            let best = (0..3).find(|k| self.healthy(p, *k, now));
            let cur = self.active[p];
            let next = match cur {
                None => best.map(|b| (Some(LinkKind::PRIORITY[b]), SwitchReason::Recover)),
                Some(c) if !self.healthy(p, rank(c), now) => {
                    let reason = if self.carrier[rank(c)] { SwitchReason::Timeout } else { SwitchReason::Carrier };
                    if reason == SwitchReason::Timeout {
                        if let Some(t) = self.stats[p][rank(c)].last_rx { self.note_silence(p, rank(c), t, now); }
                    }
                    Some((best.map(|b| LinkKind::PRIORITY[b]), reason))
                }
                // Right after a recovery (within one heartbeat) a better link that is already healthy is taken at
                // once: links that come up together settle on the best one instead of waiting for the hysteresis.
                Some(c) if self.recovered_at[p].is_some_and(|t| now.saturating_sub(t) <= self.policy.heartbeat_ms) && best.is_some_and(|b| b < rank(c)) => {
                    best.map(|b| (Some(LinkKind::PRIORITY[b]), SwitchReason::Recover))
                }
                Some(c) => (0..rank(c)).find(|k| self.stable(p, *k, now)).map(|b| (Some(LinkKind::PRIORITY[b]), SwitchReason::Failback)),
            };
            if let Some((to, reason)) = next {
                if to != cur {
                    self.active[p] = to;
                    if cur.is_none() { self.recovered_at[p] = Some(now); }
                    let sw = Switch { peer: p as u8 + 1, from: cur, to, at_ms: now, reason };
                    self.switches.push(sw);
                    out.push(sw);
                }
            }
        }
        out
    }
}

/// Counters of the multi-link layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MultiStats {
    /// Beacon copies recognised on a second or third link (health only).
    pub copies: u64,
    /// Frames sent, per link (TB, ETH, WIFI).
    pub sent: [u64; 3],
    /// Frames received, per link.
    pub received: [u64; 3],
    /// Frames that had no link to their peer (dropped; requests stay in flight).
    pub unroutable: u64,
    /// In-flight requests resent at once after a switch.
    pub resent_on_switch: u64,
}

/// A node on several links: one signing state, link choice per peer.
pub struct MultiLinkNode {
    /// The S4 node (one replay state for all links).
    pub node: SwarmNode,
    /// Link choice.
    pub sel: LinkSelector,
    last: [Option<(Vec<u8>, u64, u8)>; 3],
    /// Counters.
    pub stats: MultiStats,
    logged_silences: usize,
}

/// A frame to put on a link.
pub type Out = (LinkKind, Vec<u8>);

impl MultiLinkNode {
    /// Wrap a node.
    pub fn new(node: SwarmNode, policy: LinkPolicy) -> MultiLinkNode {
        let me = node.id();
        MultiLinkNode { node, sel: LinkSelector::new(me, policy), last: [None, None, None], stats: MultiStats::default(), logged_silences: 0 }
    }

    fn sent(&mut self, out: Vec<Out>) -> Vec<Out> {
        for (k, _) in &out { self.stats.sent[rank(*k)] += 1; }
        out
    }

    /// One signed beacon (one sequence number), copied onto every link with carrier.
    pub fn beacon(&mut self) -> Vec<Out> {
        let f = self.node.beacon();
        let out: Vec<Out> = LinkKind::PRIORITY.into_iter().filter(|k| self.sel.carrier_up(*k)).map(|k| (k, f.clone())).collect();
        self.sent(out)
    }

    fn route(&mut self, frames: Vec<Vec<u8>>) -> Vec<Out> {
        let mut out = Vec::new();
        for f in frames {
            match f.get(5).and_then(|d| self.sel.active(*d)) {
                Some(k) => out.push((k, f)),
                None => self.stats.unroutable += 1,
            }
        }
        self.sent(out)
    }

    fn after_switches(&mut self, sw: Vec<Switch>, now: u64) -> Vec<Out> {
        for s in self.sel.silences[self.logged_silences..].iter() {
            self.node.events.push(format!("{} SILENT peer={} link={} last_beacon={} silent_ms={}", s.at_ms, s.peer, s.link.label(), s.last_rx_ms, s.at_ms - s.last_rx_ms));
        }
        self.logged_silences = self.sel.silences.len();
        let mut frames = Vec::new();
        for s in &sw {
            self.node.events.push(format!("{now} {s}"));
            if s.to.is_some() {
                if let Some(f) = self.node.resend(s.peer, now) {
                    self.stats.resent_on_switch += 1;
                    self.node.events.push(format!("{now} RESEND dst={} on={} (in-flight request, same bytes)", s.peer, label(s.to)));
                    frames.push(f);
                }
            }
        }
        self.route(frames)
    }

    /// Carrier change on link k.
    pub fn carrier(&mut self, k: LinkKind, up: bool, now: u64) -> Vec<Out> {
        self.node.events.push(format!("{now} CARRIER link={} {}", k.label(), if up { "up" } else { "down" }));
        let sw = self.sel.carrier(k, up, now);
        self.after_switches(sw, now)
    }

    /// A frame received on link k.
    pub fn on_frame(&mut self, k: LinkKind, f: &[u8], now: u64) -> Vec<Out> {
        self.stats.received[rank(k)] += 1;
        let ev0 = self.node.events.len();
        let bit = 1u8 << rank(k);
        let out = if f.len() == BEACON_FRAME_LEN && f[0..6] == BROADCAST {
            let src = f[11];
            let slot = usize::from(src.wrapping_sub(1));
            let window = self.sel.policy.copy_window_ms;
            let copy = match self.last.get_mut(slot).and_then(|x| x.as_mut()) {
                Some((bytes, t, mask)) if bytes.as_slice() == f && now.saturating_sub(*t) <= window && *mask & bit == 0 => { *mask |= bit; true }
                _ => false,
            };
            let sw = if copy {
                self.stats.copies += 1;
                self.sel.heard(src, k, now)
            } else {
                let before = self.node.guard.accepted;
                let _ = self.node.on_frame(f, now);
                if self.node.guard.accepted > before {
                    if let Some(s) = self.last.get_mut(slot) { *s = Some((f.to_vec(), now, bit)); }
                    self.sel.heard(src, k, now)
                } else { Vec::new() }
            };
            self.after_switches(sw, now)
        } else {
            let frames = self.node.on_frame(f, now);
            self.route(frames)
        };
        for e in self.node.events[ev0..].iter_mut() {
            if !e.contains(" SWITCH ") && !e.contains(" SILENT ") { e.push_str(" link="); e.push_str(k.label()); }
        }
        out
    }

    /// Send a message to dst on its active link. NoLink (nothing consumed) when the peer is offline.
    pub fn send(&mut self, dst: u8, kind: Kind, text: &[u8], reply_to: u64, incident: u64, now: u64) -> Result<Out, MultiSendError> {
        let k = self.sel.active(dst).ok_or(MultiSendError::NoLink)?;
        let f = self.node.send(dst, kind, text, reply_to, incident, now).map_err(MultiSendError::Node)?;
        self.stats.sent[rank(k)] += 1;
        Ok((k, f))
    }

    /// Expire links, apply the policy, resend unanswered requests (S4 retry: same bytes) on the current links.
    pub fn tick(&mut self, now: u64) -> Vec<Out> {
        let sw = self.sel.tick(now);
        let mut out = self.after_switches(sw, now);
        let frames = self.node.tick(now);
        out.extend(self.route(frames));
        out
    }
}

/// Why a multi-link send failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiSendError {
    /// No link to the peer (offline).
    NoLink,
    /// The node refused (not seen, busy, invalid).
    Node(SendError),
}

impl std::fmt::Display for MultiSendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for MultiSendError {}
