//! Replay protection, as upstream.
//!
//! Beacons (beacon.inc sw_udp): per peer, the first accepted beacon pins the boot id; later beacons must carry the
//! same boot and a strictly larger sequence. Gaps are accepted and counted (sw_gap), an equal or older sequence is a
//! replay, a different boot moves the peer to REJOIN_REQUIRED and every beacon from it is then refused.
//! There is no reorder window: late packets are refused, never re-accepted.
//!
//! Requests (http.inc sw_dispatch): per peer, counter 0 or below the last counter is refused (401); the same
//! counter with the same SWM1-Q digest is a retry and gets the cached response byte-for-byte; the same counter with
//! a different digest is refused; a larger counter is fresh (gaps allowed).
//!
//! Messages (messages.inc sw_message): per peer lane, a message id below the last is a conflict (409); the same id
//! with the same body digest is a duplicate and gets the same receipt (202) without a second delivery.

use crate::sha::{ct_eq, hmac_sha256};
use swarmhud_proto::beacon::{Beacon, BeaconError, BEACON_LEN};
use swarmhud_proto::net::{parse_beacon_frame, FrameError};
use swarmhud_proto::BeaconState;

/// Why a beacon was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeaconReject {
    /// Ethernet/IP/UDP shape or checksum.
    Frame(FrameError),
    /// Beacon field rules.
    Field(BeaconError),
    /// From this node itself or a node outside the swarm mask.
    NotPeer,
    /// MAC or IP in the beacon differ from the frame headers.
    Address,
    /// Different swarm run id.
    Run,
    /// Tag mismatch (tampered or another key).
    BadMac,
    /// Boot id zero or equal to our own.
    Boot,
    /// Sequence zero.
    ZeroSeq,
    /// Sequence not above the last accepted one.
    Replay,
    /// Peer changed boot id; it is now REJOIN_REQUIRED.
    Rejoin,
    /// Peer is REJOIN_REQUIRED.
    RejoinRequired,
}

/// What we know about one peer from beacons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PeerSlot {
    /// None until the first accepted beacon.
    pub state: Option<BeaconState>,
    /// Pinned boot id.
    pub boot: u64,
    /// Last accepted sequence.
    pub seq: u64,
    /// Health index from the last beacon.
    pub health: u8,
    /// Fault code from the last beacon.
    pub code: u16,
    /// Slot generation and CRC from the last beacon.
    pub slot: (u32, u32),
    /// Time of the last accepted beacon (ms).
    pub last_ms: u64,
    /// Beacons refused from this peer.
    pub rejects: u64,
}

/// Beacon receiver for one node.
#[derive(Clone, Debug)]
pub struct BeaconGuard {
    me: u8,
    my_boot: u64,
    mask: u8,
    run: [u8; 16],
    key: [u8; 32],
    /// Peers 1..=3 (index node-1).
    pub peers: [PeerSlot; 3],
    /// Accepted beacons (sw_accept).
    pub accepted: u64,
    /// Refused beacons and frames (sw_reject).
    pub rejected: u64,
    /// Missing sequence numbers skipped over (sw_gap).
    pub gap: u64,
}

impl BeaconGuard {
    /// New receiver. mask bit n-1 set for every node n in the swarm.
    pub fn new(me: u8, my_boot: u64, mask: u8, run: [u8; 16], key: [u8; 32]) -> BeaconGuard {
        BeaconGuard { me, my_boot, mask, run, key, peers: [PeerSlot::default(); 3], accepted: 0, rejected: 0, gap: 0 }
    }

    /// Check one Ethernet frame carrying a beacon, in the order of beacon.inc sw_udp, and record it if accepted.
    pub fn accept(&mut self, frame: &[u8], now_ms: u64) -> Result<Beacon, BeaconReject> {
        self.rejected += 1;
        let f = parse_beacon_frame(frame).map_err(BeaconReject::Frame)?;
        let (b, tag) = Beacon::decode(f.payload).map_err(BeaconReject::Field)?;
        if b.node == self.me || !(1..=3).contains(&b.node) || self.mask & (1 << (b.node - 1)) == 0 { return Err(BeaconReject::NotPeer); }
        let slot = usize::from(b.node - 1);
        let refuse = |s: &mut Self, r: BeaconReject| { s.peers[slot].rejects += 1; Err(r) };
        if let Err(e) = b.check_fields() { return refuse(self, BeaconReject::Field(e)); }
        if b.ip != f.src_ip || b.mac != f.src_mac { return refuse(self, BeaconReject::Address); }
        if b.run != self.run { return refuse(self, BeaconReject::Run); }
        let mut body = [0u8; 64];
        body.copy_from_slice(&f.payload[..64]);
        let mac = hmac_sha256(&self.key, &Beacon::mac_input(&body));
        if !ct_eq(&mac[..16], &tag) { return refuse(self, BeaconReject::BadMac); }
        if b.boot == 0 || b.boot == self.my_boot { return refuse(self, BeaconReject::Boot); }
        if b.seq == 0 { return refuse(self, BeaconReject::ZeroSeq); }
        let p = self.peers[slot];
        if p.state == Some(BeaconState::RejoinRequired) { return refuse(self, BeaconReject::RejoinRequired); }
        if p.boot != 0 {
            if p.boot != b.boot {
                self.peers[slot].state = Some(BeaconState::RejoinRequired);
                return refuse(self, BeaconReject::Rejoin);
            }
            if b.seq <= p.seq { return refuse(self, BeaconReject::Replay); }
            self.gap += b.seq - p.seq - 1;
        }
        self.peers[slot] = PeerSlot { state: Some(BeaconState::Seen), boot: b.boot, seq: b.seq, health: b.health, code: b.code, slot: (b.slot_gen, b.slot_crc), last_ms: now_ms, rejects: p.rejects };
        self.rejected -= 1;
        self.accepted += 1;
        Ok(b)
    }

    /// Peer slot of node n.
    pub fn peer(&self, n: u8) -> Option<&PeerSlot> { self.peers.get(usize::from(n.wrapping_sub(1))) }
}

/// Server-side request admission for one peer.
#[derive(Clone, Debug, Default)]
pub struct RpcSlot {
    /// Last admitted counter.
    pub counter: u64,
    qhash: [u8; 32],
    cached: Option<Vec<u8>>,
}

/// Admission decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admit {
    /// New counter: handle it, then call [RpcSlot::cache].
    Fresh,
    /// Retry of the last request: send these response bytes again.
    Repeat(Vec<u8>),
}

/// Why a request counter was refused (all answer 401).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterReject {
    /// Counter 0.
    Zero,
    /// Counter below the last one.
    Stale,
    /// Same counter, different request.
    Conflict,
}

impl RpcSlot {
    /// Decide on a request whose tag already verified.
    pub fn admit(&mut self, counter: u64, qhash: &[u8; 32]) -> Result<Admit, CounterReject> {
        if counter == 0 { return Err(CounterReject::Zero); }
        if counter < self.counter { return Err(CounterReject::Stale); }
        if counter == self.counter {
            return match &self.cached {
                Some(r) if ct_eq(&self.qhash, qhash) => Ok(Admit::Repeat(r.clone())),
                _ => Err(CounterReject::Conflict),
            };
        }
        self.counter = counter;
        self.qhash = *qhash;
        self.cached = None;
        Ok(Admit::Fresh)
    }
    /// Remember the response to the fresh request.
    pub fn cache(&mut self, response: Vec<u8>) { self.cached = Some(response); }
}

/// Message id ledger for one peer lane.
#[derive(Clone, Debug, Default)]
pub struct MsgLedger {
    /// Last committed id.
    pub last_id: u64,
    last_sha: [u8; 32],
}

/// Ledger decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsgCheck {
    /// New id.
    Fresh,
    /// Same id and body: same receipt, no second delivery.
    Duplicate,
    /// Older id, or same id with another body (409).
    Conflict,
}

impl MsgLedger {
    /// Check an id and body digest.
    pub fn check(&self, id: u64, sha: &[u8; 32]) -> MsgCheck {
        use std::cmp::Ordering::*;
        match id.cmp(&self.last_id) {
            Less => MsgCheck::Conflict,
            Equal if ct_eq(sha, &self.last_sha) => MsgCheck::Duplicate,
            Equal => MsgCheck::Conflict,
            Greater => MsgCheck::Fresh,
        }
    }
    /// Commit a delivered message.
    pub fn commit(&mut self, id: u64, sha: [u8; 32]) { self.last_id = id; self.last_sha = sha; }
}

/// Beacon length re-export for callers.
pub const BEACON_BYTES: usize = BEACON_LEN;
