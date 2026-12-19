//! Driver that joins an [Agent] to a [MultiLinkNode]: delivered messages go to the agent, its texts are signed and
//! sent per destination in order (one outstanding request per peer, as SwarmNode enforces), retried while the peer is
//! unreachable. Used unchanged by the in-process tests and by every node process of swarmhud-s7-sim.

use crate::agents::{Agent, Out};
use crate::wire::INCIDENT;
use std::collections::VecDeque;
use swarmhud_proto::Kind;
use swarmhud_transport::multilink::{label, MultiLinkNode, Out as Frame};

/// One node: transport + role.
pub struct Endpoint {
    /// Signed multi-link transport (S4 node + S5 link selector).
    pub ml: MultiLinkNode,
    /// The S7 role.
    pub agent: Box<dyn Agent>,
    queues: [VecDeque<Out>; 3],
    seen: usize,
    /// S7 log lines (agent lines plus TX lines with the link used).
    pub log: Vec<String>,
    /// Texts sent (first send of each).
    pub sent: u64,
}

impl Endpoint {
    /// Join.
    pub fn new(ml: MultiLinkNode, agent: Box<dyn Agent>) -> Endpoint {
        Endpoint { ml, agent, queues: Default::default(), seen: 0, log: Vec::new(), sent: 0 }
    }

    /// Texts still queued for dst.
    pub fn queued(&self, dst: u8) -> usize { self.queues.get(usize::from(dst.wrapping_sub(1))).map(|q| q.len()).unwrap_or(0) }

    /// Feed delivered messages to the agent, run its timers, and send what it queued. Returns frames to put on links.
    pub fn step(&mut self, now: u64) -> Vec<Frame> {
        while self.seen < self.ml.node.inbox.len() {
            let m = self.ml.node.inbox[self.seen].clone();
            self.seen += 1;
            let text = String::from_utf8_lossy(&m.text).into_owned();
            self.agent.on_msg(m.from, m.kind, &text, now);
        }
        self.agent.tick(now);
        for o in self.agent.drain_out() {
            if let Some(q) = self.queues.get_mut(usize::from(o.dst.wrapping_sub(1))) { q.push_back(o); }
        }
        let mut frames = Vec::new();
        for q in self.queues.iter_mut() {
            let Some(o) = q.front() else { continue };
            let incident = if matches!(o.kind, Kind::Sos | Kind::Result) || o.kind == Kind::Note { INCIDENT } else { 0 };
            if let Ok((k, f)) = self.ml.send(o.dst, o.kind, o.text.as_bytes(), 0, incident, now) {
                let head: String = o.text.split(' ').take(2).collect::<Vec<_>>().join(" ");
                self.log.push(format!("{now} S7 TX dst={} kind={} link={} text=\"{}\" bytes={}", o.dst, o.kind.as_str(), label(Some(k)), head, o.text.len()));
                self.sent += 1;
                frames.push((k, f));
                q.pop_front();
            }
        }
        self.log.extend(self.agent.drain_log());
        frames
    }
}
