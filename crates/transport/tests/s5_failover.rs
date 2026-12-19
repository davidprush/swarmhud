//! S5 tests: link choice, bounded failover, failback hysteresis, flap suppression, and the S4 signing invariants
//! across link switches (in-process, virtual time; every link event is simulated).

use std::collections::VecDeque;
use swarmhud_proto::net::{parse_tcp_frame, tcp_frame, TcpSegment};
use swarmhud_proto::Kind;
use swarmhud_signing::SwarmKeys;
use swarmhud_transport::multilink::{label, rank, LinkPolicy, LinkSelector, MultiLinkNode, MultiSendError, Out, SwitchReason};
use swarmhud_transport::node::{NodeConfig, SwarmNode};
use swarmhud_transport::switch::{connect_node, epoch_ms, parse_schedule, run_switch, Ctl};
use std::io::{Read, Write};
use std::time::Duration;
use swarmhud_transport::LinkKind::{self, Ethernet as ETH, Thunderbolt as TB, WiFi as WIFI};

const P: LinkPolicy = LinkPolicy { heartbeat_ms: 50, dead_ms: 200, hold_ms: 1000, min_probes: 10, copy_window_ms: 150 };

/// Node 1's selector with peers 2 and 3 heard on the given links every heartbeat from t to t_end.
fn feed(s: &mut LinkSelector, links: &[LinkKind], from: u64, to: u64) -> Vec<swarmhud_transport::multilink::Switch> {
    let mut out = Vec::new();
    let mut t = from;
    while t < to {
        if t % P.heartbeat_ms == 0 { for k in links { for p in [2, 3] { out.extend(s.heard(p, *k, t)); } } }
        out.extend(s.tick(t));
        t += 10;
    }
    out
}

fn up_all(s: &mut LinkSelector, t: u64) { for k in LinkKind::PRIORITY { s.carrier(k, true, t); } }

#[test]
fn preference_is_tb_then_eth_then_wifi() {
    assert_eq!(LinkKind::PRIORITY, [TB, ETH, WIFI]);
    assert_eq!((rank(TB), rank(ETH), rank(WIFI)), (0, 1, 2));
    let mut s = LinkSelector::new(1, P);
    up_all(&mut s, 0);
    feed(&mut s, &[WIFI, ETH, TB], 0, 100);
    assert_eq!((s.active(2), s.active(3), s.hud_link()), (Some(TB), Some(TB), Some(TB)));
    assert_eq!(s.active(1), None, "no link to itself");
    assert_eq!((P.carrier_bound_ms(), P.timeout_bound_ms()), (50, 250));
    assert_eq!(label(None), "OFFLINE");
}

#[test]
fn carrier_loss_fails_over_at_once() {
    let mut s = LinkSelector::new(1, P);
    up_all(&mut s, 0);
    feed(&mut s, &[TB, ETH, WIFI], 0, 500);
    let sw = s.carrier(TB, false, 500);
    assert_eq!(sw.len(), 2);
    assert!(sw.iter().all(|x| x.from == Some(TB) && x.to == Some(ETH) && x.reason == SwitchReason::Carrier && x.at_ms == 500));
    let sw = s.carrier(ETH, false, 510);
    assert!(sw.iter().all(|x| x.to == Some(WIFI)));
    assert_eq!(s.hud_link(), Some(WIFI));
}

#[test]
fn silent_loss_fails_over_within_dead_ms_plus_one_heartbeat() {
    let mut s = LinkSelector::new(1, P);
    up_all(&mut s, 0);
    feed(&mut s, &[TB, ETH, WIFI], 0, 1000);
    let sw = feed(&mut s, &[ETH, WIFI], 1000, 1600);
    let first = sw.iter().find(|x| x.from == Some(TB)).expect("failover");
    let latency = first.at_ms - 1000;
    assert_eq!((first.to, first.reason), (Some(ETH), SwitchReason::Timeout));
    assert!(latency + P.heartbeat_ms >= P.dead_ms && latency <= P.timeout_bound_ms(), "latency {latency}");
}

#[test]
fn failback_waits_for_hold_time_and_probes() {
    let mut s = LinkSelector::new(1, P);
    up_all(&mut s, 0);
    s.carrier(TB, false, 0);
    feed(&mut s, &[ETH, WIFI], 0, 500);
    assert_eq!(s.active(2), Some(ETH));
    s.carrier(TB, true, 500);
    let sw = feed(&mut s, &[TB, ETH, WIFI], 500, 2500);
    let back: Vec<_> = sw.iter().filter(|x| x.to == Some(TB)).collect();
    assert_eq!(back.len(), 2, "one failback per peer");
    for b in back {
        assert_eq!(b.reason, SwitchReason::Failback);
        assert!(b.at_ms - 500 >= P.hold_ms && b.at_ms - 500 <= P.hold_ms + 2 * P.heartbeat_ms, "failback at {}", b.at_ms);
    }
}

#[test]
fn flapping_link_never_causes_thrashing() {
    let mut s = LinkSelector::new(1, P);
    up_all(&mut s, 0);
    feed(&mut s, &[TB, ETH, WIFI], 0, 600);
    let mut switches = Vec::new();
    let mut t = 600;
    for _ in 0..8 {
        switches.extend(s.carrier(TB, false, t));
        switches.extend(feed(&mut s, &[ETH, WIFI], t, t + 150));
        t += 150;
        switches.extend(s.carrier(TB, true, t));
        switches.extend(feed(&mut s, &[TB, ETH, WIFI], t, t + 150));
        t += 150;
    }
    assert_eq!(switches.len(), 2, "only the first failover per peer: {switches:?}");
    assert!(s.suppressed >= 14, "suppressed {}", s.suppressed);
    let after = feed(&mut s, &[TB, ETH, WIFI], t, t + 1500);
    assert_eq!(after.iter().filter(|x| x.to == Some(TB) && x.reason == SwitchReason::Failback).count(), 2);
}

#[test]
fn all_links_down_then_recovery_wifi_eth_tb() {
    let mut s = LinkSelector::new(1, P);
    up_all(&mut s, 0);
    feed(&mut s, &[TB, ETH, WIFI], 0, 300);
    for k in [TB, ETH, WIFI] { s.carrier(k, false, 300); }
    assert_eq!((s.active(2), s.active(3), s.hud_link()), (None, None, None));
    assert_eq!(feed(&mut s, &[], 300, 800).len(), 0, "offline is quiet");
    s.carrier(WIFI, true, 800);
    let sw = feed(&mut s, &[WIFI], 800, 900);
    assert!(sw.iter().all(|x| x.to == Some(WIFI) && x.reason == SwitchReason::Recover));
    s.carrier(ETH, true, 900);
    feed(&mut s, &[ETH, WIFI], 900, 2000);
    assert_eq!(s.hud_link(), Some(ETH));
    s.carrier(TB, true, 2000);
    feed(&mut s, &[TB, ETH, WIFI], 2000, 3100);
    assert_eq!(s.hud_link(), Some(TB));
}

// ---- three nodes on three virtual links ----

fn keys() -> SwarmKeys { SwarmKeys { run: [9; 16], beacon: [8; 32], pairs: [[1; 32], [2; 32], [3; 32]] } }

struct Net { nodes: Vec<MultiLinkNode>, up: [bool; 3], captured: Vec<Out>, now: u64 }

impl Net {
    fn new() -> Net {
        let nodes = (1..=3u8).map(|id| MultiLinkNode::new(SwarmNode::new(NodeConfig { id, mask: 7, boot: 0x50 + u64::from(id), fault: false }, keys()), P)).collect();
        let mut n = Net { nodes, up: [false; 3], captured: Vec::new(), now: 0 };
        for k in LinkKind::PRIORITY { n.link(k, true); }
        n
    }
    fn link(&mut self, k: LinkKind, up: bool) {
        self.up[rank(k)] = up;
        let now = self.now;
        let mut q = Vec::new();
        for (i, n) in self.nodes.iter_mut().enumerate() { q.push((i, n.carrier(k, up, now))); }
        for (i, o) in q { self.pump(i, o); }
    }
    fn pump(&mut self, from: usize, outs: Vec<Out>) {
        let mut q: VecDeque<(usize, Out)> = outs.into_iter().map(|o| (from, o)).collect();
        while let Some((src, (k, f))) = q.pop_front() {
            self.captured.push((k, f.clone()));
            if !self.up[rank(k)] { continue; }
            for i in 0..3 {
                if i == src || !(f[0..6] == [0xff; 6] || usize::from(f[5]) == i + 1) { continue; }
                let now = self.now;
                for o in self.nodes[i].on_frame(k, &f, now) { q.push_back((i, o)); }
            }
        }
    }
    /// Inject a frame on link k as if from outside (attacker on the wire).
    fn inject(&mut self, k: LinkKind, f: Vec<u8>) { self.pump(9, vec![(k, f)]); }
    fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            if self.now % P.heartbeat_ms == 0 { for i in 0..3 { let o = self.nodes[i].beacon(); self.pump(i, o); } }
            for i in 0..3 { let now = self.now; let o = self.nodes[i].tick(now); self.pump(i, o); }
            self.now += 10;
        }
    }
    fn events(&self, i: usize, needle: &str) -> usize { self.nodes[i].node.events.iter().filter(|e| e.contains(needle)).count() }
}

#[test]
fn kill_tb_mid_exchange_retries_on_eth_and_delivers_once() {
    let mut n = Net::new();
    n.run(300);
    assert_eq!(n.nodes[0].sel.active(2), Some(TB));
    let rejected0 = n.nodes[1].node.guard.rejected;
    assert_eq!(rejected0, 0, "beacon copies on ETH and WIFI are not replays");
    assert!(n.nodes[1].stats.copies > 0);
    // The request leaves on TB, and TB dies before it arrives (dropped mid-frame).
    let now = n.now;
    let (k, f) = n.nodes[0].send(2, Kind::Ask, b"in flight", 0, 0, now).unwrap();
    assert_eq!(k, TB);
    n.up[rank(TB)] = false;
    n.pump(0, vec![(k, f[..f.len() / 2].to_vec())]);
    n.link(TB, false);
    assert_eq!(n.nodes[0].sel.active(2), Some(ETH), "failover on carrier loss, same instant");
    n.run(100);
    assert_eq!(n.events(1, "DELIVER src=1 kind=ask"), 1);
    assert_eq!(n.events(0, "RECEIPT dst=2 id=1 kind=ask"), 1);
    assert!(n.events(0, "RESEND dst=2 on=ETH") >= 1);
    // The response to an exact retry on yet another link comes from the cache: still one delivery.
    let q = n.captured.iter().find(|(k, f)| *k == ETH && f[11] == 1 && f[5] == 2 && parse_tcp_frame(f).is_ok_and(|s| s.dport == 8080)).unwrap().1.clone();
    n.inject(WIFI, q.clone());
    assert_eq!((n.events(1, "DELIVER src=1 kind=ask"), n.events(1, "RETRY rpc src=1")), (1, 1));
    // A newer request, then the old one replayed on WIFI: 401 Replay.
    let now = n.now;
    let (_, f2) = n.nodes[0].send(2, Kind::Note, b"second", 0, 0, now).unwrap();
    n.pump(0, vec![(ETH, f2)]);
    n.inject(WIFI, q);
    assert_eq!(n.events(1, "reason=Replay link=WIFI"), 1);
    assert_eq!(n.nodes[1].node.stats.records, 2);
}

#[test]
fn cross_link_beacon_replay_and_tamper_are_refused() {
    let mut n = Net::new();
    n.run(200);
    let old = n.captured.iter().find(|(k, f)| *k == TB && f.len() == 122 && f[11] == 3).unwrap().1.clone();
    n.run(400);
    n.inject(WIFI, old);
    assert_eq!(n.events(0, "REJECT beacon src=3 reason=Replay link=WIFI"), 1, "a TB beacon replayed later on WIFI is a replay");
    let req = { let now = n.now; n.nodes[1].send(3, Kind::Note, b"x", 0, 0, now).unwrap() };
    let seg = parse_tcp_frame(&req.1).unwrap();
    let mut p = seg.payload.to_vec();
    let i = p.windows(7).position(|w| w == b"Bearer ").unwrap() + 7;
    p[i] = if p[i] == b'0' { b'1' } else { b'0' };
    let bad = tcp_frame(&TcpSegment { payload: &p, ..parse_tcp_frame(&req.1).unwrap() });
    n.inject(ETH, bad);
    assert_eq!(n.events(2, "REJECT rpc src=2 code=401 reason=BadMac link=ETH"), 1);
    n.pump(1, vec![req]);
    assert_eq!(n.nodes[2].node.stats.records, 1);
}

#[test]
fn all_down_holds_in_flight_and_queues_then_recovers_once() {
    let mut n = Net::new();
    n.run(300);
    let now = n.now;
    let (k, _lost) = n.nodes[0].send(3, Kind::Note, b"held", 0, 0, now).unwrap();
    assert_eq!(k, TB);
    n.up = [false; 3];
    for l in [TB, ETH, WIFI] { n.link(l, false); }
    assert!(n.events(0, "RESEND dst=3 on=ETH") >= 1 && n.events(0, "RESEND dst=3 on=WIFI") >= 1, "resent on each backup as it failed");
    assert_eq!(n.nodes[0].sel.hud_link(), None);
    let now = n.now;
    assert_eq!(n.nodes[1].send(3, Kind::Note, b"queued", 0, 0, now).unwrap_err(), MultiSendError::NoLink);
    n.run(1000);
    assert_eq!(n.nodes[2].node.stats.records, 0);
    assert!(n.nodes[0].node.busy(3), "request held in flight");
    n.link(WIFI, true);
    n.run(200);
    assert_eq!(n.nodes[0].sel.active(3), Some(WIFI));
    let now = n.now;
    let o = n.nodes[1].send(3, Kind::Note, b"queued", 0, 0, now).unwrap();
    n.pump(1, vec![o]);
    n.run(800);
    assert_eq!(n.nodes[2].node.stats.records, 2, "held request and queued note delivered once each");
    assert_eq!((n.events(2, "DELIVER src=1"), n.events(2, "DELIVER src=2")), (1, 1));
    n.link(ETH, true);
    n.link(TB, true);
    n.run(1300);
    assert_eq!(n.nodes[0].sel.hud_link(), Some(TB));
}

#[test]
fn switch_cuts_a_request_mid_frame_refuses_while_down_and_accepts_after_up() {
    assert_eq!(parse_schedule("0:cut,400:up,900:quit"), Some(vec![(0, Ctl::Cut), (400, Ctl::Up), (900, Ctl::Quit)]));
    assert_eq!(parse_schedule("5:sideways"), None);
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("s5-sw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("tb.sock");
    let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let t0 = epoch_ms();
    let h = std::thread::spawn(move || run_switch(l, t0, vec![(0, Ctl::Cut), (400, Ctl::Up), (900, Ctl::Quit)]).unwrap());
    std::thread::sleep(Duration::from_millis(50));
    let wait = Duration::from_millis(300);
    let (mut a, _) = connect_node(&sock, 1, wait).unwrap();
    let (mut b, _) = connect_node(&sock, 2, wait).unwrap();
    let req = tcp_frame(&TcpSegment { src: 1, dst: 2, sport: 49170, dport: 8080, seq: 1, ack: 0, flags: 0x19, payload: &[b'x'; 200] });
    a.write_all(&swarmhud_transport::link::encode(&req).unwrap()).unwrap();
    let mut got = Vec::new();
    b.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let _ = b.read_to_end(&mut got);
    assert_eq!(got.len(), 4 + req.len() / 2, "node 2 got half a frame, then the link closed");
    assert!(connect_node(&sock, 1, wait).is_err(), "refused while down");
    std::thread::sleep(Duration::from_millis(400));
    assert!(connect_node(&sock, 1, wait).is_ok(), "accepted after up");
    let rep = h.join().unwrap();
    assert!(rep.log.iter().any(|l| l.contains("CUT request src=1 dst=2")), "{:?}", rep.log);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_stalled_reader_never_blocks_the_switch_lock_or_link_events() {
    // S5b: node 1 connects and never reads. Node 2 floods ~2 MB of broadcast frames, far beyond the socket buffer.
    // Before S5b the switch wrote while holding its state lock, so this stalled every other port and the schedule.
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("s5b-stall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("eth.sock");
    let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let t0 = epoch_ms();
    let h = std::thread::spawn(move || run_switch(l, t0, vec![(700, Ctl::Down), (3000, Ctl::Quit)]).unwrap());
    std::thread::sleep(Duration::from_millis(50));
    let wait = Duration::from_millis(500);
    let (_stalled, _) = connect_node(&sock, 1, wait).unwrap();
    let (mut flood, _) = connect_node(&sock, 2, wait).unwrap();
    let (mut c, _) = connect_node(&sock, 3, wait).unwrap();
    let mut f = vec![0xffu8; 6];
    f.extend_from_slice(&[2, 0, 0, 0, 0, 2, 0x88, 0xb6]);
    f.resize(1400, 0x5a);
    let wire = swarmhud_transport::link::encode(&f).unwrap();
    let writer = std::thread::spawn(move || { for _ in 0..1500 { if flood.write_all(&wire).is_err() { break; } } });
    // Node 3 keeps receiving while node 1 is stalled.
    c.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let mut got = 0usize;
    let mut b = vec![0u8; 65536];
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        match c.read(&mut b) { Ok(0) => break, Ok(n) => got += n, Err(_) => break }
    }
    assert!(got > 1_000_000, "node 3 kept receiving while node 1 stalled ({got} bytes)");
    // The scheduled Down applies (node 3's port is closed and new ports are refused) well before the 3000 ms quit,
    // even if this loaded host delays the test thread or the switch scheduler.
    let mut refused = false;
    while epoch_ms() - t0 < 2500 {
        if epoch_ms() - t0 >= 800 && connect_node(&sock, 4, wait).is_err() { refused = true; break; }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(refused, "refused after the scheduled down");
    let done = std::time::Instant::now();
    let rep = h.join().unwrap();
    assert!(done.elapsed() < Duration::from_millis(2500), "quit applied despite the stalled reader");
    let down = rep.log.iter().find(|l| l.contains(" CTL down")).expect("down applied");
    let at: u64 = down.split(' ').next().unwrap().parse().unwrap();
    // Not blocked: before S5b the down could never apply while the lock was held in a blocked write.
    assert!((700..2500).contains(&at), "down applied at {at} ms (scheduled 700, before the 3000 ms quit)");
    let _ = writer.join();
    std::fs::remove_dir_all(&dir).unwrap();
}

