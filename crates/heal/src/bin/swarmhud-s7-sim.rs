//! swarmhud-s7-sim: the S7 tps_bar incident on three node processes and three simulated links (Unix-domain switches
//! from S5; no real interface, no TCP/UDP port except the Witness's GET /swarm/status listener on 127.0.0.1).
//!
//! run `<dir>` [scenario ...]        run scenarios (default: all) in `<dir>/<scenario>/` and check them (exit 0 = all pass)
//! switch `<sock>` `<kind>` `<t0>` `<sched>`
//! node `<dir>` `<id>` `<keys>` `<boot>` `<t0>` `<end>` `<scenario>`
//! attack `<dir>` `<t0>` `<end>` `<scenario>`
//!
//! Scenarios: heal, bad-patch, forged, replay, disagree, drop-doctor, drop-witness, failover.
//! Keys: a fresh swarm key file per scenario (deleted at the end); nodes derive the repair key from it. No Keychain.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use swarmhud_heal::status_http;
use swarmhud_heal::*;
use swarmhud_proto::beacon::Beacon;
use swarmhud_proto::net::{parse_tcp_frame, tcp_flags, tcp_frame, TcpSegment, BEACON_FRAME_LEN};
use swarmhud_proto::rpc::{Route, XSwarm};
use swarmhud_proto::{Kind, SwarmMsg, HTTP_PORT};
use swarmhud_repair::repair_key;
use swarmhud_signing::keys::os_random;
use swarmhud_signing::{SwarmKeys, Swm1};
use swarmhud_transport::link::{encode, Role, UnixLink};
use swarmhud_transport::multilink::{rank, LinkPolicy, MultiLinkNode, Out as Frame};
use swarmhud_transport::node::{NodeConfig, SwarmNode};
use swarmhud_transport::simkit::{read_keys, write_keys, Kids, Res};
use swarmhud_transport::switch::{connect_node, epoch_ms, parse_schedule, run_switch};
use swarmhud_transport::LinkKind;

const KINDS: [(LinkKind, &str); 3] = [(LinkKind::Thunderbolt, "tb"), (LinkKind::Ethernet, "eth"), (LinkKind::WiFi, "wifi")];
/// All scenarios in run order.
pub const SCENARIOS: [&str; 8] = ["heal", "bad-patch", "forged", "replay", "disagree", "drop-doctor", "drop-witness", "failover"];
/// Owner self-test time (ms after t0); peers are SEEN well before.
const SELFTEST_AT: u64 = 1000;
/// Doctor "think" time before each patch.
const THINK_MS: u64 = 1200;
/// How long a dropped node stays disconnected.
const DARK_MS: u64 = 5500;

fn end_of(s: &str) -> u64 { match s { "heal" => 6000, "replay" => 8000, "disagree" => 7000, "failover" => 8000, "drop-doctor" | "drop-witness" => 16_000, _ => 10_000 } }
fn schedule(s: &str, name: &str) -> String {
    let end = end_of(s) + 500;
    match (s, name) {
        ("failover", "tb") => format!("1700:cut,{end}:quit"),
        _ => format!("{end}:quit"),
    }
}

/// The CLI help (--help on stdout; after a usage error on stderr with exit code 2).
fn usage() -> String {
    format!("usage: swarmhud-s7-sim run <dir> [SCENARIO ...]   (default: all of {})\n  internal, spawned by run: switch <sock> <kind> <t0> <schedule> | node <dir> <id> <keyfile> <boot-hex> <t0> <end> <scenario> | attack <dir> <t0> <end> <scenario>", SCENARIOS.join(" "))
}

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().collect();
    let rest = if a.len() > 2 { &a[2..] } else { &[] };
    let r = match a.get(1).map(String::as_str) {
        Some("run") => run(rest),
        Some("switch") => switch(rest),
        Some("node") => node(rest),
        Some("attack") => attack(rest),
        Some("-h" | "--help" | "help") => { println!("{}", usage()); return ExitCode::SUCCESS; }
        Some(c) => { eprintln!("swarmhud-s7-sim: unknown command '{c}'\n{}", usage()); return ExitCode::from(2); }
        None => { eprintln!("{}", usage()); return ExitCode::from(2); }
    };
    match r { Ok(()) => ExitCode::SUCCESS, Err(e) => { eprintln!("swarmhud-s7-sim: {e}"); ExitCode::FAILURE } }
}

fn arg(a: &[String], i: usize) -> Res<&str> { a.get(i).map(String::as_str).ok_or_else(|| format!("missing argument {} (see --help)", i + 1).into()) }
fn random_u64() -> Res<u64> { let mut b = [0u8; 8]; os_random(&mut b)?; Ok(u64::from_be_bytes(b)) }
fn rel(t0: u64) -> u64 { epoch_ms().saturating_sub(t0) }
fn sock(dir: &Path, name: &str) -> PathBuf { dir.join(format!("{name}.sock")) }

fn run(a: &[String]) -> Res<()> {
    let root = PathBuf::from(arg(a, 0)?);
    let list: Vec<String> = if a.len() > 1 { a[1..].to_vec() } else { SCENARIOS.iter().map(|s| s.to_string()).collect() };
    fs::create_dir_all(&root)?;
    let mut summary = String::new();
    let mut failed = 0;
    for s in &list {
        if !SCENARIOS.contains(&s.as_str()) { return Err(format!("unknown scenario {s}").into()); }
        let dir = root.join(s);
        if dir.exists() { fs::remove_dir_all(&dir)?; }
        fs::create_dir_all(&dir)?;
        let w = Instant::now();
        let (lines, f) = match scenario(&dir, s) { Ok(c) => c, Err(e) => (vec![format!("FAIL {s}: {e}")], 1) };
        failed += f;
        let head = format!("== {s}: {} ({} checks, {} failed, {:.1} s)", if f == 0 { "PASS" } else { "FAIL" }, lines.len(), f, w.elapsed().as_secs_f64());
        println!("{head}");
        for l in &lines { println!("  {l}"); }
        summary.push_str(&head); summary.push('\n');
        for l in &lines { summary.push_str("  "); summary.push_str(l); summary.push('\n'); }
    }
    summary.push_str(&format!("S7_SIM {} scenarios={} failed_checks={failed}\n", if failed == 0 { "PASS" } else { "FAIL" }, list.len()));
    println!("S7_SIM {} scenarios={} failed_checks={failed}", if failed == 0 { "PASS" } else { "FAIL" }, list.len());
    fs::write(root.join("summary.txt"), summary)?;
    if failed == 0 { Ok(()) } else { Err(format!("{failed} checks failed").into()) }
}

fn scenario(dir: &Path, s: &str) -> Res<(Vec<String>, usize)> {
    let keyfile = dir.join("swarm.keys");
    write_keys(&keyfile, &SwarmKeys::generate()?)?;
    let mut boots = [0u64; 3];
    while boots.contains(&0) || boots[0] == boots[1] || boots[1] == boots[2] || boots[0] == boots[2] { for b in boots.iter_mut() { *b = random_u64()?; } }
    let end = end_of(s);
    let t0 = epoch_ms() + 800;
    let p = |x: &Path| x.display().to_string();
    let mut kids = Kids::default();
    for (_, name) in KINDS {
        kids.spawn(dir, &format!("switch_{name}"), &["switch".into(), p(&sock(dir, name)), name.into(), t0.to_string(), schedule(s, name)])?;
    }
    let w = Instant::now();
    while KINDS.iter().any(|(_, n)| !sock(dir, n).exists()) {
        if w.elapsed() > Duration::from_secs(3) { return Err("switches did not start".into()); }
        std::thread::sleep(Duration::from_millis(10));
    }
    for id in 1..=3u8 {
        kids.spawn(dir, &format!("node{id:02}"), &["node".into(), p(dir), id.to_string(), p(&keyfile), format!("{:016x}", boots[usize::from(id - 1)]), t0.to_string(), end.to_string(), s.into()])?;
    }
    if matches!(s, "forged" | "replay") { kids.spawn(dir, "attack", &["attack".into(), p(dir), t0.to_string(), end.to_string(), s.into()])?; }
    // Poll GET /swarm/status on the Witness's loopback port while the scenario runs.
    let stop = Arc::new(AtomicBool::new(false));
    let poll = { let (dir, stop) = (dir.to_path_buf(), stop.clone()); std::thread::spawn(move || poll_status(&dir, t0, stop)) };
    let codes = kids.wait_all(Instant::now() + Duration::from_millis(end + 15_000));
    stop.store(true, Ordering::Relaxed);
    let polled = poll.join().map_err(|_| "poll thread")?;
    drop(kids);
    let _ = fs::remove_file(&keyfile);
    for (_, n) in KINDS { let _ = fs::remove_file(sock(dir, n)); }
    let codes = codes?;
    check(dir, s, &codes, polled)
}

/// (requests, distinct bodies, 404 check ok, last body)
struct Polled { gets: u64, changes: u64, not_found_ok: bool, port: u16 }

fn poll_status(dir: &Path, t0: u64, stop: Arc<AtomicBool>) -> Polled {
    let mut out = Polled { gets: 0, changes: 0, not_found_ok: false, port: 0 };
    let mut tl = File::create(dir.join("status_timeline.txt")).ok();
    let mut last = String::new();
    let mut probed = false;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
        if out.port == 0 { out.port = fs::read_to_string(dir.join("node02.port")).ok().and_then(|p| p.trim().parse().ok()).unwrap_or(0); continue; }
        let Ok((code, body)) = status_http::get(out.port, "/swarm/status") else { continue };
        out.gets += 1;
        if code == 200 && body != last {
            out.changes += 1;
            if let Some(f) = tl.as_mut() { let _ = writeln!(f, "{} {}", rel(t0), body); }
            let _ = fs::write(dir.join("status.json"), format!("{body}\n"));
            last = body;
        }
        if !probed { probed = true; out.not_found_ok = matches!(status_http::get(out.port, "/swarm/fault"), Ok((404, _))); }
    }
    out
}

fn switch(a: &[String]) -> Res<()> {
    let path = PathBuf::from(arg(a, 0)?);
    let name = arg(a, 1)?.to_string();
    let t0: u64 = arg(a, 2)?.parse()?;
    let sched = parse_schedule(arg(a, 3)?).ok_or("bad schedule")?;
    let l = UnixListener::bind(&path)?;
    let rep = run_switch(l, t0, sched);
    let _ = fs::remove_file(&path);
    let rep = rep?;
    for line in &rep.log { println!("{line}"); }
    println!("SWITCH {name} clients={} frames={} delivered={} dropped_frames={} bad={}", rep.stats.clients, rep.stats.frames, rep.stats.delivered, rep.dropped_frames, rep.stats.dropped);
    Ok(())
}

enum Ev { Up(LinkKind, UnixStream), Down(LinkKind), Frame(LinkKind, Vec<u8>) }

/// One link connection; while dark is set the node is disconnected (socket closed, no reconnect).
fn link_thread(kind: LinkKind, path: PathBuf, id: u8, tx: mpsc::Sender<Ev>, end: Instant, dark: Arc<AtomicBool>) {
    while Instant::now() < end {
        if dark.load(Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(10)); continue; }
        let Ok((mut s, mut r)) = connect_node(&path, id, Duration::from_millis(200)) else { std::thread::sleep(Duration::from_millis(20)); continue; };
        let Ok(w) = s.try_clone() else { continue };
        if tx.send(Ev::Up(kind, w)).is_err() { return; }
        let _ = s.set_read_timeout(Some(Duration::from_millis(50)));
        let mut b = [0u8; 4096];
        'read: loop {
            loop {
                match r.next_frame() {
                    Ok(Some(f)) => { if tx.send(Ev::Frame(kind, f)).is_err() { return; } }
                    Ok(None) => break,
                    Err(_) => break 'read,
                }
            }
            if Instant::now() > end || dark.load(Ordering::Relaxed) { break; }
            match s.read(&mut b) {
                Ok(0) => break,
                Ok(n) => r.push(&b[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
        let _ = s.shutdown(std::net::Shutdown::Both);
        if tx.send(Ev::Down(kind)).is_err() { return; }
    }
}

struct Io { writers: [Option<UnixStream>; 3], s7: File, events: File, log: File, ne: usize, nl: usize, nf: usize, write_fail: u64 }

impl Io {
    fn put(&mut self, ml: &mut MultiLinkNode, outs: Vec<Frame>, now: u64) {
        for (k, f) in outs {
            let i = rank(k);
            let ok = match (&mut self.writers[i], encode(&f)) { (Some(w), Ok(bytes)) => w.write_all(&bytes).is_ok(), _ => false };
            if !ok {
                self.write_fail += 1;
                if self.writers[i].take().is_some() { let more = ml.carrier(k, false, now); self.put(ml, more, now); }
            }
        }
    }
    fn flush(&mut self, ep: &Endpoint) -> Res<()> {
        for l in &ep.log[self.nf..] { writeln!(self.s7, "{l}")?; }
        for l in &ep.ml.node.events[self.ne..] { writeln!(self.events, "{l}")?; }
        for l in &ep.ml.node.log[self.nl..] { writeln!(self.log, "{l}")?; }
        self.nf = ep.log.len(); self.ne = ep.ml.node.events.len(); self.nl = ep.ml.node.log.len();
        Ok(())
    }
}

fn node(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let id: u8 = arg(a, 1)?.parse()?;
    let keys = read_keys(Path::new(arg(a, 2)?))?;
    let boot = u64::from_str_radix(arg(a, 3)?, 16)?;
    let t0: u64 = arg(a, 4)?.parse()?;
    let end: u64 = arg(a, 5)?.parse()?;
    let sc = arg(a, 6)?.to_string();
    let key = repair_key(&keys);
    let f = |ext: &str| File::create(dir.join(format!("node{id:02}.{ext}")));
    let mut io = Io { writers: [None, None, None], s7: f("s7")?, events: f("events")?, log: f("log")?, ne: 0, nl: 0, nf: 0, write_fail: 0 };
    let policy = LinkPolicy::default();
    let ml = MultiLinkNode::new(SwarmNode::new(NodeConfig { id, mask: 7, boot, fault: id == OWNER }, keys), policy);
    let agent: Box<dyn Agent> = match id {
        DOCTOR => Box::new(Doctor::new(key, match sc.as_str() { "bad-patch" | "replay" => DoctorMode::BadFirst, "forged" => DoctorMode::ForgeFirst, _ => DoctorMode::Good }, THINK_MS)),
        WITNESS => Box::new(Witness::new(key, 0)?),
        _ => Box::new(Owner::new(key, OwnerFaults { wrong_claim_witness: sc == "disagree" }, SELFTEST_AT)?),
    };
    let mut ep = Endpoint::new(ml, agent);
    ep.ml.node.ready("UNIX:TB+ETH+WIFI");
    // Witness: GET /swarm/status on 127.0.0.1:<ephemeral>.
    let body = Arc::new(Mutex::new(String::from("{}")));
    let stop = Arc::new(AtomicBool::new(false));
    let server = if id == WITNESS {
        let l = status_http::bind_loopback()?;
        let addr = l.local_addr()?;
        fs::write(dir.join("node02.port"), addr.port().to_string())?;
        ep.log.push(format!("0 S7 HTTP listening {addr} GET /swarm/status (loopback only)"));
        let (b, s) = (body.clone(), stop.clone());
        Some(std::thread::spawn(move || status_http::serve(l, b, s)))
    } else { None };
    let wall_end = Instant::now() + Duration::from_millis((t0 + end).saturating_sub(epoch_ms()) + 200);
    let dark = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    for (k, n) in KINDS {
        let (tx, path, dark) = (tx.clone(), sock(&dir, n), dark.clone());
        std::thread::spawn(move || link_thread(k, path, id, tx, wall_end, dark));
    }
    drop(tx);
    let drop_me = (sc == "drop-doctor" && id == DOCTOR) || (sc == "drop-witness" && id == WITNESS);
    let mut dark_until: Option<u64> = None;
    let mut dropped = false;
    let (mut next_beacon, mut next_tick, mut next_status) = (0u64, 0u64, 0u64);
    while rel(t0) < end {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(3)) {
            let now = rel(t0);
            let outs = match ev {
                Ev::Up(k, w) => { if dark_until.is_some() { Vec::new() } else { io.writers[rank(k)] = Some(w); ep.ml.carrier(k, true, now) } }
                Ev::Down(k) => { if io.writers[rank(k)].take().is_some() { ep.ml.carrier(k, false, now) } else { Vec::new() } }
                Ev::Frame(k, fr) => if dark_until.is_some() { Vec::new() } else { ep.ml.on_frame(k, &fr, now) },
            };
            io.put(&mut ep.ml, outs, now);
        }
        let now = rel(t0);
        if epoch_ms() < t0 { continue; }
        if let Some(u) = dark_until {
            if now < u { continue; }
            dark_until = None;
            dark.store(false, Ordering::Relaxed);
            ep.log.push(format!("{now} S7 REJOIN node={id} (links reconnecting)"));
        }
        if now >= next_beacon { let o = ep.ml.beacon(); io.put(&mut ep.ml, o, now); next_beacon = now + policy.heartbeat_ms; }
        if now >= next_tick { let o = ep.ml.tick(now); io.put(&mut ep.ml, o, now); next_tick = now + 10; }
        let o = ep.step(now);
        io.put(&mut ep.ml, o, now);
        // Fault injection: drop mid-exchange (Doctor right after the SOS, Witness right after the module copy).
        if drop_me && !dropped {
            let trigger = ep.log.iter().any(|l| if id == DOCTOR { l.contains("S7 SOS verified") } else { false })
                || (id == WITNESS && ep.ml.node.inbox.iter().any(|m| m.text.starts_with(b"WITNESS")));
            if trigger {
                dropped = true;
                dark.store(true, Ordering::Relaxed);
                for (k, _) in KINDS { if io.writers[rank(k)].take().is_some() { let _ = ep.ml.carrier(k, false, now); } }
                dark_until = Some(now + DARK_MS);
                ep.log.push(format!("{now} S7 DROP node={id} disconnected all links for {DARK_MS} ms (mid-exchange)"));
            }
        }
        if id == WITNESS && now >= next_status {
            let peers = (1..=3u8).filter(|p| *p != id && ep.ml.node.peer_seen(*p)).count() as u32;
            if let (Some(j), Ok(mut b)) = (ep.agent.status_json(now, peers), body.lock()) { *b = j; }
            next_status = now + 50;
        }
        io.flush(&ep)?;
    }
    let now = rel(t0);
    let fin = final_line(&ep, now);
    ep.log.push(fin);
    let s = ep.ml.stats;
    ep.ml.node.events.push(format!("{now} STATS copies={} sent_tb={} sent_eth={} sent_wifi={} unroutable={} resent_on_switch={} switches={} write_fail={} retries={} rpc_refused={} records={}",
        s.copies, s.sent[0], s.sent[1], s.sent[2], s.unroutable, s.resent_on_switch, ep.ml.sel.switches.len(), io.write_fail, ep.ml.node.stats.retries, ep.ml.node.stats.rpc_refused, ep.ml.node.stats.records));
    io.flush(&ep)?;
    stop.store(true, Ordering::Relaxed);
    if let Some(h) = server { let _ = h.join(); }
    Ok(())
}

fn final_line(ep: &Endpoint, now: u64) -> String {
    let a = ep.agent.as_any();
    if let Some(o) = a.downcast_ref::<Owner>() {
        let st = o.slot.status();
        format!("{now} S7 FINAL owner state={:?} bank={:?} gen={} crc={:08x} installs={} refusals={} rollbacks={} ignored={}", o.state, st.active, st.generation, st.crc32.unwrap_or(0), o.installs, o.refusals, o.rollbacks, o.ignored)
    } else if let Some(d) = a.downcast_ref::<Doctor>() {
        format!("{now} S7 FINAL doctor sos_seen={} patches={} result={}", d.sos_seen, d.patches, d.result.clone().unwrap_or_else(|| "-".into()))
    } else if let Some(w) = a.downcast_ref::<Witness>() {
        let r = &w.record;
        format!("{now} S7 FINAL witness state={} bank={} gen={} crc={:08x} verdicts={}", r.state, r.bank, r.gen, r.crc, r.verdicts)
    } else { format!("{now} S7 FINAL") }
}

fn find(h: &[u8], n: &[u8]) -> bool { h.windows(n.len()).any(|w| w == n) }

/// Attacker on all three links (tap): forged SOS / PATCH with a wrong key, or replays of the real SOS and PATCH.
fn attack(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let t0: u64 = arg(a, 1)?.parse()?;
    let end: u64 = arg(a, 2)?.parse()?;
    let sc = arg(a, 3)?.to_string();
    let mut log = File::create(dir.join("attack.log"))?;
    let mut taps: Vec<(LinkKind, UnixLink)> = Vec::new();
    for (k, n) in KINDS { taps.push((k, UnixLink::connect(&sock(&dir, n), 9, Role::Tap)?)); }
    let mut wrong = SwarmKeys::generate()?;
    wrong.run = [0; 16];
    let mut requests: Vec<(LinkKind, u64, Vec<u8>)> = Vec::new();
    let mut boots = [0u64; 3];
    let mut step = 0;
    while rel(t0) < end {
        for (k, t) in taps.iter_mut() {
            if let Ok(Some(f)) = t.recv(Duration::from_millis(1)) {
                // Boot ids are public: every beacon carries its sender's.
                if f.len() == BEACON_FRAME_LEN && f[0] == 0xff {
                    if let Ok((bc, _)) = Beacon::decode(&f[42..122]) { if (1..=3).contains(&bc.node) { boots[usize::from(bc.node - 1)] = bc.boot; } }
                    continue;
                }
                if let Ok(s) = parse_tcp_frame(&f) {
                    if s.dport == HTTP_PORT {
                        if let Some(i) = s.payload.windows(9).position(|w| w == b"X-Swarm: ") {
                            if let Some(x) = s.payload.get(i + 9..i + 9 + 54).and_then(XSwarm::parse) { boots[usize::from(x.src - 1)] = x.src_boot; boots[usize::from(x.dst - 1)] = x.dst_boot; }
                        }
                        requests.push((*k, rel(t0), f));
                    }
                }
            }
        }
        let now = rel(t0);
        let forged = |from: u8, to: u8, kind: Kind, text: &str| -> Option<Vec<u8>> {
            let x = XSwarm { src: from, dst: to, src_boot: boots[usize::from(from - 1)], dst_boot: boots[usize::from(to - 1)], counter: 1_000_000 };
            if x.src_boot == 0 || x.dst_boot == 0 { return None; }
            let msg = SwarmMsg { from, to, id: 9000, reply_to: 0, incident: 1, kind, hops: 0, text: text.as_bytes().to_vec() };
            let (q, _) = Swm1::new(from, x.src_boot, wrong.clone()).sign_request(Route::Msg, x, msg.to_json().into_bytes())?;
            Some(tcp_frame(&TcpSegment { src: from, dst: to, sport: 49152 + u16::from(from) * 16 + u16::from(to), dport: HTTP_PORT, seq: 7, ack: 0,
                flags: tcp_flags::PSH | tcp_flags::ACK | tcp_flags::FIN, payload: &q.to_wire(0) }))
        };
        let first = |s: u8, d: u8, needle: &[u8]| requests.iter().find(|(_, _, f)| f[11] == s && f[5] == d && find(f, needle)).map(|x| x.2.clone());
        let mut send: Vec<(LinkKind, Vec<u8>)> = Vec::new();
        let name = match (sc.as_str(), step) {
            ("forged", 0) if now >= 700 => {
                if let Some(f) = forged(3, 1, Kind::Sos, "SOS tps_bar fail=2501/2501 bank=A gen=1 crc=00000000 src=forged vec=25:1:0") { send.push((LinkKind::Thunderbolt, f)); }
                "forged SOS 3->1 (wrong pair key) on TB -> node 01 expect 401 BadMac, no patch"
            }
            ("forged", 1) if now >= 1500 => {
                let m = swarmhud_repair::SignedModule::sign(&[0x42; 32], swarmhud_repair::fixtures::BUGGY_WASM.to_vec());
                let t = swarmhud_heal::wire::chunks("PATCH", &m).remove(0);
                if let Some(f) = forged(1, 3, Kind::Note, &t) { send.push((LinkKind::Thunderbolt, f)); }
                "forged PATCH 1->3 (wrong pair key) on TB -> node 03 expect 401 BadMac, no install"
            }
            ("replay", 0) if now >= 5000 => {
                if let Some(f) = first(3, 1, br#""kind":"sos""#) { send.push((LinkKind::Ethernet, f)); }
                "replay captured SOS 3->1 on ETH -> node 01 expect 401 Replay, no second patch"
            }
            ("replay", 1) if now >= 5300 => {
                if let Some(f) = first(1, 3, br#""to":3,"id":1,"#) { send.push((LinkKind::WiFi, f)); }
                "replay captured PATCH 1->3 on WIFI -> node 03 expect 401 Replay, no second install"
            }
            ("replay", 2) if now >= 5600 => {
                if let Some(f) = first(3, 1, br#""kind":"result""#) { send.push((LinkKind::Thunderbolt, f)); }
                "replay captured RESULT REFUSED 3->1 on TB -> node 01 expect 401 Replay, no second corrected patch"
            }
            _ => { continue; }
        };
        writeln!(log, "{now} ATTACK {name} frames={}", send.len())?;
        for (k, f) in send { taps[rank(k)].1.send(&f)?; }
        step += 1;
    }
    writeln!(log, "{} DONE captured requests={}", rel(t0), requests.len())?;
    Ok(())
}

// ---------------------------------------------------------------- checks

struct Checks { lines: Vec<String>, failed: usize }
impl Checks {
    fn c(&mut self, ok: bool, what: impl Into<String>) { if !ok { self.failed += 1; } self.lines.push(format!("{} {}", if ok { "PASS" } else { "FAIL" }, what.into())); }
}

fn rd(dir: &Path, f: &str) -> String { fs::read_to_string(dir.join(f)).unwrap_or_default() }
fn has(t: &str, n: &str) -> bool { t.contains(n) }
fn count(t: &str, n: &str) -> usize { t.lines().filter(|l| l.contains(n)).count() }
/// Time (ms, first field) of the first line containing n.
fn at(t: &str, n: &str) -> Option<u64> { t.lines().find(|l| l.contains(n)).and_then(|l| l.split_whitespace().next()?.parse().ok()) }
fn d(a: Option<u64>, b: Option<u64>) -> String { match (a, b) { (Some(a), Some(b)) if b >= a => format!("{}", b - a), _ => "?".into() } }

fn check(dir: &Path, s: &str, codes: &[(String, Option<i32>)], p: Polled) -> Res<(Vec<String>, usize)> {
    let (o, dr, w) = (rd(dir, "node03.s7"), rd(dir, "node01.s7"), rd(dir, "node02.s7"));
    let (oe, de, we) = (rd(dir, "node03.events"), rd(dir, "node01.events"), rd(dir, "node02.events"));
    let st = rd(dir, "status.json");
    let mut c = Checks { lines: Vec::new(), failed: 0 };
    c.c(codes.iter().all(|(_, k)| *k == Some(0)), format!("all processes exited 0: {:?}", codes.iter().map(|(n, k)| format!("{n}={}", k.map(|k| k.to_string()).unwrap_or("-".into()))).collect::<Vec<_>>()));
    c.c(has(&o, "S7 SELFTEST bank=A gen=1 forward=26/2501 reverse=26/2501 failed=2475"), "owner self-test of the factory image: 2475/2501 failed (forward and reverse)");
    c.c(has(&dr, "S7 SOS verified from=3 fail=2475/2501 bank=A gen=1") && has(&dr, "src=x/2500*100 vectors=5"), "doctor verified the signed SOS (source snippet + 5 failing vectors)");
    c.c(p.port > 0 && p.gets > 0 && p.not_found_ok, format!("GET /swarm/status on 127.0.0.1:{} answered {} times ({} distinct bodies); GET /swarm/fault -> 404", p.port, p.gets, p.changes));
    let fin = |t: &str| t.lines().rev().find(|l| l.contains("S7 FINAL")).unwrap_or("").to_string();
    let healed = |c: &mut Checks, gen: u64| {
        c.c(has(&o, &format!("FINAL owner state=Healed bank=B gen={gen} crc=addd3577")), format!("owner healed: bank B gen {gen} crc32 addd3577 ({})", fin(&o)));
        c.c(has(&w, &format!("VERIFY AGREE gen={gen} crc=addd3577 forward=2501 reverse=2501")), "witness re-ran 2501+2501 vectors independently: AGREE");
        c.c(has(&st, &format!(r#""verify":{{"state":"VERIFIED","owner":3,"slot":"tps_bar","bank":"B","gen":{gen},"crc32":"addd3577""#)), "GET /swarm/status reports VERIFIED bank B");
        c.c(has(&dr, "RESULT from=3 state=HEALED"), "doctor got the signed RESULT HEALED");
    };
    match s {
        "heal" => {
            healed(&mut c, 2);
            c.c(has(&o, "INSTALL bank=A->B gen=1->2") && has(&o, "forward=2501/2501 reverse=2501/2501"), "owner S6 swap A->B gen 1->2 after 2501+2501 vectors");
            c.c(has(&o, "installs=1 refusals=0 rollbacks=0"), "exactly one install");
        }
        "bad-patch" => {
            c.c(has(&o, "REFUSE patch reason=TestFailed-2475/2501 bank=A gen=1 crc=") && has(&o, "unchanged=true"), "buggy patch refused by the S6 vectors; slot unchanged (bank A gen 1)");
            c.c(has(&dr, "RESULT from=3 state=REFUSED"), "doctor told REFUSED; sends the corrected patch");
            healed(&mut c, 2);
            c.c(has(&o, "installs=1 refusals=1 rollbacks=0"), "one refusal, one install, generation only moved for the good patch");
        }
        "forged" => {
            c.c(has(&de, "REJECT rpc src=3 code=401 reason=BadMac"), "forged SOS envelope refused by node 01 (401 BadMac)");
            c.c(has(&oe, "REJECT rpc src=1 code=401 reason=BadMac"), "forged PATCH envelope refused by node 03 (401 BadMac)");
            c.c(has(&o, "REFUSE patch reason=BadMac bank=A gen=1") && has(&o, "unchanged=true"), "patch signed with a wrong repair key refused by the slot (BadMac), slot unchanged");
            c.c(has(&dr, "FINAL doctor sos_seen=1 patches=2"), format!("only the real SOS reached the doctor ({})", fin(&dr)));
            healed(&mut c, 2);
            c.c(has(&o, "installs=1 refusals=1"), "no install from any forgery");
        }
        "replay" => {
            healed(&mut c, 2);
            let att = rd(dir, "attack.log");
            c.c(count(&att, "ATTACK replay") == 3 && !has(&att, "frames=0"), "attacker replayed the captured SOS, PATCH and VERDICT frames");
            c.c(count(&de, "REJECT rpc src=3 code=401 reason=Replay") >= 2, "replayed SOS and RESULT refused by node 01 (401 Replay)");
            c.c(has(&oe, "REJECT rpc src=1 code=401 reason=Replay"), "replayed first PATCH refused by node 03 (401 Replay)");
            c.c(has(&dr, "FINAL doctor sos_seen=1 patches=2") && has(&o, "installs=1 refusals=1 rollbacks=0 ignored=0"), "zero duplicate side effects (1 SOS, 2 patches as sent, 1 refusal, 1 install)");
        }
        "disagree" => {
            c.c(has(&w, "VERIFY DISAGREE gen=2") && has(&w, "reason=witness-hash"), "witness disagreed on the witness hash (signed DISAGREE)");
            c.c(has(&o, "DISAGREE from witness gen=2 reason=witness-hash") && ![&o, &w, &dr, &st].iter().any(|t| has(t, "witness-witness-")), "owner rollback reason is witness-hash (no witness-witness-)");
            c.c(has(&o, "ROLLBACK bank=A gen=3"), "owner rolled back to bank A, generation 3");
            c.c(has(&o, "FINAL owner state=RolledBack bank=A gen=3") && has(&o, "rollbacks=1"), format!("final slot state ({})", fin(&o)));
            c.c(has(&st, r#""state":"ROLLED_BACK","owner":3,"slot":"tps_bar","bank":"A","gen":3"#), "GET /swarm/status reports ROLLED_BACK bank A gen 3");
            let tl_rb = rd(dir, "status_timeline.txt").lines().find(|l| l.contains(r#""state":"ROLLED_BACK""#)).and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
            c.c(at(&w, "VERIFY DISAGREE").zip(tl_rb).is_some_and(|(a, b)| a <= b), format!("status timeline: DISAGREE verdict at {} ms, then ROLLED_BACK first served at {} ms", d(Some(0), at(&w, "VERIFY DISAGREE")), d(Some(0), tl_rb)));
            c.c(has(&dr, "RESULT from=3 state=ROLLBACK"), "doctor got the signed RESULT ROLLBACK");
        }
        "drop-doctor" => {
            c.c(has(&dr, "S7 DROP node=1"), "doctor disconnected right after verifying the SOS");
            c.c(has(&o, "TIMEOUT wait=patch") , "owner timed out waiting for the patch");
            let t_drop = at(&dr, "S7 DROP"); let t_rej = at(&dr, "S7 REJOIN");
            c.c(!o.lines().any(|l| l.contains("INSTALL") && at(l, "INSTALL").zip(t_rej).is_some_and(|(a, b)| a < b)), "no install while the doctor was gone (slot stayed bank A gen 1)");
            c.c(t_drop.is_some() && t_rej.is_some(), format!("doctor dark {} ms", d(t_drop, t_rej)));
            healed(&mut c, 2);
            c.c(has(&o, "installs=1 refusals=0 rollbacks=0"), format!("recovered with exactly one install ({})", fin(&o)));
        }
        "drop-witness" => {
            c.c(has(&w, "S7 DROP node=2"), "witness disconnected right after receiving the module copy");
            c.c(has(&o, "TIMEOUT wait=verdict"), "owner timed out waiting for the verdict and re-notified");
            healed(&mut c, 2);
            c.c(has(&o, "installs=1 refusals=0 rollbacks=0"), format!("no half state: one install, no rollback ({})", fin(&o)));
        }
        "failover" => {
            let sw = rd(dir, "switch_tb.out");
            c.c(has(&sw, "cut"), "TB switch cut a frame mid-way and went down (scheduled 1700 ms)");
            c.c(has(&dr, "link=ETH text=\"PATCH 1/1\"") || has(&de, "resend") || has(&de, "RESEND"), "patch carried over ETH after the TB cut");
            let sw_at = de.lines().chain(oe.lines()).filter(|l| l.contains(" SWITCH ") && l.contains("from=TB") && l.contains("to=ETH")).filter_map(|l| l.split_whitespace().next()?.parse::<u64>().ok()).min();
            let cut_at = at(&sw, "CUT request");
            let fo = cut_at.zip(sw_at).map(|(a, b)| b.saturating_sub(a));
            c.c(has(&sw, "CUT request src=1 dst=3"), "the PATCH frame itself was cut mid-frame on TB (doctor -> owner)");
            c.c(fo.is_some_and(|v| v <= 100), format!("transport switched TB->ETH {} ms after the cut (S5 carrier bound 100 ms)", d(cut_at, sw_at)));
            let deliver = oe.lines().find(|l| l.contains("DELIVER src=1 kind=note")).and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
            c.c(deliver.is_some(), format!("patch delivered over ETH {} ms after the cut", d(cut_at, deliver)));
            c.c(count(&oe, "DELIVER src=1 kind=note") == 1, "patch delivered exactly once to node 03 (no duplicate delivery)");
            healed(&mut c, 2);
            c.c(has(&o, "installs=1 refusals=0 rollbacks=0"), "one install");
        }
        _ => {}
    }
    // step timings (ms after t0), from the node logs
    let t = |x: &str, n: &str| at(x, n);
    let marks = [("selftest", t(&o, "S7 SELFTEST")), ("sos_tx", t(&o, "text=\"SOS tps_bar\"")), ("sos_verified", t(&dr, "S7 SOS verified")),
        ("patch_tx", t(&dr, "text=\"PATCH 1/1\"")), ("patch_rx", t(&o, "S7 PATCH received")), ("install", t(&o, "S7 INSTALL")),
        ("witness_tx", t(&o, "text=\"CLAIM bank")), ("verify", t(&w, "S7 VERIFY")), ("verdict_rx", o.lines().find(|l| l.contains("S7 HEALED") || l.contains("S7 DISAGREE")).and_then(|l| l.split_whitespace().next()?.parse().ok())),
        ("result_rx", dr.lines().rfind(|l| l.contains("S7 RESULT from=3")).and_then(|l| l.split_whitespace().next()?.parse().ok()))];
    let tl: Vec<String> = marks.iter().map(|(n, v)| format!("{n}={}", v.map(|v| v.to_string()).unwrap_or("-".into()))).collect();
    c.lines.push(format!("TIMES {}", tl.join(" ")));
    let _ = we;
    Ok((c.lines, c.failed))
}
