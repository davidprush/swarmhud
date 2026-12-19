//! SWM1 signing with one swarm's keys: beacons (SWM1-B), requests (SWM1-Q) and responses (SWM1-R).

use crate::keys::SwarmKeys;
use crate::sha::{ct_eq, hmac_sha256, sha256, tag_hex};
use swarmhud_proto::beacon::{Beacon, BEACON_LEN};
use swarmhud_proto::rpc::{q_mac_input, r_mac_input, Request, Response, Route, XSwarm};

/// Signer/verifier for node me.
#[derive(Clone, Debug)]
pub struct Swm1 {
    /// This node.
    pub me: u8,
    /// This node's boot id.
    pub boot: u64,
    keys: SwarmKeys,
}

impl Swm1 {
    /// New signer.
    pub fn new(me: u8, boot: u64, keys: SwarmKeys) -> Swm1 { Swm1 { me, boot, keys } }
    /// Run id.
    pub fn run(&self) -> [u8; 16] { self.keys.run }
    /// Beacon key (for [crate::guard::BeaconGuard]).
    pub fn beacon_key(&self) -> [u8; 32] { self.keys.beacon }

    /// 80-byte signed beacon.
    pub fn sign_beacon(&self, b: &Beacon) -> [u8; BEACON_LEN] {
        let mac = hmac_sha256(&self.keys.beacon, &Beacon::mac_input(&b.body()));
        let mut tag = [0u8; 16];
        tag.copy_from_slice(&mac[..16]);
        b.with_tag(&tag)
    }

    fn pair_key(&self, x: &XSwarm) -> Option<[u8; 32]> { self.keys.pair(x.src, x.dst).copied() }

    /// Expected Authorization tag text and SWM1-Q digest for a request.
    pub fn request_tag(&self, route: Route, x: &XSwarm, body: &[u8]) -> Option<([u8; 32], [u8; 32])> {
        let key = self.pair_key(x)?;
        let m = q_mac_input(&self.keys.run, x, route, body);
        Some((tag_hex(&hmac_sha256(&key, &m)), sha256(&m)))
    }

    /// A signed request from this node; returns the request and its SWM1-Q digest.
    pub fn sign_request(&self, route: Route, x: XSwarm, body: Vec<u8>) -> Option<(Request, [u8; 32])> {
        let (tag, qhash) = self.request_tag(route, &x, &body)?;
        Some((Request { route, x, tag, body }, qhash))
    }

    /// Verify a parsed request's tag; returns the SWM1-Q digest when it matches.
    pub fn verify_request(&self, q: &Request) -> Option<[u8; 32]> {
        let (tag, qhash) = self.request_tag(q.route, &q.x, &q.body)?;
        ct_eq(&tag, &q.tag).then_some(qhash)
    }

    /// Signed response to a request with pair x and digest qhash.
    pub fn sign_response(&self, x: &XSwarm, qhash: &[u8; 32], code: u16, body: Vec<u8>) -> Option<Response> {
        let key = self.pair_key(x)?;
        let tag = tag_hex(&hmac_sha256(&key, &r_mac_input(qhash, code, &body)));
        Some(Response::Signed { code, x: *x, tag, body })
    }

    /// Verify a signed response against the request digest.
    pub fn verify_response(&self, qhash: &[u8; 32], r: &Response) -> bool {
        match r {
            Response::Signed { code, x, tag, body } => match self.pair_key(x) {
                Some(key) => ct_eq(&tag_hex(&hmac_sha256(&key, &r_mac_input(qhash, *code, body))), tag),
                None => false,
            },
            Response::Error(_) => false,
        }
    }
}
