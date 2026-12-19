//! swarmhud-failover-sim: the S5 three-node simulation with three simulated links (TB, ETH, WIFI).
//!
//! run `<dir>`                         orchestrate everything and check the logs (exit 0 = all checks pass)
//! switch `<sock>` `<kind>` `<t0>` `<sched>` one link's switch (Unix-domain socket; no TCP/UDP ports, no real interface)
//! node `<dir>` `<id>` `<keys>` `<boot>` `<t0>` `<end>`
//! attack `<dir>` `<t0>` `<end>`
//!
//! Every link event is simulated by the switches (down, blackhole, cut mid-frame, up). Times are ms after t0.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use swarmhud_proto::beacon::Beacon;
use swarmhud_proto::net::{beacon_frame, parse_tcp_frame, tcp_frame, TcpSegment, BEACON_FRAME_LEN};
use swarmhud_proto::rpc::{Route, XSwarm};
use swarmhud_proto::serial::SwStat;
use swarmhud_proto::{Kind, SwarmMsg, HTTP_PORT};
use swarmhud_signing::keys::os_random;
use swarmhud_signing::sha::hmac_sha256;
use swarmhud_signing::{SwarmKeys, Swm1};
use swarmhud_transport::link::{encode, FrameReader, Role, UnixLink};
use swarmhud_transport::multilink::{label, rank, LinkPolicy, MultiLinkNode, MultiSendError, Out};
use swarmhud_transport::node::{NodeConfig, SwarmNode};
use swarmhud_transport::simkit::{read_keys, write_keys, Kids, Res};
use swarmhud_transport::switch::{connect_node, epoch_ms, parse_schedule, run_switch};
use swarmhud_transport::LinkKind;

const KINDS: [(LinkKind, &str); 3] = [(LinkKind::Thunderbolt, "tb"), (LinkKind::Ethernet, "eth"), (LinkKind::WiFi, "wifi")];
/// End of the node run (ms after t0).
const END: u64 = 23_000;

/// Link schedules (ms after t0), per switch.
// S5b: the TB flap is 3 down/up cycles of 400 ms (last up 11500, as before leaving 1500 ms for the failback) (was 6 cycles of 150 ms): under CPU contention the switch
// scheduler wakes up to ~150 ms late, which collapsed 150 ms windows to a few ms.
// Scripted sends sit at least 300 ms after the switch command they depend on: on a loaded BotMachine the switch's
// scheduler thread was seen applying commands up to ~150 ms late.
pub const SCHEDULE: [(&str, &str); 3] = [
    ("tb", "2000:cut,3500:up,6000:blackhole,7000:up,9500:down,9900:up,10300:down,10700:up,11100:down,11500:up,13000:down,18500:up,23500:quit"),
    ("eth", "13150:down,16000:up,23500:quit"),
    ("wifi", "13300:cut,15000:up,23500:quit"),
];

/// The CLI help (--help on stdout; after a usage error on stderr with exit code 2).
fn usage() -> String {
    "usage: swarmhud-failover-sim run <dir>\n  internal, spawned by run: switch <sock> <kind> <t0> <schedule> | node <dir> <id> <keys> <boot> <t0> <end> | attack <dir> <t0> <end>".to_string()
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
        Some(c) => { eprintln!("swarmhud-failover-sim: unknown command '{c}'\n{}", usage()); return ExitCode::from(2); }
        None => { eprintln!("{}", usage()); return ExitCode::from(2); }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("swarmhud-failover-sim: {e}"); ExitCode::FAILURE }
    }
}

fn arg(a: &[String], i: usize) -> Res<&str> { a.get(i).map(String::as_str).ok_or_else(|| format!("missing argument {} (see --help)", i + 1).into()) }

fn random_u64() -> Res<u64> { let mut b = [0u8; 8]; os_random(&mut b)?; Ok(u64::from_be_bytes(b)) }

fn rel(t0: u64) -> u64 { epoch_ms().saturating_sub(t0) }

fn sock(dir: &Path, name: &str) -> PathBuf { dir.join(format!("{name}.sock")) }

fn run(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    fs::create_dir_all(&dir)?;
    let keyfile = dir.join("swarm.keys");
    for (_, n) in KINDS { let s = sock(&dir, n); if s.exists() { fs::remove_file(&s)?; } }
    if keyfile.exists() { fs::remove_file(&keyfile)?; }
    write_keys(&keyfile, &SwarmKeys::generate()?)?;
    let mut boots = [0u64; 3];
    while boots.contains(&0) || boots[0] == boots[1] || boots[1] == boots[2] || boots[0] == boots[2] {
        for b in boots.iter_mut() { *b = random_u64()?; }
    }
    let t0 = epoch_ms() + 800;
    let s = |x: &Path| x.display().to_string();
    let mut kids = Kids::default();
    for (name, sched) in SCHEDULE {
        kids.spawn(&dir, &format!("switch_{name}"), &["switch".into(), s(&sock(&dir, name)), name.into(), t0.to_string(), sched.into()])?;
    }
    let w = Instant::now();
    while KINDS.iter().any(|(_, n)| !sock(&dir, n).exists()) {
        if w.elapsed() > Duration::from_secs(3) { return Err("switches did not start".into()); }
        std::thread::sleep(Duration::from_millis(10));
    }
    for id in 1..=3u8 {
        kids.spawn(&dir, &format!("node{id:02}"), &["node".into(), s(&dir), id.to_string(), s(&keyfile), format!("{:016x}", boots[usize::from(id - 1)]), t0.to_string(), END.to_string()])?;
    }
    kids.spawn(&dir, "attack", &["attack".into(), s(&dir), t0.to_string(), END.to_string()])?;
    let codes = kids.wait_all(Instant::now() + Duration::from_millis(END + 12_000))?;
    drop(kids);
    let _ = fs::remove_file(&keyfile);
    for (_, n) in KINDS { let _ = fs::remove_file(sock(&dir, n)); }
    verify(&dir, &codes)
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

fn link_thread(kind: LinkKind, path: PathBuf, id: u8, tx: mpsc::Sender<Ev>, end: Instant) {
    while Instant::now() < end {
        let Ok((mut s, mut r)) = connect_node(&path, id, Duration::from_millis(200)) else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let Ok(w) = s.try_clone() else { continue };
        if tx.send(Ev::Up(kind, w)).is_err() { return; }
        let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
        let mut b = [0u8; 4096];
        'read: loop {
            loop {
                match r.next_frame() {
                    Ok(Some(f)) => { if tx.send(Ev::Frame(kind, f)).is_err() { return; } }
                    Ok(None) => break,
                    Err(_) => break 'read,
                }
            }
            if Instant::now() > end { break; }
            match s.read(&mut b) {
                Ok(0) => break,
                Ok(n) => r.push(&b[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
        if tx.send(Ev::Down(kind)).is_err() { return; }
        r = FrameReader::default();
        let _ = r;
    }
}

struct Plan { at: u64, dst: u8, kind: Kind, text: &'static str, incident: u64, state: u8 }

fn script(id: u8) -> Vec<Plan> {
    let p = |at, dst, kind, text| Plan { at, dst, kind, text, incident: 0, state: 0 };
    match id {
        1 => vec![p(2400, 2, Kind::Ask, "S5 kill-mid-exchange"), p(10600, 3, Kind::Ask, "flap check"), p(13700, 2, Kind::Note, "in flight at all-down")],
        2 => vec![p(6500, 3, Kind::Note, "during blackhole"), p(19000, 1, Kind::Note, "before TB failback")],
        _ => vec![p(10000, 2, Kind::Note, "during flapping"), p(14300, 1, Kind::Note, "queued while offline")],
    }
}

struct NodeIo { writers: [Option<UnixStream>; 3], log: File, events: File, links: File, nl: usize, ne: usize, write_fail: u64 }

impl NodeIo {
    fn put(&mut self, ml: &mut MultiLinkNode, outs: Vec<Out>, now: u64) {
        for (k, f) in outs {
            let i = rank(k);
            let ok = match (&mut self.writers[i], encode(&f)) {
                (Some(w), Ok(bytes)) => w.write_all(&bytes).is_ok(),
                _ => false,
            };
            if !ok {
                self.write_fail += 1;
                if self.writers[i].take().is_some() {
                    let more = ml.carrier(k, false, now);
                    self.put(ml, more, now);
                }
            }
        }
    }
    fn flush(&mut self, n: &SwarmNode) -> Res<()> {
        for l in &n.log[self.nl..] { writeln!(self.log, "{l}")?; }
        for e in &n.events[self.ne..] {
            writeln!(self.events, "{e}")?;
            if e.contains(" SWITCH ") || e.contains(" CARRIER ") || e.contains(" RESEND ") || e.contains(" HUD ") || e.contains(" SILENT ") { writeln!(self.links, "{e}")?; }
        }
        self.nl = n.log.len();
        self.ne = n.events.len();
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
    let f = |ext: &str| File::create(dir.join(format!("node{id:02}.{ext}")));
    let mut io = NodeIo { writers: [None, None, None], log: f("log")?, events: f("events")?, links: f("links")?, nl: 0, ne: 0, write_fail: 0 };
    let policy = LinkPolicy::default();
    let mut ml = MultiLinkNode::new(SwarmNode::new(NodeConfig { id, mask: 7, boot, fault: id == 3 }, keys), policy);
    ml.node.ready("UNIX:TB+ETH+WIFI");
    let wall_end = Instant::now() + Duration::from_millis((t0 + end).saturating_sub(epoch_ms()) + 200);
    let (tx, rx) = mpsc::channel();
    for (k, n) in KINDS {
        let (tx, path) = (tx.clone(), sock(&dir, n));
        std::thread::spawn(move || link_thread(k, path, id, tx, wall_end));
    }
    drop(tx);
    let mut plan = script(id);
    let mut replies: Vec<(u8, u64)> = Vec::new();
    let (mut next_beacon, mut next_tick, mut next_stat, mut seen) = (0u64, 0u64, 1000u64, 0usize);
    let mut hud = String::from("-");
    while rel(t0) < end {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(3)) {
            let now = rel(t0);
            let outs = match ev {
                Ev::Up(k, w) => { io.writers[rank(k)] = Some(w); ml.carrier(k, true, now) }
                Ev::Down(k) => { if io.writers[rank(k)].take().is_some() { ml.carrier(k, false, now) } else { Vec::new() } }
                Ev::Frame(k, f) => ml.on_frame(k, &f, now),
            };
            io.put(&mut ml, outs, now);
        }
        let now = rel(t0);
        if epoch_ms() < t0 { continue; }
        if now >= next_beacon { let o = ml.beacon(); io.put(&mut ml, o, now); next_beacon = now + policy.heartbeat_ms; }
        if now >= next_tick { let o = ml.tick(now); io.put(&mut ml, o, now); next_tick = now + 10; }
        while seen < ml.node.inbox.len() {
            let m = &ml.node.inbox[seen];
            if m.kind == Kind::Ask { replies.push((m.from, m.id)); }
            seen += 1;
        }
        let mut i = 0;
        while i < replies.len() {
            let (dst, ask) = replies[i];
            let text: &[u8] = if id == 2 { b"PONG via failover" } else { b"FAULT 101 slot gen 1" };
            match ml.send(dst, Kind::Reply, text, ask, 0, now) {
                Ok(o) => { io.put(&mut ml, vec![o], now); replies.remove(i); }
                Err(_) => i += 1,
            }
        }
        for p in plan.iter_mut().filter(|p| p.state < 2 && p.at <= now) {
            match ml.send(p.dst, p.kind, p.text.as_bytes(), 0, p.incident, now) {
                Ok(o) => { io.put(&mut ml, vec![o], now); p.state = 2; }
                Err(MultiSendError::NoLink) if p.state == 0 => { ml.node.events.push(format!("{now} QUEUED dst={} kind={} (offline)", p.dst, p.kind.as_str())); p.state = 1; }
                Err(_) => {}
            }
        }
        let h = label(ml.sel.hud_link()).to_string();
        if h != hud { ml.node.events.push(format!("{now} HUD {h}")); hud = h; }
        if now >= next_stat { let line = ml.node.stat(now).line(); ml.node.log.push(line); next_stat += 1000; }
        io.flush(&ml.node)?;
    }
    let now = rel(t0);
    let line = ml.node.stat(now).line();
    ml.node.log.push(line);
    let s = ml.stats;
    ml.node.events.push(format!("{now} STATS copies={} sent_tb={} sent_eth={} sent_wifi={} unroutable={} resent_on_switch={} suppressed={} switches={} write_fail={} pending={}",
        s.copies, s.sent[0], s.sent[1], s.sent[2], s.unroutable, s.resent_on_switch, ml.sel.suppressed, ml.sel.switches.len(), io.write_fail,
        (1..=3u8).filter(|p| ml.node.busy(*p)).count()));
    io.flush(&ml.node)?;
    Ok(())
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> { h.windows(n.len()).position(|w| w == n) }

fn attack(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let t0: u64 = arg(a, 1)?.parse()?;
    let end: u64 = arg(a, 2)?.parse()?;
    let mut log = File::create(dir.join("attack.log"))?;
    let mut taps: Vec<(LinkKind, UnixLink)> = Vec::new();
    for (k, n) in KINDS { taps.push((k, UnixLink::connect(&sock(&dir, n), 9, Role::Tap)?)); }
    let wrong = SwarmKeys::generate()?;
    // captured (link, rel ms, frame)
    let mut beacons: Vec<(LinkKind, u64, Vec<u8>)> = Vec::new();
    let mut requests: Vec<(LinkKind, u64, Vec<u8>)> = Vec::new();
    let mut step = 0usize;
    while rel(t0) < end {
        for (k, t) in taps.iter_mut() {
            if let Ok(Some(f)) = t.recv(Duration::from_millis(1)) {
                if f.len() == BEACON_FRAME_LEN && f[0] == 0xff { beacons.push((*k, rel(t0), f)); }
                else if let Ok(s) = parse_tcp_frame(&f) { if s.dport == HTTP_PORT { requests.push((*k, rel(t0), f)); } }
            }
        }
        let now = rel(t0);
        if now < 21_000 + 100 * step as u64 { continue; }
        let mut send: Vec<(LinkKind, Vec<u8>)> = Vec::new();
        let req = |s: u8, d: u8, on: Option<LinkKind>, first: bool| {
            let mut it = requests.iter().filter(|(k, _, f)| f[11] == s && f[5] == d && on.map_or(true, |o| o == *k)).map(|x| x.2.clone());
            if first { it.next() } else { it.next_back() }
        };
        let name = match step {
            0 => { if let Some(f) = req(1, 2, Some(LinkKind::Thunderbolt), true) { send.push((LinkKind::Ethernet, f)); } "cross-link replay: oldest 1->2 request captured on TB, replayed on ETH -> node 02 expect 401 Replay" }
            1 => { if let Some(f) = req(1, 2, Some(LinkKind::Thunderbolt), true) { send.push((LinkKind::WiFi, f)); } "cross-link replay: same TB request on WIFI -> node 02 expect 401 Replay" }
            2 => { if let Some(f) = req(2, 1, None, false) { send.push((LinkKind::WiFi, f)); } "cross-link exact retry: latest 2->1 request on WIFI -> node 01 expect answer from cache, no second delivery" }
            3 => {
                if let Some((_, _, f)) = beacons.iter().find(|(k, t, f)| *k == LinkKind::Thunderbolt && f[11] == 3 && *t > 1000).cloned() { send.push((LinkKind::WiFi, f)); }
                "cross-link beacon replay: old node-3 beacon captured on TB, replayed on WIFI -> nodes 01,02 expect Replay"
            }
            4 => {
                if let Some(f) = req(3, 2, None, false) {
                    let mut p = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?.payload.to_vec();
                    if let Some(i) = find(&p, b"Bearer ") { let j = i + 7; p[j] = if p[j] == b'0' { b'1' } else { b'0' }; }
                    let s = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?;
                    send.push((LinkKind::Ethernet, tcp_frame(&TcpSegment { payload: &p, ..s })));
                }
                "tamper on backup link: 3->2 request with a changed tag on ETH -> node 02 expect 401 BadMac"
            }
            5 => {
                if let Some((_, _, f)) = beacons.iter().rev().find(|(_, _, f)| f[11] == 2).cloned() {
                    let mut p = [0u8; 80];
                    p.copy_from_slice(&f[42..122]);
                    p[39] ^= 0x40;
                    send.push((LinkKind::Ethernet, beacon_frame(2, &p, 0x5501)));
                }
                "tamper on backup link: node-2 beacon with a changed seq on ETH -> nodes 01,03 expect BadMac"
            }
            6 => {
                if let Some((_, _, f)) = beacons.iter().rev().find(|(_, _, f)| f[11] == 3).cloned() {
                    if let Ok((mut b, _)) = Beacon::decode(&f[42..122]) {
                        b.seq += 10_000;
                        let mac = hmac_sha256(&wrong.beacon, &Beacon::mac_input(&b.body()));
                        let mut tag = [0u8; 16];
                        tag.copy_from_slice(&mac[..16]);
                        send.push((LinkKind::WiFi, beacon_frame(3, &b.with_tag(&tag), 0x5502)));
                    }
                }
                "wrong key on backup link: node-3 beacon signed with another swarm key on WIFI -> nodes 01,02 expect BadMac"
            }
            7 => {
                if let Some(f) = req(1, 3, None, false) {
                    let p = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?.payload.to_vec();
                    if let Some(i) = find(&p, b"X-Swarm: ") {
                        if let Some(x) = XSwarm::parse(&p[i + 9..i + 9 + 54]) {
                            let forged = XSwarm { counter: x.counter + 100, ..x };
                            let msg = SwarmMsg { from: 1, to: 3, id: 77, reply_to: 0, incident: 0, kind: Kind::Note, hops: 0, text: b"forged".to_vec() };
                            if let Some((q, _)) = Swm1::new(1, x.src_boot, wrong.clone()).sign_request(Route::Msg, forged, msg.to_json().into_bytes()) {
                                let s = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?;
                                send.push((LinkKind::WiFi, tcp_frame(&TcpSegment { payload: &q.to_wire(0), ..s })));
                            }
                        }
                    }
                }
                "wrong key on backup link: 1->3 note signed with another pair key on WIFI -> node 03 expect 401 BadMac"
            }
            _ => { continue; }
        };
        writeln!(log, "{now} ATTACK {name} frames={}", send.len())?;
        for (k, f) in send { taps[rank(k)].1.send(&f)?; }
        step += 1;
    }
    let on = |k: LinkKind| requests.iter().filter(|(x, _, _)| *x == k).count();
    writeln!(log, "{} DONE captured beacons={} requests tb={} eth={} wifi={}", rel(t0), beacons.len(), on(LinkKind::Thunderbolt), on(LinkKind::Ethernet), on(LinkKind::WiFi))?;
    Ok(())
}

struct Checks { lines: Vec<String>, failed: usize }
impl Checks {
    fn check(&mut self, ok: bool, what: String) { if !ok { self.failed += 1; } self.lines.push(format!("{} {what}", if ok { "PASS" } else { "FAIL" })); }
}

#[derive(Clone, Debug)]
struct Sw { at: u64, peer: u8, from: String, to: String, reason: String }

fn switches(links: &str) -> Vec<Sw> {
    links.lines().filter_map(|l| {
        let mut it = l.split_whitespace();
        let at = it.next()?.parse().ok()?;
        if it.next()? != "SWITCH" { return None; }
        let kv: BTreeMap<&str, &str> = it.filter_map(|x| x.split_once('=')).collect();
        Some(Sw { at, peer: kv.get("peer")?.parse().ok()?, from: kv.get("from")?.to_string(), to: kv.get("to")?.to_string(), reason: kv.get("reason")?.to_string() })
    }).collect()
}

/// The SILENT record of a node for peer/link at the given time: ms since the last verified beacon.
fn silent_ms(links: &str, at: u64, peer: u8, link: &str) -> Option<u64> {
    links.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        if it.next()?.parse::<u64>().ok()? != at || it.next()? != "SILENT" { return None; }
        let kv: BTreeMap<&str, &str> = it.filter_map(|x| x.split_once('=')).collect();
        (kv.get("peer")?.parse::<u8>().ok()? == peer && *kv.get("link")? == link).then(|| kv.get("silent_ms")?.parse().ok()).flatten()
    })
}

fn ctl_times(out: &str, word: &str) -> Vec<u64> {
    out.lines().filter_map(|l| { let mut it = l.split_whitespace(); let t = it.next()?.parse().ok()?; let w: Vec<&str> = it.collect(); (w.join(" ").starts_with(word)).then_some(t) }).collect()
}

fn count(text: &str, needle: &str) -> usize { text.lines().filter(|l| l.contains(needle)).count() }

fn stats_of(ev: &str) -> BTreeMap<String, u64> {
    ev.lines().rev().find(|l| l.contains(" STATS ")).map(|l| l.split_whitespace().filter_map(|x| x.split_once('=')).filter_map(|(k, v)| Some((k.to_string(), v.parse().ok()?))).collect()).unwrap_or_default()
}

fn mmm(v: &[u64]) -> String {
    if v.is_empty() { return "n=0".into(); }
    let mut s = v.to_vec();
    s.sort_unstable();
    format!("n={} min={} median={} max={}", s.len(), s[0], s[s.len() / 2], s[s.len() - 1])
}

#[allow(clippy::needless_range_loop)]
fn verify(dir: &Path, codes: &[(String, Option<i32>)]) -> Res<()> {
    let p = LinkPolicy::default();
    let mut c = Checks { lines: Vec::new(), failed: 0 };
    for (name, code) in codes { c.check(*code == Some(0), format!("{name} exited with {code:?}")); }
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap_or_default();
    let logs: Vec<String> = (1..=3).map(|n| read(&format!("node{n:02}.log"))).collect();
    let ev: Vec<String> = (1..=3).map(|n| read(&format!("node{n:02}.events"))).collect();
    let lk: Vec<String> = (1..=3).map(|n| read(&format!("node{n:02}.links"))).collect();
    let sws: Vec<Vec<Sw>> = lk.iter().map(|l| switches(l)).collect();
    let tb = read("switch_tb.out");
    let eth = read("switch_eth.out");
    let wifi = read("switch_wifi.out");
    let carrier_bound = 2 * p.carrier_bound_ms();
    let timeout_bound = p.timeout_bound_ms() + p.heartbeat_ms;
    let failback_max = p.hold_ms + 400;
    let mut lat_carrier = Vec::new();
    let mut lat_timeout = Vec::new();
    let mut lat_failback = Vec::new();
    let mut lat_recover = Vec::new();
    let first_after = |s: &[Sw], peer: u8, t: u64, pred: &dyn Fn(&Sw) -> bool| s.iter().find(|x| x.peer == peer && x.at >= t && pred(x)).cloned();
    let peers = |n: usize| (1..=3u8).filter(move |p| usize::from(*p) != n + 1);
    // Scenario 1: kill TB mid-exchange.
    let cut = ctl_times(&tb, "CUT").first().copied();
    c.check(cut.is_some(), format!("S1 TB switch cut a request mid-frame at {cut:?} ms"));
    let cut = cut.unwrap_or(2000);
    let up1 = ctl_times(&tb, "CTL up").into_iter().find(|t| *t > cut).unwrap_or(3500);
    for n in 0..3 {
        for peer in peers(n) {
            match first_after(&sws[n], peer, cut, &|x| x.from == "TB") {
                Some(x) => { let l = x.at - cut; lat_carrier.push(l); c.check(x.to == "ETH" && x.reason == "Carrier" && l <= carrier_bound, format!("S1 node{:02}->{peer} TB->{} reason={} in {l} ms (bound {carrier_bound})", n + 1, x.to, x.reason)); }
                None => c.check(false, format!("S1 node{:02}->{peer} no failover", n + 1)),
            }
            match first_after(&sws[n], peer, up1, &|x| x.to == "TB") {
                Some(x) => { let l = x.at - up1; lat_failback.push(l); c.check(x.reason == "Failback" && l >= p.hold_ms && l <= failback_max, format!("S1 node{:02}->{peer} failback ETH->TB {l} ms after TB up (hold {}..{failback_max})", n + 1, p.hold_ms)); }
                None => c.check(false, format!("S1 node{:02}->{peer} no failback", n + 1)),
            }
        }
    }
    c.check(count(&ev[0], "RESEND dst=2 on=ETH") >= 1, "S1 node01 resent the in-flight request on ETH at once".into());
    c.check(count(&ev[1], "DELIVER src=1 kind=ask") == 1, format!("S1 node02 delivered the cut request exactly once (x{})", count(&ev[1], "DELIVER src=1 kind=ask")));
    c.check(count(&ev[0], "RECEIPT dst=2 id=1 kind=ask") == 1, "S1 node01 verified receipt for the cut request".into());
    // Scenario 1b: silent failure (blackhole) -> timeout path.
    let bh = ctl_times(&tb, "CTL blackhole").first().copied().unwrap_or(6000);
    let up2 = ctl_times(&tb, "CTL up").into_iter().find(|t| *t > bh).unwrap_or(7000);
    for n in 0..3 {
        for peer in peers(n) {
            match first_after(&sws[n], peer, bh, &|x| x.from == "TB") {
                Some(x) => {
                    // Latency is measured from the blackhole command (upper bound). The lower bound is the selector's
                    // real invariant, checked on its own SILENT record: more than dead_ms since the last verified beacon
                    // (under CPU contention that beacon can arrive well before the blackhole command, S5b).
                    let l = x.at - bh;
                    lat_timeout.push(l);
                    let silent = silent_ms(&lk[n], x.at, peer, "TB");
                    c.check(x.to == "ETH" && x.reason == "Timeout" && silent.is_some_and(|s| s > p.dead_ms) && l <= timeout_bound,
                        format!("S1b node{:02}->{peer} silent TB loss -> ETH reason={} in {l} ms (bound {timeout_bound}), {silent:?} ms after the last beacon (> dead {})", n + 1, x.reason, p.dead_ms));
                }
                None => c.check(false, format!("S1b node{:02}->{peer} no failover", n + 1)),
            }
            if let Some(x) = first_after(&sws[n], peer, up2, &|x| x.to == "TB") { lat_failback.push(x.at - up2); c.check(x.at - up2 <= failback_max && x.at - up2 >= p.hold_ms, format!("S1b node{:02}->{peer} failback {} ms", n + 1, x.at - up2)); } else { c.check(false, format!("S1b node{:02}->{peer} no failback", n + 1)); }
        }
    }
    // Scenario 2: flapping.
    let downs = ctl_times(&tb, "CTL down");
    let ups = ctl_times(&tb, "CTL up");
    let flap_start = downs.iter().copied().find(|t| *t >= 9000).unwrap_or(9500);
    let flap_end = ups.iter().copied().filter(|t| *t > flap_start && *t < 12_000).max().unwrap_or(11150);
    let mut supp = 0;
    for n in 0..3 {
        let st = stats_of(&ev[n]);
        supp += st.get("suppressed").copied().unwrap_or(0);
        for peer in peers(n) {
            let during: Vec<&Sw> = sws[n].iter().filter(|x| x.peer == peer && x.at >= flap_start && x.at < flap_end + p.hold_ms).collect();
            c.check(during.len() == 1 && during[0].from == "TB" && during[0].to == "ETH", format!("S2 node{:02}->{peer} flapping TB (3 down/up cycles at 400 ms): {} switch(es) while flapping, stays on ETH", n + 1, during.len()));
            match first_after(&sws[n], peer, flap_end, &|x| x.to == "TB") {
                Some(x) => { let l = x.at - flap_end; lat_failback.push(l); c.check(x.reason == "Failback" && l >= p.hold_ms && l <= failback_max, format!("S2 node{:02}->{peer} failback {l} ms after TB stabilised", n + 1)); }
                None => c.check(false, format!("S2 node{:02}->{peer} no failback after flapping", n + 1)),
            }
        }
    }
    c.check(supp > 0, format!("S2 flap suppression: {supp} failback candidates reset before the hysteresis (all nodes, whole run)"));
    // Scenario 3: all links down.
    let tb_down = downs.iter().copied().find(|t| *t >= 12_500).unwrap_or(13000);
    let eth_down = ctl_times(&eth, "CTL down").first().copied().unwrap_or(13150);
    let wifi_cut = ctl_times(&wifi, "CUT").first().copied();
    c.check(wifi_cut.is_some(), format!("S3 WIFI switch cut a request mid-frame at {wifi_cut:?} ms"));
    let wifi_cut = wifi_cut.unwrap_or(13700);
    let wifi_up = ctl_times(&wifi, "CTL up").first().copied().unwrap_or(15000);
    for n in 0..3 {
        for peer in peers(n) {
            let a = first_after(&sws[n], peer, tb_down, &|x| x.from == "TB");
            let b = first_after(&sws[n], peer, eth_down, &|x| x.from == "ETH");
            let o = first_after(&sws[n], peer, wifi_cut, &|x| x.to == "OFFLINE");
            c.check(a.as_ref().is_some_and(|x| x.to == "ETH") && b.as_ref().is_some_and(|x| x.to == "WIFI") && o.as_ref().is_some_and(|x| x.from == "WIFI" && x.at < wifi_up),
                format!("S3 node{:02}->{peer} cascade TB->ETH->WIFI->OFFLINE ({:?} / {:?} / {:?} ms)", n + 1, a.map(|x| x.at - tb_down), b.map(|x| x.at - eth_down), o.map(|x| x.at - wifi_cut)));
        }
        let off = lk[n].lines().filter(|l| l.ends_with(" HUD OFFLINE")).filter_map(|l| l.split_whitespace().next()?.parse::<u64>().ok()).any(|t| t >= wifi_cut && t < wifi_up);
        c.check(off, format!("S3 node{:02} HUD showed OFFLINE ... DOWN while all links were down", n + 1));
    }
    c.check(count(&ev[2], "QUEUED dst=1") == 1, "S3 node03 queued its note while offline (no counter used)".into());
    // Scenario 4: recovery WIFI -> ETH -> TB.
    let eth_up = ctl_times(&eth, "CTL up").first().copied().unwrap_or(16000);
    let tb_up = ups.iter().copied().find(|t| *t >= 18_000).unwrap_or(18500);
    for n in 0..3 {
        for peer in peers(n) {
            let r = first_after(&sws[n], peer, wifi_up, &|x| x.from == "OFFLINE");
            let e = first_after(&sws[n], peer, eth_up, &|x| x.to == "ETH");
            let t = first_after(&sws[n], peer, tb_up, &|x| x.to == "TB");
            if let Some(x) = &r { lat_recover.push(x.at - wifi_up); }
            if let Some(x) = &e { lat_failback.push(x.at - eth_up); }
            if let Some(x) = &t { lat_failback.push(x.at - tb_up); }
            let ok = r.as_ref().is_some_and(|x| x.to == "WIFI" && x.reason == "Recover")
                && e.as_ref().is_some_and(|x| x.reason == "Failback" && x.at - eth_up >= p.hold_ms && x.at - eth_up <= failback_max)
                && t.as_ref().is_some_and(|x| x.reason == "Failback" && x.at - tb_up >= p.hold_ms && x.at - tb_up <= failback_max);
            c.check(ok, format!("S4 node{:02}->{peer} recover WIFI {:?} ms, failback ETH {:?} ms, failback TB {:?} ms", n + 1, r.map(|x| x.at - wifi_up), e.map(|x| x.at - eth_up), t.map(|x| x.at - tb_up)));
        }
    }
    c.check(count(&ev[0], "RESEND dst=2 on=WIFI") >= 1, "S4 node01 resent the request cut at all-down once WIFI recovered".into());
    // Messages: exactly once, every one with a verified receipt.
    let rx: [&[(&str, usize)]; 3] = [
        &[("DELIVER src=2 kind=reply", 1), ("DELIVER src=3 kind=reply", 1), ("DELIVER src=3 kind=note", 1), ("DELIVER src=2 kind=note", 1)],
        &[("DELIVER src=1 kind=ask", 1), ("DELIVER src=3 kind=note", 1), ("DELIVER src=1 kind=note", 1)],
        &[("DELIVER src=2 kind=note", 1), ("DELIVER src=1 kind=ask", 1)],
    ];
    let sends = [3usize, 3, 3];
    for n in 0..3 {
        for (needle, k) in rx[n] { let got = count(&ev[n], needle); c.check(got == *k, format!("node{:02} '{needle}' x{got} (want {k}, exactly once)", n + 1)); }
        let d: usize = rx[n].iter().map(|x| x.1).sum();
        c.check(count(&ev[n], " DELIVER ") == d, format!("node{:02} deliveries {} (want {d})", n + 1, count(&ev[n], " DELIVER ")));
        c.check(count(&ev[n], " RECEIPT ") == sends[n], format!("node{:02} verified receipts {} (want {})", n + 1, count(&ev[n], " RECEIPT "), sends[n]));
        c.check(count(&ev[n], " REFUSED ") == 0 && count(&ev[n], " REJECT msg ") == 0, format!("node{:02} no refused messages", n + 1));
        c.check(stats_of(&ev[n]).get("pending") == Some(&0), format!("node{:02} nothing left in flight at the end", n + 1));
        c.check(logs[n].lines().next() == Some(format!("SW READY UNIX:TB+ETH+WIFI {}", n + 1).as_str()), format!("node{:02} SW READY line", n + 1));
        let s = logs[n].lines().rev().find(|l| l.starts_with("SW STAT ")).and_then(|l| SwStat::parse(l).ok());
        c.check(s.as_ref().is_some_and(|s| s.get("records") as usize == d), format!("node{:02} final SW STAT records {:?}", n + 1, s.map(|s| s.get("records"))));
        let last_hud = lk[n].lines().rev().find(|l| l.contains(" HUD ")).unwrap_or("");
        c.check(last_hud.ends_with(" HUD TB"), format!("node{:02} ends on TB ({last_hud})", n + 1));
    }
    // Cross-link replay and tamper.
    let x: [(usize, &str, usize); 9] = [
        (1, "REJECT rpc src=1 code=401 reason=Replay link=ETH", 1), (1, "REJECT rpc src=1 code=401 reason=Replay link=WIFI", 1),
        (0, "RETRY rpc src=2", 1), (0, "REJECT beacon src=3 reason=Replay link=WIFI", 1), (1, "REJECT beacon src=3 reason=Replay link=WIFI", 1),
        (1, "REJECT rpc src=3 code=401 reason=BadMac link=ETH", 1), (0, "REJECT beacon src=2 reason=BadMac link=ETH", 1),
        (2, "REJECT beacon src=2 reason=BadMac link=ETH", 1), (2, "REJECT rpc src=1 code=401 reason=BadMac link=WIFI", 1),
    ];
    for (n, needle, k) in x { let got = count(&ev[n], needle); c.check(got >= k, format!("X node{:02} '{needle}' x{got}", n + 1)); }
    for n in [0usize, 1] { c.check(count(&ev[n], "REJECT beacon src=3 reason=BadMac link=WIFI") >= 1, format!("X node{:02} wrong-key beacon on WIFI refused", n + 1)); }
    let attacks = read("attack.log");
    c.check(count(&attacks, " ATTACK ") == 8 && count(&attacks, " frames=0") == 0, format!("attacker ran {} of 8 cross-link attacks, all with a captured frame", count(&attacks, " ATTACK ")));
    c.check(KINDS.iter().all(|(_, n)| !sock(dir, n).exists()) && !dir.join("swarm.keys").exists(), "sockets and key file removed".into());
    let timings = format!(
        "TIMINGS policy heartbeat={} dead={} hold={} min_probes={} copy_window={} | bounds carrier<={carrier_bound} silent<={timeout_bound} failback {}..{failback_max}\n\
         TIMINGS failover_carrier_ms {}\nTIMINGS failover_silent_ms {}\nTIMINGS failback_ms {}\nTIMINGS recover_from_offline_ms {}\nTIMINGS flap_suppressed {supp}",
        p.heartbeat_ms, p.dead_ms, p.hold_ms, p.min_probes, p.copy_window_ms, p.hold_ms, mmm(&lat_carrier), mmm(&lat_timeout), mmm(&lat_failback), mmm(&lat_recover));
    let summary = format!("S5 failover simulation: {} checks, {} failed\n{timings}\n{}\n", c.lines.len(), c.failed, c.lines.join("\n"));
    fs::write(dir.join("summary.txt"), &summary)?;
    print!("{summary}");
    if c.failed == 0 { Ok(()) } else { Err(format!("{} checks failed", c.failed).into()) }
}
