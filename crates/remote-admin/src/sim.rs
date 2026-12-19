//! In-process multi-link simulator for tests and the Pass 2 harness (no sockets).

use std::collections::{BTreeMap, BTreeSet};

use crate::node::{Delivery, Network, Target};
use crate::Link;

/// A swarm of targets reachable over three links with fault injection.
#[derive(Debug, Default)]
pub struct SimNet {
    /// Targets by host.
    pub targets: BTreeMap<String, Target>,
    /// Links that are down: (host, link).
    pub down: BTreeSet<(String, Link)>,
    /// One-shot: the target runs the command but the reply is lost on (host, link).
    pub drop_reply: BTreeSet<(String, Link)>,
    /// Hosts that are fully offline.
    pub offline: BTreeSet<String>,
    /// Phrase typed on each target Mac when it asks for confirmation.
    pub confirm: BTreeMap<String, String>,
    /// Every attempted delivery: (host, link, bytes digest prefix).
    pub attempts: Vec<(String, Link, Vec<u8>)>,
}

impl SimNet {
    /// Add a target.
    pub fn add(&mut self, t: Target) { self.targets.insert(t.host.clone(), t); }
    /// Target by host.
    pub fn t(&self, host: &str) -> &Target { &self.targets[host] }
    /// Mutable target by host.
    pub fn t_mut(&mut self, host: &str) -> &mut Target { self.targets.get_mut(host).expect("target") }
}

impl Network for SimNet {
    fn deliver(&mut self, dst: &str, link: Link, bytes: &[u8], now_ms: u64) -> Delivery {
        self.attempts.push((dst.to_string(), link, bytes.to_vec()));
        if self.offline.contains(dst) || self.down.contains(&(dst.to_string(), link)) { return Delivery::LinkDown; }
        let confirm = self.confirm.get(dst).cloned();
        let Some(t) = self.targets.get_mut(dst) else { return Delivery::LinkDown };
        let r = t.handle(bytes, link, now_ms, confirm.as_deref());
        if self.drop_reply.remove(&(dst.to_string(), link)) { return Delivery::Timeout; }
        Delivery::Reply(r)
    }
}
