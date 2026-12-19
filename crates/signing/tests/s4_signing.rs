//! S4 signing tests: upstream interop vectors, replay, tamper, wrong key, truncation, reordering.
//! Upstream: alesha-pro/llm.asm, branch alesha-pro/baremetal-swarm, commit 70add6f83a51872752da6662144d711e7972e56d,
//! files under 00-engine/baremetal/.

use swarmhud_proto::beacon::{node_ip, node_mac, Beacon};
use swarmhud_proto::net::{beacon_frame, parse_beacon_frame};
use swarmhud_proto::rpc::{parse_request, receipt, Route, XSwarm};
use swarmhud_proto::BeaconState;
use swarmhud_signing::guard::{Admit, BeaconGuard, BeaconReject, CounterReject, MsgCheck, MsgLedger, RpcSlot};
use swarmhud_signing::sha::{hex, hmac_sha256, sha256};
use swarmhud_signing::{SwarmKeys, Swm1};

fn unhex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }

/// tests/test_swarm.py lines 41-46.
const GOLDEN_FRAME: &str = concat!(
    "ffffffffffff02535700000308004500006c00014000401130270a4d000dffffffff",
    "a1dba1db00580c0d",
    "53574d3101020302000102030405060708090a0b0c0d0e0f0102030405060708",
    "00000000000000010a4d000d0253570000031f900065000c00000001c88fa686",
    "6cfba67cbeb48f2f11954f9b5b1ba7cd");

/// Upstream test keys: beacon key 00..1f and run 00..0f (test_swarm.py line 39-40 comment, test_swarm_http.py lines 71-72).
fn test_keys() -> SwarmKeys {
    let k: [u8; 32] = core::array::from_fn(|i| i as u8);
    SwarmKeys { run: core::array::from_fn(|i| i as u8), beacon: k, pairs: [k, k, k] }
}

fn golden_beacon(seq: u64) -> Beacon {
    Beacon { class: 2, node: 3, health: 2, run: core::array::from_fn(|i| i as u8), boot: 0x0102030405060708, seq,
             ip: node_ip(3), mac: node_mac(3), port: 8080, code: 101, flags: 12, slot_gen: 1, slot_crc: 0xc88fa686 }
}

fn guard() -> BeaconGuard { BeaconGuard::new(1, 30, 0b111, test_keys().run, test_keys().beacon) }

#[test]
fn rfc4231_vectors_7_of_7() {
    // tests/test_swarm.py lines 102-122 (RFC 4231 section 4), expected values from RFC 4231.
    let cases: [(Vec<u8>, Vec<u8>, &str); 7] = [
        (vec![0x0b; 20], b"Hi There".to_vec(), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"),
        (b"Jefe".to_vec(), b"what do ya want for nothing?".to_vec(), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"),
        (vec![0xaa; 20], vec![0xdd; 50], "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe"),
        ((1..=25).collect(), vec![0xcd; 50], "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b"),
        (vec![0x0c; 20], b"Test With Truncation".to_vec(), "a3b6167473100ee06e0c796c2955552b"),
        (vec![0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First".to_vec(), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"),
        (vec![0xaa; 131], b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.".to_vec(), "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2"),
    ];
    for (i, (k, m, want)) in cases.iter().enumerate() {
        let got = hex(&hmac_sha256(k, m));
        assert!(got.starts_with(want), "case {}", i + 1);
    }
}

#[test]
fn sha256_fips_examples() {
    assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    assert_eq!(hex(&sha256(&vec![b'a'; 1_000_000])), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
}

#[test]
fn golden_beacon_tag_matches_upstream() {
    // test_swarm.py lines 41-47: tag 6cfba67cbeb48f2f11954f9b5b1ba7cd over b'SWM1-B' + 64-byte body, key 00..1f.
    let s = Swm1::new(1, 30, test_keys());
    let wire = s.sign_beacon(&golden_beacon(1));
    assert_eq!(hex(&wire[64..]), "6cfba67cbeb48f2f11954f9b5b1ba7cd");
    assert_eq!(beacon_frame(3, &wire, 1), unhex(GOLDEN_FRAME));
}

#[test]
fn golden_beacon_is_accepted_once_then_replay_is_refused() {
    // test_swarm.py lines 51-59: the receiver records node 3 (boot 0102030405060708, seq 1) and refuses the
    // duplicate (reject counter 1).
    let mut g = guard();
    let golden = unhex(GOLDEN_FRAME);
    let b = g.accept(&golden, 5).unwrap();
    assert_eq!((b.node, b.seq, b.code, b.flags, b.slot_gen, b.slot_crc), (3, 1, 101, 12, 1, 0xc88fa686));
    let p = *g.peer(3).unwrap();
    assert_eq!((p.state, p.boot, p.seq, p.health), (Some(BeaconState::Seen), 0x0102030405060708, 1, 2));
    assert_eq!(g.accept(&golden, 6), Err(BeaconReject::Replay));
    assert_eq!((g.accepted, g.rejected, g.peer(3).unwrap().rejects), (1, 1, 1));
}

fn frame_for(s: &Swm1, b: &Beacon) -> Vec<u8> { beacon_frame(b.node, &s.sign_beacon(b), 1) }

#[test]
fn reordered_beacons_follow_the_strict_monotonic_policy() {
    let s = Swm1::new(3, 0x0102030405060708, test_keys());
    let mut g = guard();
    assert!(g.accept(&frame_for(&s, &golden_beacon(5)), 1).is_ok());
    assert!(g.accept(&frame_for(&s, &golden_beacon(7)), 2).is_ok(), "gap accepted");
    assert_eq!(g.gap, 1, "one skipped sequence counted (sw_gap)");
    assert_eq!(g.accept(&frame_for(&s, &golden_beacon(6)), 3), Err(BeaconReject::Replay), "late packet refused: no window");
    assert_eq!(g.accept(&frame_for(&s, &golden_beacon(7)), 4), Err(BeaconReject::Replay));
    assert!(g.accept(&frame_for(&s, &golden_beacon(8)), 5).is_ok());
    let mut rebooted = golden_beacon(9);
    rebooted.boot += 1;
    assert_eq!(g.accept(&frame_for(&s, &rebooted), 6), Err(BeaconReject::Rejoin));
    assert_eq!(g.peer(3).unwrap().state, Some(BeaconState::RejoinRequired));
    assert_eq!(g.accept(&frame_for(&s, &golden_beacon(10)), 7), Err(BeaconReject::RejoinRequired));
}

#[test]
fn tampered_beacons_are_refused() {
    let golden = unhex(GOLDEN_FRAME);
    // Raw bit flips anywhere in the frame: header checks, checksums or the tag refuse every one.
    for i in 0..golden.len() {
        for bit in [0x01u8, 0x80] {
            let mut f = golden.clone();
            f[i] ^= bit;
            assert!(guard().accept(&f, 1).is_err(), "byte {i} bit {bit:#x}");
        }
    }
    // An attacker who also fixes the UDP checksum: every payload flip (header fields, body, tag) is refused.
    let mut payload = [0u8; 80];
    payload.copy_from_slice(parse_beacon_frame(&golden).unwrap().payload);
    for i in 0..80 {
        let mut p = payload;
        p[i] ^= 1;
        let r = guard().accept(&beacon_frame(3, &p, 1), 1);
        assert!(r.is_err(), "payload byte {i}");
        // Boot and sequence (24..40) pass every field rule, so only the tag catches them.
        if (24..40).contains(&i) {
            assert_eq!(r, Err(BeaconReject::BadMac), "payload byte {i}");
        }
    }
    let mut p = payload;
    p[70] ^= 0x40;
    assert_eq!(guard().accept(&beacon_frame(3, &p, 1), 1), Err(BeaconReject::BadMac), "MAC tag flip");
}

#[test]
fn wrong_swarm_key_is_refused() {
    let mut other = test_keys();
    other.beacon[0] ^= 0xff;
    let s = Swm1::new(3, 0x0102030405060708, other);
    assert_eq!(guard().accept(&frame_for(&s, &golden_beacon(1)), 1), Err(BeaconReject::BadMac));
    let mut wrong_run = test_keys();
    wrong_run.run[0] ^= 1;
    let mut b = golden_beacon(1);
    b.run = wrong_run.run;
    assert_eq!(guard().accept(&frame_for(&Swm1::new(3, 1, wrong_run), &b), 1), Err(BeaconReject::Run));
}

#[test]
fn truncated_beacons_are_refused_without_panic() {
    let golden = unhex(GOLDEN_FRAME);
    for n in 0..golden.len() { assert!(matches!(guard().accept(&golden[..n], 1), Err(BeaconReject::Frame(_)))); }
    let mut long = golden;
    long.push(0);
    assert!(guard().accept(&long, 1).is_err());
}

/// Request bytes produced by upstream test_swarm_http.py request() (lines 80-99, key bytes(range(32)), run
/// bytes(range(16)), src 1 boot 10, dst 3 boot 30) run in CPython: request(counter=1) and
/// request(b'/swarm/msg', msg(1), counter=2).
const Q1: &str = "474554202f737761726d2f73746174757320485454502f312e310d0a486f73743a2031302e37372e302e31333a383038300d0a436f6e6e656374696f6e3a20636c6f73650d0a582d537761726d3a20312f332f303030303030303030303030303030612f303030303030303030303030303031652f303030303030303030303030303030310d0a417574686f72697a6174696f6e3a204265617265722034356638366333303437346165336266353537623837313264386232383464650d0a0d0a";
const Q2: &str = "504f5354202f737761726d2f6d736720485454502f312e310d0a486f73743a2031302e37372e302e31333a383038300d0a436f6e6e656374696f6e3a20636c6f73650d0a436f6e74656e742d547970653a206170706c69636174696f6e2f6a736f6e0d0a436f6e74656e742d4c656e6774683a203130300d0a582d537761726d3a20312f332f303030303030303030303030303030612f303030303030303030303030303031652f303030303030303030303030303030320d0a417574686f72697a6174696f6e3a204265617265722037626331633666363732323065303433353864336538303032366365323036620d0a0d0a7b2276223a312c2266726f6d223a312c22746f223a332c226964223a312c227265706c795f746f223a302c22696e636964656e74223a302c226b696e64223a2261736b222c22686f7073223a312c22746578745f686578223a223530343934653437227d";
/// SWM1-R tag for a 202 receipt {"id":1,"queued":true} to Q2, computed the same way (http.inc sw_sign_r).
const R2_TAG: &str = "a55d4b4abb2c504edd0f9b5b169d4d66";

fn x(counter: u64) -> XSwarm { XSwarm { src: 1, dst: 3, src_boot: 10, dst_boot: 30, counter } }

#[test]
fn swm1_requests_are_byte_identical_to_the_upstream_builder() {
    let client = Swm1::new(1, 10, test_keys());
    let (q1, _) = client.sign_request(Route::Status, x(1), vec![]).unwrap();
    assert_eq!(hex(&q1.to_wire(0)), Q1);
    let body = br#"{"v":1,"from":1,"to":3,"id":1,"reply_to":0,"incident":0,"kind":"ask","hops":1,"text_hex":"50494e47"}"#.to_vec();
    let (q2, qhash) = client.sign_request(Route::Msg, x(2), body.clone()).unwrap();
    assert_eq!(hex(&q2.to_wire(0)), Q2);
    let server = Swm1::new(3, 30, test_keys());
    let parsed = parse_request(&unhex(Q2), 3).unwrap();
    assert_eq!(server.verify_request(&parsed), Some(qhash));
    let r = server.sign_response(&parsed.x, &qhash, 202, receipt(1).into_bytes()).unwrap();
    match &r { swarmhud_proto::rpc::Response::Signed { tag, .. } => assert_eq!(std::str::from_utf8(tag).unwrap(), R2_TAG), _ => unreachable!() }
    assert!(client.verify_response(&qhash, &r));
    let mut wrong = qhash;
    wrong[0] ^= 1;
    assert!(!client.verify_response(&wrong, &r), "response bound to its request digest");
}

#[test]
fn request_mutation_sweep_never_verifies() {
    // test_swarm_http.py lines 164-171: no single-byte mutation of a signed request is admitted.
    let server = Swm1::new(3, 30, test_keys());
    let q = unhex(Q2);
    for i in 0..q.len() {
        let mut m = q.clone();
        m[i] ^= 1;
        let ok = parse_request(&m, 3).ok().and_then(|p| server.verify_request(&p).map(|_| p));
        assert!(ok.is_none(), "byte {i} ({:?}) admitted", q[i] as char);
    }
    // Header (X-Swarm counter), payload (text_hex) and MAC tag tampering, and a forged all-'a' tag (line 163).
    let text = String::from_utf8(q.clone()).unwrap();
    for (a, b) in [("0000000000000002\r", "0000000000000003\r"), ("50494e47", "50494e48"), ("Bearer 7b", "Bearer 7c")] {
        let p = parse_request(text.replacen(a, b, 1).as_bytes(), 3).unwrap();
        assert_eq!(server.verify_request(&p), None, "{a} -> {b}");
    }
    let forged = format!("{}Bearer {}\r\n\r\n{}", text.split("Bearer ").next().unwrap(), "a".repeat(32), text.split("\r\n\r\n").nth(1).unwrap());
    assert_eq!(server.verify_request(&parse_request(forged.as_bytes(), 3).unwrap()), None);
}

#[test]
fn wrong_pair_key_request_is_refused() {
    let mut other = test_keys();
    other.pairs[1][5] ^= 1;
    let (q, _) = Swm1::new(1, 10, other).sign_request(Route::Status, x(9), vec![]).unwrap();
    assert_eq!(Swm1::new(3, 30, test_keys()).verify_request(&q), None);
}

#[test]
fn request_counters_follow_http_inc() {
    // test_swarm_http.py lines 134-140: a retry gets the identical answer; same counter with another body, an
    // older counter and counter 0 are refused (401).
    let mut slot = RpcSlot::default();
    let (h1, h2) = ([1u8; 32], [2u8; 32]);
    assert_eq!(slot.admit(1, &h1), Ok(Admit::Fresh));
    slot.cache(b"answer".to_vec());
    assert_eq!(slot.admit(1, &h1), Ok(Admit::Repeat(b"answer".to_vec())));
    assert_eq!(slot.admit(1, &h2), Err(CounterReject::Conflict));
    assert_eq!(slot.admit(0, &h2), Err(CounterReject::Zero));
    assert_eq!(slot.admit(5, &h2), Ok(Admit::Fresh), "gaps allowed");
    assert_eq!(slot.admit(4, &h1), Err(CounterReject::Stale), "reordered (older) request refused");
    assert_eq!(slot.admit(5, &h2), Err(CounterReject::Conflict), "no cached answer yet");
}

#[test]
fn message_ids_follow_messages_inc() {
    // test_swarm_http.py lines 173-177: the same message again gets the same receipt, an older id conflicts.
    let mut l = MsgLedger::default();
    let (a, b) = ([7u8; 32], [8u8; 32]);
    assert_eq!(l.check(1, &a), MsgCheck::Fresh);
    l.commit(1, a);
    assert_eq!(l.check(1, &a), MsgCheck::Duplicate);
    assert_eq!(l.check(1, &b), MsgCheck::Conflict);
    assert_eq!(l.check(2, &b), MsgCheck::Fresh);
    l.commit(2, b);
    assert_eq!(l.check(1, &a), MsgCheck::Conflict);
}
