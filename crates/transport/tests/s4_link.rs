//! S4 transport tests: link framing, the Unix-domain switch, and signed messaging between three in-process nodes.

use std::collections::VecDeque;
use std::os::unix::net::UnixListener;
use std::time::Duration;
use swarmhud_proto::net::{parse_tcp_frame, tcp_frame, TcpSegment};
use swarmhud_proto::rpc::{Route, XSwarm};
use swarmhud_proto::{Kind, SwarmMsg};
use swarmhud_signing::{SwarmKeys, Swm1};
use swarmhud_transport::link::{encode, hello_frame, run_hub, FrameReader, LinkError, Role, UnixLink};
use swarmhud_transport::node::{NodeConfig, SendError, SwarmNode};

fn keys(seed: u8) -> SwarmKeys {
    SwarmKeys { run: [seed; 16], beacon: [seed.wrapping_add(1); 32], pairs: [[seed.wrapping_add(2); 32], [seed.wrapping_add(3); 32], [seed.wrapping_add(4); 32]] }
}

fn swarm() -> Vec<SwarmNode> {
    (1..=3u8).map(|id| SwarmNode::new(NodeConfig { id, mask: 7, boot: 0x1000 + u64::from(id), fault: id == 3 }, keys(7))).collect()
}

/// Deliver frames like the switch does, until quiet. Returns every frame that crossed the link.
fn pump(nodes: &mut [SwarmNode], first: Vec<Vec<u8>>, now: u64) -> Vec<Vec<u8>> {
    let mut q: VecDeque<Vec<u8>> = first.into();
    let mut seen = Vec::new();
    while let Some(f) = q.pop_front() {
        let src = f[11];
        for n in nodes.iter_mut() {
            let id = n.id();
            if id == src || !(f[0..6] == [0xff; 6] || f[5] == id) { continue; }
            q.extend(n.on_frame(&f, now));
        }
        seen.push(f);
    }
    seen
}

fn beacons(nodes: &mut [SwarmNode], now: u64) {
    let b: Vec<Vec<u8>> = nodes.iter_mut().map(|n| n.beacon()).collect();
    pump(nodes, b, now);
}

fn events(n: &SwarmNode, needle: &str) -> usize { n.events.iter().filter(|e| e.contains(needle)).count() }

#[test]
fn link_framing_round_trips_and_refuses_bad_lengths() {
    let f = vec![0xabu8; 60];
    let w = encode(&f).unwrap();
    assert_eq!(&w[..4], &[0, 0, 0, 60]);
    let mut r = FrameReader::default();
    for b in w.iter().chain(w.iter()) { r.push(&[*b]); }
    assert_eq!(r.next_frame().unwrap(), Some(f.clone()));
    assert_eq!(r.next_frame().unwrap(), Some(f));
    assert_eq!(r.next_frame().unwrap(), None);
    assert!(matches!(encode(&[0u8; 13]), Err(LinkError::BadLength(13))));
    assert!(matches!(encode(&[0u8; 1523]), Err(LinkError::BadLength(1523))));
    for n in [0u32, 13, 1523, u32::MAX] {
        let mut r = FrameReader::default();
        r.push(&n.to_be_bytes());
        assert!(matches!(r.next_frame(), Err(LinkError::BadLength(_))), "length {n}");
    }
    let mut r = FrameReader::default();
    r.push(&[0, 0, 0, 20, 1, 2]);
    assert_eq!(r.next_frame().unwrap(), None, "a partial frame waits for more bytes");
    assert_eq!(hello_frame(2, Role::Node).len(), 20);
}

#[test]
fn switch_delivers_broadcast_unicast_and_tap_copies_and_drops_bad_lengths() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("s4-hub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("t.sock");
    let l = UnixListener::bind(&sock).unwrap();
    let hub = std::thread::spawn(move || run_hub(l, Duration::from_secs(5)).unwrap());
    let mut a = UnixLink::connect(&sock, 1, Role::Node).unwrap();
    let mut b = UnixLink::connect(&sock, 2, Role::Node).unwrap();
    let mut c = UnixLink::connect(&sock, 3, Role::Node).unwrap();
    let mut tap = UnixLink::connect(&sock, 9, Role::Tap).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let mut bc = vec![0xffu8; 6];
    bc.extend_from_slice(&[2, 0x53, 0x57, 0, 0, 1, 0x08, 0]);
    bc.extend_from_slice(&[0u8; 46]);
    a.send(&bc).unwrap();
    let t = Duration::from_millis(500);
    assert_eq!(b.recv(t).unwrap().as_deref(), Some(&bc[..]));
    assert_eq!(c.recv(t).unwrap().as_deref(), Some(&bc[..]));
    assert_eq!(tap.recv(t).unwrap().as_deref(), Some(&bc[..]));
    let uni = tcp_frame(&TcpSegment { src: 1, dst: 3, sport: 50000, dport: 8080, seq: 1, ack: 0, flags: 0x18, payload: b"x" });
    a.send(&uni).unwrap();
    assert_eq!(c.recv(t).unwrap().as_deref(), Some(&uni[..]));
    assert_eq!(tap.recv(t).unwrap().as_deref(), Some(&uni[..]));
    assert_eq!(b.recv(Duration::from_millis(200)).unwrap(), None, "unicast for node 3 is not copied to node 2");
    assert_eq!(a.recv(Duration::from_millis(100)).unwrap(), None, "no echo to the sender");
    tap.send_raw(&[0, 0, 0, 5, 1, 2, 3, 4, 5]).unwrap();
    assert!(matches!(tap.recv(Duration::from_millis(500)), Err(LinkError::Closed)), "bad length prefix drops the connection");
    drop((a, b, c, tap));
    let st = hub.join().unwrap();
    assert_eq!((st.clients, st.dropped), (4, 1));
    assert_eq!(st.frames, 2);
    assert_eq!(st.delivered, 5);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn three_nodes_exchange_signed_messages_once() {
    let mut n = swarm();
    assert_eq!(n[0].send(2, Kind::Ask, b"PING", 0, 0, 0), Err(SendError::NotSeen));
    beacons(&mut n, 10);
    for (i, node) in n.iter().enumerate() {
        for p in 1..=3u8 { if usize::from(p) != i + 1 { assert!(node.peer_seen(p), "node {} sees {p}", i + 1); } }
    }
    let f = n[0].send(2, Kind::Ask, b"PING", 0, 0, 20).unwrap();
    assert_eq!(n[0].send(2, Kind::Note, b"x", 0, 0, 20), Err(SendError::Busy), "one outstanding request per peer");
    pump(&mut n, vec![f], 20);
    assert_eq!(n[1].log.last().map(String::as_str), Some("[RX <- Node 1] HMAC OK"));
    assert_eq!(n[0].stats.receipts, 1);
    let ask = n[1].inbox[0].id;
    let f = n[1].send(1, Kind::Reply, b"PONG", ask, 0, 30).unwrap();
    pump(&mut n, vec![f], 30);
    assert_eq!(n[0].inbox.len(), 1);
    assert_eq!(n[0].inbox[0].text, b"PONG");
    let f = n[2].send(1, Kind::Sos, b"tps_bar 1 / 8 inputs failed", 0, 1, 40).unwrap();
    pump(&mut n, vec![f], 40);
    assert_eq!(n[0].log.last().map(String::as_str), Some("[RX SOS <- Node 3] HMAC OK"));
    assert_eq!(n[2].log.last().map(String::as_str), Some("[TX SOS -> NODE 01] HMAC-SHA256"));
    let stat = n[0].stat(50);
    assert_eq!((stat.get("records"), stat.get("s2"), stat.get("s3"), stat.get("accepted")), (2, 1, 1, 2));
}

#[test]
fn message_rules_follow_messages_inc() {
    let mut n = swarm();
    beacons(&mut n, 10);
    // sos only from node 3 to node 1.
    let f = n[1].send(1, Kind::Sos, b"no", 0, 1, 20).unwrap();
    pump(&mut n, vec![f], 20);
    assert_eq!(events(&n[1], "REFUSED dst=1 id=1 code=403"), 1);
    // reply without an outstanding ask: 409.
    let f = n[1].send(1, Kind::Reply, b"?", 5, 0, 30).unwrap();
    pump(&mut n, vec![f], 30);
    assert_eq!(events(&n[1], "code=409"), 1);
    // a second ask before the first is answered: 429.
    let f = n[0].send(3, Kind::Ask, b"a", 0, 0, 40).unwrap();
    pump(&mut n, vec![f], 40);
    let f = n[0].send(3, Kind::Ask, b"b", 0, 0, 50).unwrap();
    pump(&mut n, vec![f], 50);
    assert_eq!(events(&n[0], "code=429"), 1);
    assert_eq!(n[0].send(3, Kind::Note, &[b'a'; 193], 0, 0, 60), Err(SendError::Invalid));
    assert_eq!(n[0].send(3, Kind::Note, b"bell\x07", 0, 0, 60), Err(SendError::Invalid));
    assert_eq!(n[2].stats.records, 1);
}

#[test]
fn request_replay_tamper_and_wrong_key_are_refused_on_the_wire() {
    let mut n = swarm();
    beacons(&mut n, 10);
    let q1 = n[0].send(2, Kind::Note, b"one", 0, 0, 20).unwrap();
    pump(&mut n, vec![q1.clone()], 20);
    let q2 = n[0].send(2, Kind::Note, b"two", 0, 0, 30).unwrap();
    pump(&mut n, vec![q2.clone()], 30);
    assert_eq!(n[1].stats.records, 2);
    // exact retry of the last request: answered from the cache, not delivered again.
    pump(&mut n, vec![q2.clone()], 40);
    assert_eq!((n[1].stats.records, n[1].stats.retries), (2, 1));
    // an older request (reordered / replayed): 401.
    pump(&mut n, vec![q1.clone()], 50);
    assert_eq!(events(&n[1], "reason=Replay"), 1);
    // tamper every byte of the HTTP message in turn: never delivered.
    let seg = parse_tcp_frame(&q2).unwrap();
    let payload = seg.payload.to_vec();
    for (i, _) in payload.iter().enumerate() {
        let mut p = payload.clone();
        p[i] ^= 0x01;
        let f = tcp_frame(&TcpSegment { payload: &p, ..parse_tcp_frame(&q2).unwrap() });
        pump(&mut n, vec![f], 60);
    }
    assert_eq!(n[1].stats.records, 2, "no tampered request was delivered");
    // truncated requests are dropped as incomplete, truncated frames as bad frames.
    for cut in [1, payload.len() / 2, payload.len() - 1] {
        let f = tcp_frame(&TcpSegment { payload: &payload[..cut], ..parse_tcp_frame(&q2).unwrap() });
        pump(&mut n, vec![f], 70);
    }
    pump(&mut n, vec![q2[..40].to_vec()], 70);
    assert!(n[1].stats.incomplete >= 2 && n[1].stats.bad >= 1);
    // wrong key: a node of another swarm cannot get a beacon or a message accepted.
    let mut evil = SwarmNode::new(NodeConfig { id: 1, mask: 7, boot: 0x1001, fault: false }, keys(99));
    let before = n[1].guard.rejected;
    let b = evil.beacon();
    pump(&mut n, vec![b], 80);
    assert_eq!(n[1].guard.rejected, before + 1);
    assert!(events(&n[1], "src=1 reason=Run") >= 1, "another swarm's run id is refused before the tag");
    // same run id but another beacon key and pair key: the tags fail.
    let mut k = keys(7);
    k.beacon = [0x55; 32];
    k.pairs = [[0x56; 32]; 3];
    let mut evil = SwarmNode::new(NodeConfig { id: 1, mask: 7, boot: 0x1001, fault: false }, k.clone());
    let b = evil.beacon();
    pump(&mut n, vec![b], 90);
    assert!(events(&n[1], "src=1 reason=BadMac") >= 1);
    let msg = SwarmMsg { from: 1, to: 2, id: 9, reply_to: 0, incident: 0, kind: Kind::Note, hops: 0, text: b"forged".to_vec() };
    let x = XSwarm { src: 1, dst: 2, src_boot: 0x1001, dst_boot: 0x1002, counter: 50 };
    let (q, _) = Swm1::new(1, 0x1001, k).sign_request(Route::Msg, x, msg.to_json().into_bytes()).unwrap();
    let wire = q.to_wire(0);
    let forged = tcp_frame(&TcpSegment { src: 1, dst: 2, sport: 49170, dport: 8080, seq: 50, ack: 0, flags: 0x19, payload: &wire });
    pump(&mut n, vec![forged], 90);
    assert!(events(&n[1], "REJECT rpc src=1 code=401 reason=BadMac") >= 1);
    assert_eq!(n[1].stats.records, 2);
    assert_eq!(n[1].stats.receipts, 0);
}

#[test]
fn beacon_replay_reorder_and_tamper_are_refused() {
    let mut n = swarm();
    let b1 = n[2].beacon();
    let b2 = n[2].beacon();
    pump(&mut n, vec![b2.clone()], 10);
    pump(&mut n, vec![b1.clone()], 20);
    assert_eq!(events(&n[0], "src=3 reason=Replay"), 1, "an older sequence after a newer one is a replay");
    pump(&mut n, vec![b2.clone()], 30);
    assert_eq!(events(&n[0], "src=3 reason=Replay"), 2);
    let mut t = n[2].beacon();
    t[42 + 70] ^= 1;
    pump(&mut n, vec![t], 40);
    assert!(events(&n[0], "src=3 reason=") >= 3);
    pump(&mut n, vec![b2[..100].to_vec()], 50);
    assert_eq!(events(&n[0], "reason=Frame(Length(100))"), 1);
    assert_eq!(n[0].guard.peer(3).map(|p| p.seq), Some(2));
}
