//! One swarm node's signed messaging over the link: beacons (SWM1-B), signed message requests and receipts
//! (SWM1-Q / SWM1-R over POST /swarm/msg), replay protection and the upstream log lines.
//!
//! Message rules follow messages.inc sw_message (non-hardware build): from/to must match the pair, id > 0,
//! incident < 2^32, kind one of ask/reply/note/sos/result, hops 1 for ask and 0 otherwise, text at most 192 bytes of
//! UTF-8 without C0/C1 controls or DEL; reply must answer our outstanding ask; sos/result only from node 3 to node 1
//! with incident 1; one unanswered ask per peer and at most one ask per peer every 5 s (429).
//! S4 differences, documented in docs/S4_REPORT.md: a peer may exchange messages once a verified beacon made it
//! SEEN (upstream also requires a signed status observation, LIVE, which comes with S5 health checks);
//! /swarm/status, /swarm/fault and /swarm/patch answer a signed 404 for now; one HTTP message per TCP segment.

use std::fmt;
use swarmhud_proto::beacon::{node_ip, node_mac, Beacon, CLASS_FAULT, CLASS_NORMAL, FLAG_SLOT};
use swarmhud_proto::net::{beacon_frame, parse_tcp_frame, tcp_flags, tcp_frame, TcpSegment, BEACON_FRAME_LEN, BROADCAST};
use swarmhud_proto::rpc::{parse_receipt, parse_request, parse_response, receipt, HttpError, Response, Route, XSwarm};
use swarmhud_proto::serial::{tx_hmac, SwStat};
use swarmhud_proto::{log, BeaconState, Kind, SwarmMsg, HTTP_PORT};
use swarmhud_signing::guard::{Admit, BeaconGuard, CounterReject, MsgCheck, MsgLedger, RpcSlot};
use swarmhud_signing::sha::sha256;
use swarmhud_signing::{SwarmKeys, Swm1};

/// Largest message text (messages.inc sw_text, 192 bytes).
pub const MAX_TEXT: usize = 192;
/// Ask rate limit per peer (messages.inc: r13 + 5000).
pub const ASK_INTERVAL_MS: u64 = 5000;
/// How long we wait for a reply to our ask.
pub const REPLY_DUE_MS: u64 = 30_000;
/// Resend an unanswered request after this long (same bytes, same counter).
pub const RETRY_MS: u64 = 600;
/// Fault code and slot of the upstream tps_bar demo (beacon.inc, test_swarm.py golden vector).
pub const FAULT_CODE: u16 = 101;
/// Slot CRC of generation 1 (test_swarm.py line 37).
pub const FAULT_SLOT: (u32, u32) = (1, 0xc88fa686);

/// Node setup.
#[derive(Clone, Debug)]
pub struct NodeConfig {
    /// Node id 1..=3.
    pub id: u8,
    /// Swarm membership mask (bit n-1 for node n).
    pub mask: u8,
    /// Boot id (non-zero, random per start).
    pub boot: u64,
    /// Send fault beacons (node 3 in the tps_bar demo).
    pub fault: bool,
}

/// Why a message could not be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// No verified beacon from the peer yet.
    NotSeen,
    /// A request to this peer is still outstanding.
    Busy,
    /// Text too long or not allowed.
    Invalid,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for SendError {}

#[derive(Clone, Debug)]
struct Pending { x: XSwarm, qhash: [u8; 32], id: u64, kind: Kind, frame: Vec<u8>, sent_ms: u64 }

#[derive(Clone, Debug, Default)]
struct Lane {
    counter: u64,
    next_id: u64,
    pending: Option<Pending>,
    wait: Option<(u64, u64)>,
    rpc: RpcSlot,
    ledger: MsgLedger,
    peer_ask: u64,
    next_ask_ms: u64,
}

/// Counters for the report and SW STAT.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeStats {
    /// Frames received.
    pub frames: u64,
    /// Frames refused before any signature check (shape, checksum, length).
    pub bad: u64,
    /// Messages delivered (sw_records).
    pub records: u64,
    /// Requests refused with a status code.
    pub rpc_refused: u64,
    /// Retries answered from the cache.
    pub retries: u64,
    /// Incomplete requests dropped.
    pub incomplete: u64,
    /// Verified receipts for our messages.
    pub receipts: u64,
    /// Responses that matched no outstanding request.
    pub stray: u64,
    /// Requests resent by us.
    pub resent: u64,
}

/// A swarm node (no I/O: frames in, frames out).
pub struct SwarmNode {
    cfg: NodeConfig,
    swm: Swm1,
    /// Beacon replay guard and peer table.
    pub guard: BeaconGuard,
    seq: u64,
    ident: u16,
    lanes: [Lane; 3],
    /// Upstream-format log lines (cinema RX/TX lines, SW READY, SW STAT).
    pub log: Vec<String>,
    /// SwarmHUD diagnostic events (not an upstream format): "ms EVENT key=value ...".
    pub events: Vec<String>,
    /// Delivered messages, oldest first.
    pub inbox: Vec<SwarmMsg>,
    /// Counters.
    pub stats: NodeStats,
}

fn lane_of(n: u8) -> usize { usize::from(n.wrapping_sub(1)) }

fn text_ok(t: &[u8]) -> bool {
    if t.len() > MAX_TEXT { return false; }
    match std::str::from_utf8(t) {
        Ok(s) => !s.chars().any(|c| c.is_control()),
        Err(_) => false,
    }
}

impl SwarmNode {
    /// New node with its keys.
    pub fn new(cfg: NodeConfig, keys: SwarmKeys) -> SwarmNode {
        let swm = Swm1::new(cfg.id, cfg.boot, keys);
        let guard = BeaconGuard::new(cfg.id, cfg.boot, cfg.mask, swm.run(), swm.beacon_key());
        SwarmNode { cfg, swm, guard, seq: 0, ident: 0, lanes: Default::default(), log: Vec::new(), events: Vec::new(), inbox: Vec::new(), stats: NodeStats::default() }
    }

    /// Node id.
    pub fn id(&self) -> u8 { self.cfg.id }

    fn event(&mut self, now: u64, s: String) { self.events.push(format!("{now} {s}")); }

    /// "SW READY `<dev>` `<id>`".
    pub fn ready(&mut self, dev: &str) { self.log.push(swarmhud_proto::serial::ready_line(dev, self.cfg.id)); }

    /// The next signed beacon frame (sequence + 1).
    pub fn beacon(&mut self) -> Vec<u8> {
        self.seq += 1;
        self.ident = self.ident.wrapping_add(1);
        let (class, health, code, flags, slot) = if self.cfg.fault {
            (CLASS_FAULT, 2, FAULT_CODE, 8 | FLAG_SLOT, FAULT_SLOT)
        } else {
            (CLASS_NORMAL, 1, 0, 8, (0, 0))
        };
        let b = Beacon { class, node: self.cfg.id, health, run: self.swm.run(), boot: self.cfg.boot, seq: self.seq, ip: node_ip(self.cfg.id), mac: node_mac(self.cfg.id),
                         port: HTTP_PORT, code, flags, slot_gen: slot.0, slot_crc: slot.1 };
        beacon_frame(self.cfg.id, &self.swm.sign_beacon(&b), self.ident)
    }

    /// Peer seen through a verified beacon.
    pub fn peer_seen(&self, n: u8) -> bool { self.guard.peer(n).is_some_and(|p| p.state == Some(BeaconState::Seen)) }

    /// A request to n is outstanding.
    pub fn busy(&self, n: u8) -> bool { self.lanes.get(lane_of(n)).is_some_and(|l| l.pending.is_some()) }

    /// Sign and frame a message to dst (POST /swarm/msg). reply_to answers a received ask.
    pub fn send(&mut self, dst: u8, kind: Kind, text: &[u8], reply_to: u64, incident: u64, now: u64) -> Result<Vec<u8>, SendError> {
        if !self.peer_seen(dst) || dst == self.cfg.id { return Err(SendError::NotSeen); }
        if self.busy(dst) { return Err(SendError::Busy); }
        if !text_ok(text) || kind.index() > Kind::Result.index() { return Err(SendError::Invalid); }
        let peer_boot = self.guard.peer(dst).map(|p| p.boot).unwrap_or(0);
        let (me, boot) = (self.cfg.id, self.cfg.boot);
        let l = &mut self.lanes[lane_of(dst)];
        l.next_id += 1;
        l.counter += 1;
        let msg = SwarmMsg { from: me, to: dst, id: l.next_id, reply_to, incident, kind, hops: u8::from(kind == Kind::Ask), text: text.to_vec() };
        let x = XSwarm { src: me, dst, src_boot: boot, dst_boot: peer_boot, counter: l.counter };
        let (q, qhash) = self.swm.sign_request(Route::Msg, x, msg.to_json().into_bytes()).ok_or(SendError::Invalid)?;
        let payload = q.to_wire(0);
        let frame = tcp_frame(&TcpSegment { src: me, dst, sport: 49152 + u16::from(me) * 16 + u16::from(dst), dport: HTTP_PORT,
                                            seq: l.counter as u32, ack: 0, flags: tcp_flags::PSH | tcp_flags::ACK | tcp_flags::FIN, payload: &payload });
        l.pending = Some(Pending { x, qhash, id: msg.id, kind, frame: frame.clone(), sent_ms: now });
        if kind == Kind::Reply && l.peer_ask == reply_to { l.peer_ask = 0; }
        let id = msg.id;
        self.log.push(tx_hmac(kind, dst));
        self.event(now, format!("SEND dst={dst} kind={} id={id} counter={}", kind.as_str(), x.counter));
        Ok(frame)
    }

    /// Resend the outstanding request to dst now (same bytes, same counter), e.g. after a link switch.
    pub fn resend(&mut self, dst: u8, now: u64) -> Option<Vec<u8>> {
        let p = self.lanes.get_mut(lane_of(dst))?.pending.as_mut()?;
        p.sent_ms = now;
        self.stats.resent += 1;
        Some(p.frame.clone())
    }

    /// Resend requests that got no answer in time (same bytes: the peer answers a retry from its cache).
    pub fn tick(&mut self, now: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for l in self.lanes.iter_mut() {
            if let Some(p) = &mut l.pending {
                if now.saturating_sub(p.sent_ms) >= RETRY_MS { p.sent_ms = now; out.push(p.frame.clone()); self.stats.resent += 1; }
            }
        }
        out
    }

    /// Handle one received frame; returns frames to send.
    pub fn on_frame(&mut self, f: &[u8], now: u64) -> Vec<Vec<u8>> {
        self.stats.frames += 1;
        if f.len() >= 6 && f[0..6] == BROADCAST {
            if let Err(e) = self.guard.accept(f, now) {
                let src = if f.len() >= 12 { f[11] } else { 0 };
                if f.len() != BEACON_FRAME_LEN { self.stats.bad += 1; }
                self.event(now, format!("REJECT beacon src={src} reason={e:?}"));
            }
            return Vec::new();
        }
        let seg = match parse_tcp_frame(f) {
            Ok(s) => s,
            Err(e) => { self.stats.bad += 1; self.event(now, format!("BADFRAME reason={e:?}")); return Vec::new(); }
        };
        if seg.dst != self.cfg.id { return Vec::new(); }
        if seg.dport == HTTP_PORT {
            let (src, sport, payload) = (seg.src, seg.sport, seg.payload.to_vec());
            match self.serve(src, &payload, now) {
                Some(resp) => vec![tcp_frame(&TcpSegment { src: self.cfg.id, dst: src, sport: HTTP_PORT, dport: sport, seq: 1, ack: seg.seq.wrapping_add(1),
                                                         flags: tcp_flags::PSH | tcp_flags::ACK | tcp_flags::FIN, payload: &resp })],
                None => Vec::new(),
            }
        } else if seg.sport == HTTP_PORT {
            let (src, payload) = (seg.src, seg.payload.to_vec());
            self.on_response(src, &payload, now);
            Vec::new()
        } else {
            self.stats.bad += 1;
            Vec::new()
        }
    }

    fn refuse(&mut self, src: u8, code: u16, why: &str, now: u64) -> Option<Vec<u8>> {
        self.stats.rpc_refused += 1;
        self.event(now, format!("REJECT rpc src={src} code={code} reason={why}"));
        Some(Response::Error(code).to_wire())
    }

    fn serve(&mut self, src: u8, payload: &[u8], now: u64) -> Option<Vec<u8>> {
        let peer = match self.guard.peer(src) { Some(p) if p.state == Some(BeaconState::Seen) => *p, _ => return self.refuse(src, 401, "PeerNotSeen", now) };
        let q = match parse_request(payload, self.cfg.id) {
            Ok(q) => q,
            Err(HttpError::Incomplete) => { self.stats.incomplete += 1; self.event(now, format!("INCOMPLETE rpc src={src} bytes={}", payload.len())); return None; }
            Err(HttpError::Status(c)) => return self.refuse(src, c, "Syntax", now),
        };
        if q.x.src != src || q.x.dst != self.cfg.id { return self.refuse(src, 401, "Pair", now); }
        if q.x.src_boot != peer.boot || q.x.dst_boot != self.cfg.boot { return self.refuse(src, 401, "Boot", now); }
        let qhash = match self.swm.verify_request(&q) { Some(h) => h, None => return self.refuse(src, 401, "BadMac", now) };
        let l = lane_of(src);
        match self.lanes[l].rpc.admit(q.x.counter, &qhash) {
            Err(CounterReject::Zero) => return self.refuse(src, 401, "ZeroCounter", now),
            Err(CounterReject::Stale) => return self.refuse(src, 401, "Replay", now),
            Err(CounterReject::Conflict) => return self.refuse(src, 401, "CounterConflict", now),
            Ok(Admit::Repeat(bytes)) => {
                self.stats.retries += 1;
                self.event(now, format!("RETRY rpc src={src} counter={} answered-from-cache", q.x.counter));
                return Some(bytes);
            }
            Ok(Admit::Fresh) => {}
        }
        let (code, body) = if q.route == Route::Msg { self.message(src, &q.body, now) } else { (404, b"{}".to_vec()) };
        let body = if code >= 400 { b"{}".to_vec() } else { body };
        let resp = self.swm.sign_response(&q.x, &qhash, code, body)?.to_wire();
        self.lanes[l].rpc.cache(resp.clone());
        if code >= 400 { self.stats.rpc_refused += 1; self.event(now, format!("REJECT msg src={src} code={code}")); }
        Some(resp)
    }

    fn message(&mut self, src: u8, body: &[u8], now: u64) -> (u16, Vec<u8>) {
        let m = match SwarmMsg::parse(body) { Ok(m) => m, Err(_) => return (422, Vec::new()) };
        if m.from != src || m.to != self.cfg.id || m.id == 0 || m.incident >> 32 != 0 || m.kind.index() > Kind::Result.index()
            || m.hops != u8::from(m.kind == Kind::Ask) || !text_ok(&m.text) {
            return (422, Vec::new());
        }
        let sha = sha256(body);
        let l = lane_of(src);
        match self.lanes[l].ledger.check(m.id, &sha) {
            MsgCheck::Conflict => return (409, Vec::new()),
            MsgCheck::Duplicate => return (202, receipt(m.id).into_bytes()),
            MsgCheck::Fresh => {}
        }
        let me = self.cfg.id;
        let lane = &mut self.lanes[l];
        match m.kind {
            Kind::Reply => {
                if m.reply_to == 0 { return (422, Vec::new()); }
                match lane.wait {
                    Some((id, due)) if id == m.reply_to && now < due => lane.wait = None,
                    _ => return (409, Vec::new()),
                }
            }
            _ if m.reply_to != 0 => return (422, Vec::new()),
            Kind::Sos | Kind::Result => {
                if src != 3 || me != 1 { return (403, Vec::new()); }
                if m.incident != 1 { return (422, Vec::new()); }
            }
            Kind::Ask => {
                if lane.peer_ask != 0 || now < lane.next_ask_ms { return (429, Vec::new()); }
                lane.peer_ask = m.id;
                lane.next_ask_ms = now + ASK_INTERVAL_MS;
            }
            _ => {}
        }
        lane.ledger.commit(m.id, sha);
        self.stats.records += 1;
        self.log.push(log::rx_hmac_ok(m.kind, src));
        self.event(now, format!("DELIVER src={src} kind={} id={} text={:?}", m.kind.as_str(), m.id, String::from_utf8_lossy(&m.text)));
        let id = m.id;
        self.inbox.push(m);
        (202, receipt(id).into_bytes())
    }

    fn on_response(&mut self, src: u8, payload: &[u8], now: u64) {
        let l = lane_of(src);
        let Some(p) = self.lanes.get(l).and_then(|x| x.pending.clone()) else {
            self.stats.stray += 1;
            self.event(now, format!("STRAY response src={src}"));
            return;
        };
        let r = match parse_response(payload, &p.x) {
            Ok(r) => r,
            Err(_) => { self.stats.stray += 1; self.event(now, format!("STRAY response src={src} (not for our request)")); return; }
        };
        match &r {
            Response::Error(code) => {
                self.event(now, format!("REFUSED dst={src} id={} code={code}", p.id));
                self.lanes[l].pending = None;
            }
            Response::Signed { code, body, .. } => {
                if !self.swm.verify_response(&p.qhash, &r) {
                    self.event(now, format!("REJECT response src={src} reason=BadMac"));
                    return;
                }
                if *code == 202 && parse_receipt(body) == Some(p.id) {
                    self.stats.receipts += 1;
                    self.event(now, format!("RECEIPT dst={src} id={} kind={}", p.id, p.kind.as_str()));
                    if p.kind == Kind::Ask { self.lanes[l].wait = Some((p.id, now + REPLY_DUE_MS)); }
                } else {
                    self.event(now, format!("REFUSED dst={src} id={} code={code}", p.id));
                }
                self.lanes[l].pending = None;
            }
        }
    }

    /// The SW STAT row now.
    pub fn stat(&self, now: u64) -> SwStat {
        let mut s = SwStat::default();
        s.set("ms", now);
        s.set("frames", self.stats.frames);
        s.set("bad", self.stats.bad);
        s.set("accepted", self.guard.accepted);
        s.set("rejected", self.guard.rejected);
        s.set("skipped", self.guard.gap);
        s.set("records", self.stats.records);
        for n in 1..=3u8 {
            if let Some(p) = self.guard.peer(n) {
                s.set(&format!("s{n}"), p.state.map(|x| x as u64).unwrap_or(0));
                s.set(&format!("t{n}"), p.last_ms);
                s.set(&format!("q{n}"), p.seq);
            }
        }
        s
    }
}
