//! Interop vectors copied from the upstream tests (alesha-pro/llm.asm, branch alesha-pro/baremetal-swarm, commit
//! 70add6f83a51872752da6662144d711e7972e56d). Paths are under 00-engine/baremetal/; line numbers refer to
//! that commit. Local blob hashes were checked against the upstream tree.

use swarmhud_proto::beacon::{node_ip, node_mac, Beacon, BeaconError, BEACON_LEN};
use swarmhud_proto::net::{beacon_frame, checksum, parse_beacon_frame, parse_tcp_frame, tcp_frame, tcp_flags, FrameError, TcpSegment};
use swarmhud_proto::rpc::{parse_receipt, parse_request, parse_response, q_mac_input, receipt, HttpError, Request, Response, Route, XSwarm};
use swarmhud_proto::serial::{parse_cinema, ready_line, tx_hmac, Cinema, SwStat, STAT_FIELDS};
use swarmhud_proto::{log, Kind, SwarmMsg};

fn unhex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }

/// tests/test_swarm.py lines 41-46: the literal golden Ethernet frame (key 00..1f, run 00..0f, boot
/// 0102030405060708, seq 1), 122 bytes.
pub const GOLDEN_FRAME: &str = concat!(
    "ffffffffffff02535700000308004500006c00014000401130270a4d000dffffffff",
    "a1dba1db00580c0d",
    "53574d3101020302000102030405060708090a0b0c0d0e0f0102030405060708",
    "00000000000000010a4d000d0253570000031f900065000c00000001c88fa686",
    "6cfba67cbeb48f2f11954f9b5b1ba7cd");

fn golden_beacon() -> Beacon {
    Beacon { class: 2, node: 3, health: 2, run: core::array::from_fn(|i| i as u8), boot: 0x0102030405060708, seq: 1,
             ip: node_ip(3), mac: node_mac(3), port: 8080, code: 101, flags: 12, slot_gen: 1, slot_crc: 0xc88fa686 }
}

#[test]
fn golden_beacon_body_and_frame_are_byte_identical() {
    let golden = unhex(GOLDEN_FRAME);
    assert_eq!(golden.len(), 122);
    let b = golden_beacon();
    assert_eq!(&b.body()[..], &golden[42..106], "64-byte body (swarm_ci.py packet() field order)");
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&golden[106..]);
    let beacon: [u8; BEACON_LEN] = b.with_tag(&tag);
    assert_eq!(beacon_frame(3, &beacon, 1), golden, "Ethernet/IPv4/UDP framing (swarm_ci.py frame(), ident 1)");
    let f = parse_beacon_frame(&golden).unwrap();
    assert_eq!((f.src_mac, f.src_ip), (node_mac(3), node_ip(3)));
    let (d, t) = Beacon::decode(f.payload).unwrap();
    assert_eq!((d, t), (b, tag));
    d.check_fields().unwrap();
}

#[test]
fn golden_frame_checksums_match_upstream() {
    let golden = unhex(GOLDEN_FRAME);
    assert_eq!(&golden[24..26], &[0x30, 0x27], "IPv4 checksum 0x3027");
    assert_eq!(&golden[40..42], &[0x0c, 0x0d], "UDP checksum 0x0c0d");
    assert_eq!(checksum(&golden[14..34]), 0);
}

#[test]
fn normal_beacon_matches_swarm_ci_packet_layout() {
    // tests/swarm_ci.py lines 40-47 packet(): non-fault nodes send class 1, health 1, code 0, flags 8, no slot.
    let b = Beacon { class: 1, node: 1, health: 1, run: [7; 16], boot: 9, seq: 4, ip: node_ip(1), mac: node_mac(1), port: 8080, code: 0, flags: 8, slot_gen: 0, slot_crc: 0 };
    let body = b.body();
    assert_eq!(&body[..8], b"SWM1\x01\x01\x01\x01");
    assert_eq!(&body[40..50], &[10, 77, 0, 11, 2, 0x53, 0x57, 0, 0, 1]);
    assert_eq!(&body[50..56], &[0x1f, 0x90, 0, 0, 0, 8]);
    b.check_fields().unwrap();
}

#[test]
fn beacon_field_rules_follow_sw_udp() {
    let ok = golden_beacon();
    let bad = |f: &dyn Fn(&mut Beacon), e: BeaconError| { let mut b = ok; f(&mut b); assert_eq!(b.check_fields(), Err(e)); };
    bad(&|b| b.node = 4, BeaconError::Node);
    bad(&|b| b.health = 1, BeaconError::Class);
    bad(&|b| { b.node = 2; b.ip = node_ip(2); b.mac = node_mac(2); }, BeaconError::Class);
    bad(&|b| { b.class = 1; b.health = 7; }, BeaconError::Health);
    bad(&|b| b.port = 8081, BeaconError::Port);
    bad(&|b| b.flags = 0x10, BeaconError::Flags);
    bad(&|b| b.slot_gen = 0, BeaconError::Slot);
    bad(&|b| b.mac[5] = 2, BeaconError::Mac);
    bad(&|b| b.ip[3] = 12, BeaconError::Ip);
    let mut wire = ok.with_tag(&[0; 16]);
    assert_eq!(Beacon::decode(&wire[..79]), Err(BeaconError::Length(79)));
    wire[4] = 2;
    assert_eq!(Beacon::decode(&wire), Err(BeaconError::Version));
}

#[test]
fn truncated_and_damaged_frames_are_refused_without_panic() {
    let golden = unhex(GOLDEN_FRAME);
    for n in 0..golden.len() {
        assert!(parse_beacon_frame(&golden[..n]).is_err());
        let _ = parse_tcp_frame(&golden[..n]);
    }
    for i in 0..106 {
        let mut g = golden.clone();
        g[i] ^= 1;
        // Ethernet/IP/UDP header bytes or the body: either the frame or the beacon checks fail; nothing panics.
        if let Ok(f) = parse_beacon_frame(&g) {
            let (b, _) = Beacon::decode(f.payload).unwrap_or((golden_beacon(), [0; 16]));
            let _ = b.check_fields();
        }
    }
    let mut g = golden.clone();
    g[24] ^= 1;
    assert_eq!(parse_beacon_frame(&g), Err(FrameError::IpChecksum));
    let mut g = golden;
    g[40] = 0;
    g[41] = 0;
    assert_eq!(parse_beacon_frame(&g), Err(FrameError::L4Checksum));
}

#[test]
fn tcp_frames_round_trip_with_upstream_header_layout() {
    let payload = b"GET /swarm/status HTTP/1.1\r\n";
    let seg = TcpSegment { src: 1, dst: 3, sport: 50001, dport: 8080, seq: 101, ack: 7, flags: tcp_flags::PSH | tcp_flags::ACK, payload };
    let f = tcp_frame(&seg);
    assert_eq!(&f[..12], &[2, 0x53, 0x57, 0, 0, 3, 2, 0x53, 0x57, 0, 0, 1]);
    assert_eq!(&f[14..24], &[0x45, 0, 0, 68, 0, 1, 0x40, 0, 64, 6]);
    assert_eq!(parse_tcp_frame(&f).unwrap(), seg);
    let small = tcp_frame(&TcpSegment { payload: b"", ..seg });
    assert_eq!(small.len(), 60, "test_swarm_http.py frame(): raw.ljust(60)");
    let mut bad = f.clone();
    let last = bad.len() - 1;
    bad[last] ^= 1;
    assert_eq!(parse_tcp_frame(&bad), Err(FrameError::L4Checksum));
}

/// tests/test_swarm_http.py lines 71-75 (key, run, sw_boot 30) and 80-99 request(): key bytes(range(32)), run bytes(range(16)), dst boot 30,
/// src 1 / boot 10; X-Swarm f'{src}/3/{boot:016x}/{30:016x}/{counter:016x}'.
fn http_x(counter: u64) -> XSwarm { XSwarm { src: 1, dst: 3, src_boot: 10, dst_boot: 30, counter } }

#[test]
fn x_swarm_and_q_mac_input_follow_the_upstream_request_builder() {
    let x = http_x(1);
    assert_eq!(x.value(), "1/3/000000000000000a/000000000000001e/0000000000000001");
    assert_eq!(XSwarm::parse(x.value().as_bytes()), Some(x));
    assert_eq!(XSwarm::parse(b"1/3/000000000000000A/000000000000001e/0000000000000001"), None, "lowercase hex only");
    assert_eq!(XSwarm::parse(b"x/3/000000000000000a/000000000000001e/0000000000000001"), None);
    let run: [u8; 16] = core::array::from_fn(|i| i as u8);
    let m = q_mac_input(&run, &x, Route::Status, b"");
    let mut want = b"SWM1-Q".to_vec();
    want.extend_from_slice(&run);
    want.extend_from_slice(&[1, 3]);
    want.extend_from_slice(&10u64.to_be_bytes());
    want.extend_from_slice(&30u64.to_be_bytes());
    want.extend_from_slice(&1u64.to_be_bytes());
    want.extend_from_slice(&[1, 13]);
    want.extend_from_slice(b"/swarm/status");
    want.extend_from_slice(&[10, 77, 0, 13, 0x1f, 0x90, 0, 0]);
    assert_eq!(m, want);
}

fn msg_body(i: u64) -> Vec<u8> {
    // tests/test_swarm_http.py lines 105-107 msg(i).
    SwarmMsg { from: 1, to: 3, id: i, reply_to: 0, incident: 0, kind: Kind::Ask, hops: 1, text: b"PING".to_vec() }.to_json().into_bytes()
}

#[test]
fn request_text_and_strict_parse() {
    assert_eq!(String::from_utf8(msg_body(1)).unwrap(), r#"{"v":1,"from":1,"to":3,"id":1,"reply_to":0,"incident":0,"kind":"ask","hops":1,"text_hex":"50494e47"}"#);
    let q = Request { route: Route::Msg, x: http_x(2), tag: [b'a'; 32], body: msg_body(1) };
    let w = q.to_wire(0);
    let text = String::from_utf8(w.clone()).unwrap();
    assert!(text.starts_with("POST /swarm/msg HTTP/1.1\r\nHost: 10.77.0.13:8080\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 100\r\nX-Swarm: 1/3/"), "{text}");
    assert_eq!(parse_request(&w, 3), Ok(q.clone()));
    // Every strict prefix is incomplete (test_swarm_http.py lines 131-133).
    for i in 0..w.len() { assert_eq!(parse_request(&w[..i], 3), Err(HttpError::Incomplete), "prefix {i}"); }
    let g = Request { route: Route::Status, x: http_x(1), tag: [b'0'; 32], body: vec![] };
    let padded = g.to_wire(512);
    assert_eq!(padded.len(), 512, "request(pad=512) is exactly 512 bytes");
    assert_eq!(parse_request(&padded, 3), Ok(g.clone()));
    assert_eq!(parse_request(&g.to_wire(513), 3), Err(HttpError::Status(413)), "header block over 512 bytes");
    // Mutations from test_swarm_http.py lines 148-157 that the text parser refuses.
    for (a, b, code) in [("0.13:", "0.12:", 400u16), ("POST", "PUT", 400), ("/msg ", "/msg? ", 400), ("application/json", "text/plain", 415),
                         ("Host:", "Host: bad\r\nHost:", 400), ("X-Swarm:", "X-Swarm: x\r\nX-Swarm:", 400),
                         ("Content-Length:", "Content-Length: 1\r\nContent-Length:", 400), ("Content-Length:", "Transfer-Encoding: chunked\r\nContent-Length:", 400),
                         ("Connection:", "Expect: 100-continue\r\nConnection:", 400), ("Content-Length: ", "Content-Length: 0", 400)] {
        let m = text.replacen(a, b, 1);
        assert_eq!(parse_request(m.as_bytes(), 3), Err(HttpError::Status(code)), "{a} -> {b}");
    }
    let mut extra = w.clone();
    extra.push(b'x');
    assert_eq!(parse_request(&extra, 3), Err(HttpError::Status(400)));
    let big = Request { route: Route::Msg, x: http_x(3), tag: [b'0'; 32], body: vec![b'0'; 769] };
    assert_eq!(parse_request(&big.to_wire(0), 3), Err(HttpError::Status(413)), "769-byte body");
    let full = Request { route: Route::Msg, x: http_x(3), tag: [b'0'; 32], body: vec![b'0'; 768] }.to_wire(512);
    assert_eq!(full.len(), 1280);
    assert!(parse_request(&full, 3).is_ok());
    let mut over = full;
    over.push(b'0');
    assert_eq!(parse_request(&over, 3), Err(HttpError::Status(413)));
}

#[test]
fn responses_and_receipts() {
    let x = http_x(5);
    let r = Response::Signed { code: 202, x, tag: [b'f'; 32], body: receipt(1).into_bytes() };
    let w = r.to_wire();
    assert_eq!(String::from_utf8(w.clone()).unwrap(), format!("HTTP/1.1 202 Swarm\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 22\r\nX-Swarm: {}\r\nX-Swarm-Auth: {}\r\n\r\n{{\"id\":1,\"queued\":true}}", x.value(), "f".repeat(32)));
    assert_eq!(parse_response(&w, &x), Ok(r));
    assert!(parse_response(&w, &http_x(6)).is_err(), "X-Swarm must echo the request");
    let e = Response::Error(401);
    assert_eq!(e.to_wire(), b"HTTP/1.1 401 Error\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(parse_response(&e.to_wire(), &x), Ok(e));
    assert_eq!(parse_receipt(br#"{"id":7,"queued":true}"#), Some(7));
    assert_eq!(parse_receipt(br#"{"id":07,"queued":true}"#), None);
}

#[test]
fn log_lines_match_upstream_formats() {
    // swarm/sim.inc sim_ready / sim_stat; tests/swarm_ci.py lines 19-22 FIELDS (23 + 3 x 3 = 32).
    assert_eq!(STAT_FIELDS.len(), 32);
    assert_eq!(ready_line("8086:100E", 3), "SW READY 8086:100E 3");
    let mut s = SwStat::default();
    s.set("accepted", 12);
    s.set("q3", 9);
    let line = s.line();
    assert!(line.starts_with("SW STAT 0 0 0"));
    assert_eq!(line.split(' ').count(), 34);
    let p = SwStat::parse(&format!("noise {line}")).unwrap();
    assert_eq!((p.get("accepted"), p.get("q3")), (12, 9));
    assert!(SwStat::parse("SW STAT 1 2 3").is_err());
    // swarm/cinema_view.inc.
    assert_eq!(log::rx_hmac_ok(Kind::Sos, 3), "[RX SOS <- Node 3] HMAC OK");
    assert_eq!(tx_hmac(Kind::Sos, 1), "[TX SOS -> NODE 01] HMAC-SHA256");
    assert_eq!(tx_hmac(Kind::Patch, 3), "[TX PATCH -> NODE 03] HMAC-SHA256");
    assert_eq!(parse_cinema("[RX <- Node 2] HMAC OK"), Some(Cinema::Rx(None, 2)));
    assert_eq!(parse_cinema("[RX SOS <- Node 3] HMAC OK"), Some(Cinema::Rx(Some(Kind::Sos), 3)));
    assert_eq!(parse_cinema("[TX ASK -> NODE 02] HMAC-SHA256"), Some(Cinema::Tx(Kind::Ask, 2)));
    assert_eq!(parse_cinema("[TX ASK -> NODE 2] HMAC-SHA256"), None);
}
