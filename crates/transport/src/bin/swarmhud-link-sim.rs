//! swarmhud-link-sim: the S4 three-node simulation over one link on this Mac.
//!
//! run `<dir>` `[ms]`   orchestrate: switch + nodes 01/02/03 + attacker tap, then check the logs (exit 0 = all checks pass)
//! hub `<sock>`       the switch (Unix-domain socket in `<dir>`; no TCP/UDP ports)
//! node `<sock>` `<id>` `<keys>` `<boot-hex>` `<ms>` `<dir>`
//! attack `<sock>` `<ms>` `<dir>`
//!
//! Keys are random per run, written 0600 into `<dir>/swarm.keys` and deleted at the end. No Keychain is used.

use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};
use swarmhud_proto::beacon::Beacon;
use swarmhud_proto::net::{beacon_frame, parse_tcp_frame, tcp_frame, TcpSegment, BEACON_FRAME_LEN};
use swarmhud_proto::rpc::{Route, XSwarm};
use swarmhud_proto::serial::SwStat;
use swarmhud_proto::{Kind, SwarmMsg, HTTP_PORT};
use swarmhud_signing::keys::{os_random, pair_index};
use swarmhud_signing::sha::{hex, hmac_sha256, unhex};
use swarmhud_signing::{SwarmKeys, Swm1};
use swarmhud_transport::link::{run_hub, Role, UnixLink};
use swarmhud_transport::node::{NodeConfig, SwarmNode};

type Res<T> = Result<T, Box<dyn Error>>;

/// The CLI help (--help on stdout; after a usage error on stderr with exit code 2).
fn usage() -> String {
    "usage: swarmhud-link-sim run <dir> [ms]\n  internal, spawned by run: hub <sock> | node <sock> <id> <keys> <boot> <ms> <dir> | attack <sock> <ms> <dir>".to_string()
}

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().collect();
    let rest = if a.len() > 2 { &a[2..] } else { &[] };
    let r = match a.get(1).map(String::as_str) {
        Some("run") => run(rest),
        Some("hub") => hub(rest),
        Some("node") => node(rest),
        Some("attack") => attack(rest),
        Some("-h" | "--help" | "help") => { println!("{}", usage()); return ExitCode::SUCCESS; }
        Some(c) => { eprintln!("swarmhud-link-sim: unknown command '{c}'\n{}", usage()); return ExitCode::from(2); }
        None => { eprintln!("{}", usage()); return ExitCode::from(2); }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("swarmhud-link-sim: {e}"); ExitCode::FAILURE }
    }
}

fn arg(a: &[String], i: usize) -> Res<&str> { a.get(i).map(String::as_str).ok_or_else(|| format!("missing argument {} (see --help)", i + 1).into()) }

fn random_u64() -> Res<u64> { let mut b = [0u8; 8]; os_random(&mut b)?; Ok(u64::from_be_bytes(b)) }

fn write_keys(path: &Path, k: &SwarmKeys) -> Res<()> {
    let p = |a, b| pair_index(a, b).map(|i| hex(&k.pairs[i])).unwrap_or_default();
    let text = format!("run {}\nbeacon {}\npair-1-2 {}\npair-1-3 {}\npair-2-3 {}\n", hex(&k.run), hex(&k.beacon), p(1, 2), p(1, 3), p(2, 3));
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

fn read_keys(path: &Path) -> Res<SwarmKeys> {
    let mut k = SwarmKeys { run: [0; 16], beacon: [0; 32], pairs: [[0; 32]; 3] };
    for line in fs::read_to_string(path)?.lines() {
        let (name, v) = line.split_once(' ').ok_or("bad key file")?;
        let n = if name == "run" { 16 } else { 32 };
        let b = unhex(v, n).ok_or("bad key hex")?;
        match name {
            "run" => k.run.copy_from_slice(&b),
            "beacon" => k.beacon.copy_from_slice(&b),
            _ => {
                let mut it = name.trim_start_matches("pair-").split('-').filter_map(|x| x.parse::<u8>().ok());
                let (x, y) = (it.next().ok_or("bad pair")?, it.next().ok_or("bad pair")?);
                k.pairs[pair_index(x, y).ok_or("bad pair")?].copy_from_slice(&b);
            }
        }
    }
    Ok(k)
}

/// Children killed and reaped on every exit path.
struct Kids(Vec<(String, Child)>);
impl Drop for Kids {
    fn drop(&mut self) {
        for (_, c) in self.0.iter_mut() {
            if let Ok(None) = c.try_wait() { let _ = c.kill(); }
            let _ = c.wait();
        }
    }
}

fn spawn(kids: &mut Kids, dir: &Path, name: &str, args: &[String]) -> Res<()> {
    let exe = std::env::current_exe()?;
    let out = File::create(dir.join(format!("{name}.out")))?;
    let err = File::create(dir.join(format!("{name}.err")))?;
    let c = Command::new(exe).args(args).stdin(Stdio::null()).stdout(out).stderr(err).spawn()?;
    kids.0.push((name.to_string(), c));
    Ok(())
}

fn run(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let ms: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(7000);
    fs::create_dir_all(&dir)?;
    let sock = dir.join("link.sock");
    let keyfile = dir.join("swarm.keys");
    for f in [&sock, &keyfile] { if f.exists() { fs::remove_file(f)?; } }
    let keys = SwarmKeys::generate()?;
    write_keys(&keyfile, &keys)?;
    let mut boots = [0u64; 3];
    while boots[0] == 0 || boots[1] == 0 || boots[2] == 0 || boots[0] == boots[1] || boots[1] == boots[2] || boots[0] == boots[2] {
        for b in boots.iter_mut() { *b = random_u64()?; }
    }
    let s = |x: &Path| x.display().to_string();
    let mut kids = Kids(Vec::new());
    spawn(&mut kids, &dir, "hub", &["hub".into(), s(&sock)])?;
    let t0 = Instant::now();
    while !sock.exists() {
        if t0.elapsed() > Duration::from_secs(3) { return Err("switch did not start".into()); }
        std::thread::sleep(Duration::from_millis(10));
    }
    for id in 1..=3u8 {
        spawn(&mut kids, &dir, &format!("node{id:02}"), &["node".into(), s(&sock), id.to_string(), s(&keyfile), format!("{:016x}", boots[usize::from(id - 1)]), ms.to_string(), s(&dir)])?;
    }
    spawn(&mut kids, &dir, "attack", &["attack".into(), s(&sock), ms.to_string(), s(&dir)])?;
    let deadline = Instant::now() + Duration::from_millis(ms + 8000);
    let mut codes: Vec<(String, Option<i32>)> = Vec::new();
    loop {
        let mut all = true;
        for (name, c) in kids.0.iter_mut() {
            if let Some(st) = c.try_wait()? {
                if !codes.iter().any(|(n, _)| n == name) { codes.push((name.clone(), st.code())); }
            } else { all = false; }
        }
        if all { break; }
        if Instant::now() > deadline { drop(kids); return Err("timeout: children killed".into()); }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(kids);
    let _ = fs::remove_file(&keyfile);
    if sock.exists() { let _ = fs::remove_file(&sock); }
    verify(&dir, &codes)
}

fn hub(a: &[String]) -> Res<()> {
    let sock = PathBuf::from(arg(a, 0)?);
    let l = UnixListener::bind(&sock)?;
    let st = run_hub(l, Duration::from_secs(5));
    let _ = fs::remove_file(&sock);
    let st = st?;
    println!("HUB clients={} frames={} delivered={} dropped={}", st.clients, st.frames, st.delivered, st.dropped);
    Ok(())
}

struct Plan { at: u64, dst: u8, kind: Kind, text: &'static str, incident: u64, done: bool }

fn script(id: u8) -> Vec<Plan> {
    let p = |at, dst, kind, text, incident| Plan { at, dst, kind, text, incident, done: false };
    match id {
        1 => vec![p(1500, 2, Kind::Ask, "PING: link check", 0), p(2000, 3, Kind::Ask, "STATUS? tps_bar fault seen", 0)],
        2 => vec![p(1600, 3, Kind::Note, "WITNESS READY", 0)],
        _ => vec![p(1700, 1, Kind::Sos, "tps_bar self-test: 1 / 8 inputs failed", 1), p(3000, 2, Kind::Note, "ACK WITNESS", 0),
                  p(3500, 1, Kind::Result, "HEALED: FORWARD 8/8 PASS", 1)],
    }
}

struct Out { log: File, events: File, nl: usize, ne: usize }
impl Out {
    fn flush(&mut self, n: &SwarmNode) -> Res<()> {
        for l in &n.log[self.nl..] { writeln!(self.log, "{l}")?; }
        for e in &n.events[self.ne..] { writeln!(self.events, "{e}")?; }
        self.nl = n.log.len();
        self.ne = n.events.len();
        Ok(())
    }
}

fn node(a: &[String]) -> Res<()> {
    let sock = PathBuf::from(arg(a, 0)?);
    let id: u8 = arg(a, 1)?.parse()?;
    let keys = read_keys(Path::new(arg(a, 2)?))?;
    let boot = u64::from_str_radix(arg(a, 3)?, 16)?;
    let ms: u64 = arg(a, 4)?.parse()?;
    let dir = PathBuf::from(arg(a, 5)?);
    let mut out = Out { log: File::create(dir.join(format!("node{id:02}.log")))?, events: File::create(dir.join(format!("node{id:02}.events")))?, nl: 0, ne: 0 };
    let mut link = UnixLink::connect(&sock, id, Role::Node)?;
    let mut n = SwarmNode::new(NodeConfig { id, mask: 7, boot, fault: id == 3 }, keys);
    n.ready("UNIX:LINK");
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut plan = script(id);
    let mut replies: Vec<(u8, u64)> = Vec::new();
    let (mut next_beacon, mut next_stat, mut seen) = (0u64, 1000u64, 0usize);
    while now() < ms {
        let t = now();
        if t >= next_beacon { link.send(&n.beacon())?; next_beacon = t + 250; }
        if let Some(f) = link.recv(Duration::from_millis(10))? {
            for o in n.on_frame(&f, now()) { link.send(&o)?; }
        }
        while seen < n.inbox.len() {
            let m = &n.inbox[seen];
            if m.kind == Kind::Ask { replies.push((m.from, m.id)); }
            seen += 1;
        }
        let t = now();
        let mut i = 0;
        while i < replies.len() {
            let (dst, ask) = replies[i];
            let text: &[u8] = if id == 2 { b"PONG" } else { b"FAULT 101 slot gen 1 crc c88fa686" };
            match n.send(dst, Kind::Reply, text, ask, 0, t) {
                Ok(f) => { link.send(&f)?; replies.remove(i); }
                Err(_) => i += 1,
            }
        }
        for p in plan.iter_mut().filter(|p| !p.done && p.at <= t) {
            if let Ok(f) = n.send(p.dst, p.kind, p.text.as_bytes(), 0, p.incident, t) { link.send(&f)?; p.done = true; }
        }
        for f in n.tick(t) { link.send(&f)?; }
        if t >= next_stat { let line = n.stat(t).line(); n.log.push(line); next_stat += 1000; }
        out.flush(&n)?;
    }
    let line = n.stat(now()).line();
    n.log.push(line);
    out.flush(&n)?;
    Ok(())
}

fn rebuild_tcp(frame: &[u8], payload: &[u8]) -> Res<Vec<u8>> {
    let s = parse_tcp_frame(frame).map_err(|e| format!("{e:?}"))?;
    Ok(tcp_frame(&TcpSegment { payload, ..s }))
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> { h.windows(n.len()).position(|w| w == n) }

fn bump_hex(c: u8) -> u8 { if c == b'0' { b'1' } else { b'0' } }

fn attack(a: &[String]) -> Res<()> {
    let sock = PathBuf::from(arg(a, 0)?);
    let ms: u64 = arg(a, 1)?.parse()?;
    let dir = PathBuf::from(arg(a, 2)?);
    let mut log = File::create(dir.join("attack.log"))?;
    let mut link = UnixLink::connect(&sock, 9, Role::Tap)?;
    let wrong = SwarmKeys::generate()?;
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut beacons: Vec<Vec<u8>> = Vec::new();
    let mut requests: Vec<Vec<u8>> = Vec::new();
    let mut step = 0usize;
    let first_at = 4300u64.min(ms.saturating_sub(2000));
    while now() < ms {
        match link.recv(Duration::from_millis(10)) {
            Ok(Some(f)) => {
                if f.len() == BEACON_FRAME_LEN && f[0] == 0xff { beacons.push(f); }
                else if let Ok(s) = parse_tcp_frame(&f) { if s.dport == HTTP_PORT { requests.push(f); } }
            }
            Ok(None) => {}
            Err(_) => break,
        }
        let t = now();
        if t < first_at + 60 * step as u64 { continue; }
        let src_of = |f: &Vec<u8>| f[11];
        let last_beacon = |n: u8| beacons.iter().rev().find(|f| src_of(f) == n).cloned();
        let req = |s: u8, d: u8, first: bool| {
            let mut it = requests.iter().filter(|f| f[11] == s && f[5] == d);
            if first { it.next().cloned() } else { it.next_back().cloned() }
        };
        let mut send: Vec<Vec<u8>> = Vec::new();
        let name = match step {
            0 => { if let Some(f) = beacons.iter().find(|f| src_of(f) == 3).cloned() { send.push(f); } "beacon-replay old node-3 beacon -> nodes 01,02 expect Replay" }
            1 => { if let Some(f) = last_beacon(2) { let mut p = [0u8; 80]; p.copy_from_slice(&f[42..122]); p[39] ^= 0x40; send.push(beacon_frame(2, &p, 0x7701)); } "beacon-tamper payload (seq byte) of node-2 beacon -> nodes 01,03 expect BadMac" }
            2 => { if let Some(f) = last_beacon(1) { let mut p = [0u8; 80]; p.copy_from_slice(&f[42..122]); p[70] ^= 0x01; send.push(beacon_frame(1, &p, 0x7702)); } "beacon-tamper MAC of node-1 beacon -> nodes 02,03 expect BadMac" }
            3 => { if let Some(mut f) = last_beacon(1) { f[22] ^= 0x01; send.push(f); } "beacon-tamper IPv4 header (TTL) of node-1 frame -> nodes 02,03 expect Frame" }
            4 => {
                if let Some(f) = last_beacon(3) {
                    if let Ok((mut b, _)) = Beacon::decode(&f[42..122]) {
                        b.seq += 1000;
                        let mac = hmac_sha256(&wrong.beacon, &Beacon::mac_input(&b.body()));
                        let mut tag = [0u8; 16];
                        tag.copy_from_slice(&mac[..16]);
                        send.push(beacon_frame(3, &b.with_tag(&tag), 0x7704));
                    }
                }
                "beacon-wrong-key node-3 beacon signed with another swarm key -> nodes 01,02 expect BadMac"
            }
            5 => { if let Some(f) = last_beacon(2) { send.push(f[..100].to_vec()); } "beacon-truncated 100-byte node-2 frame -> nodes 01,03 expect Frame(Length)" }
            6 => { if let Some(f) = req(1, 2, false) { send.push(f); } "rpc-replay exact retry of 1->2 request -> node 02 expect answer from cache, no second delivery" }
            7 => { if let Some(f) = req(3, 1, true) { send.push(f); } "rpc-replay stale (oldest) 3->1 request -> node 01 expect 401 Replay" }
            8 => {
                if let Some(f) = req(2, 3, false) {
                    let mut p = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?.payload.to_vec();
                    if let Some(b) = find(&p, b"\r\n\r\n") { if let Some(i) = p[b..].iter().position(|c| c.is_ascii_digit()) { let j = b + i; p[j] = if p[j] == b'1' { b'2' } else { b'1' }; } }
                    send.push(rebuild_tcp(&f, &p)?);
                }
                "rpc-tamper payload of 2->3 request -> node 03 expect 401 BadMac"
            }
            9 => {
                if let Some(f) = req(2, 3, false) {
                    let mut p = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?.payload.to_vec();
                    if let Some(i) = find(&p, b"X-Swarm: ") { let j = i + 9 + 53; p[j] = bump_hex(p[j]); }
                    send.push(rebuild_tcp(&f, &p)?);
                }
                "rpc-tamper header (X-Swarm counter) of 2->3 request -> node 03 expect 401 BadMac"
            }
            10 => {
                if let Some(f) = req(2, 3, false) {
                    let mut p = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?.payload.to_vec();
                    if let Some(i) = find(&p, b"Bearer ") { let j = i + 7; p[j] = bump_hex(p[j]); }
                    send.push(rebuild_tcp(&f, &p)?);
                }
                "rpc-tamper MAC (Bearer tag) of 2->3 request -> node 03 expect 401 BadMac"
            }
            11 => {
                if let Some(f) = req(1, 3, false) {
                    let p = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?.payload.to_vec();
                    if let Some(i) = find(&p, b"X-Swarm: ") {
                        let v = String::from_utf8_lossy(&p[i + 9..i + 9 + 54]).to_string();
                        if let Some(x) = XSwarm::parse(v.as_bytes()) {
                            let forged = XSwarm { counter: x.counter + 100, ..x };
                            let msg = SwarmMsg { from: 1, to: 3, id: 99, reply_to: 0, incident: 0, kind: Kind::Note, hops: 0, text: b"forged".to_vec() };
                            if let Some((q, _)) = Swm1::new(1, x.src_boot, wrong.clone()).sign_request(Route::Msg, forged, msg.to_json().into_bytes()) {
                                send.push(rebuild_tcp(&f, &q.to_wire(0))?);
                            }
                        }
                    }
                }
                "rpc-wrong-key 1->3 note signed with another pair key -> node 03 expect 401 BadMac"
            }
            12 => {
                if let Some(f) = req(1, 2, false) {
                    let p = parse_tcp_frame(&f).map_err(|e| format!("{e:?}"))?.payload.to_vec();
                    send.push(rebuild_tcp(&f, &p[..p.len() / 2])?);
                    send.push(f[..40].to_vec());
                }
                "rpc-truncated half request and 40-byte frame 1->2 -> node 02 expect INCOMPLETE and BADFRAME"
            }
            13 => {
                writeln!(log, "{t} ATTACK link-bad-length prefix 5 -> switch expect connection dropped")?;
                let _ = link.send_raw(&[0, 0, 0, 5, 1, 2, 3, 4, 5]);
                step += 1;
                continue;
            }
            _ => { if t > first_at + 2000 { break; } continue; }
        };
        writeln!(log, "{t} ATTACK {name} frames={}", send.len())?;
        for f in send { link.send(&f)?; }
        step += 1;
    }
    writeln!(log, "{} DONE captured beacons={} requests={}", now(), beacons.len(), requests.len())?;
    Ok(())
}

struct Checks { lines: Vec<String>, failed: usize }
impl Checks {
    fn check(&mut self, ok: bool, what: String) { if !ok { self.failed += 1; } self.lines.push(format!("{} {what}", if ok { "PASS" } else { "FAIL" })); }
}

fn count(text: &str, needle: &str) -> usize { text.lines().filter(|l| l.contains(needle)).count() }

#[allow(clippy::needless_range_loop)]
fn verify(dir: &Path, codes: &[(String, Option<i32>)]) -> Res<()> {
    let mut c = Checks { lines: Vec::new(), failed: 0 };
    for (name, code) in codes { c.check(*code == Some(0), format!("{name} exited with {code:?}")); }
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap_or_default();
    let logs: Vec<String> = (1..=3).map(|n| read(&format!("node{n:02}.log"))).collect();
    let ev: Vec<String> = (1..=3).map(|n| read(&format!("node{n:02}.events"))).collect();
    let rx: [&[(&str, usize)]; 3] = [
        &[("[RX <- Node 2] HMAC OK", 1), ("[RX SOS <- Node 3] HMAC OK", 1), ("[RX <- Node 3] HMAC OK", 2)],
        &[("[RX <- Node 1] HMAC OK", 1), ("[RX <- Node 3] HMAC OK", 1)],
        &[("[RX <- Node 1] HMAC OK", 1), ("[RX <- Node 2] HMAC OK", 1)],
    ];
    let tx: [&[(&str, usize)]; 3] = [
        &[("[TX ASK -> NODE 02] HMAC-SHA256", 1), ("[TX ASK -> NODE 03] HMAC-SHA256", 1)],
        &[("[TX REPLY -> NODE 01] HMAC-SHA256", 1), ("[TX NOTE -> NODE 03] HMAC-SHA256", 1)],
        &[("[TX SOS -> NODE 01] HMAC-SHA256", 1), ("[TX REPLY -> NODE 01] HMAC-SHA256", 1), ("[TX RESULT -> NODE 01] HMAC-SHA256", 1), ("[TX NOTE -> NODE 02] HMAC-SHA256", 1)],
    ];
    for i in 0..3 {
        let n = i + 1;
        c.check(logs[i].lines().next() == Some(format!("SW READY UNIX:LINK {n}").as_str()), format!("node{n:02} first line is SW READY UNIX:LINK {n}"));
        for (l, k) in rx[i] { let got = logs[i].lines().filter(|x| x == l).count(); c.check(got == *k, format!("node{n:02} '{l}' x{got} (want {k}, exactly once per message)")); }
        for (l, k) in tx[i] { let got = logs[i].lines().filter(|x| x == l).count(); c.check(got == *k, format!("node{n:02} '{l}' x{got} (want {k})")); }
        let want_rx: usize = rx[i].iter().map(|x| x.1).sum();
        let want_tx: usize = tx[i].iter().map(|x| x.1).sum();
        c.check(count(&ev[i], " DELIVER ") == want_rx, format!("node{n:02} deliveries {} (want {want_rx})", count(&ev[i], " DELIVER ")));
        c.check(count(&ev[i], " RECEIPT ") == want_tx, format!("node{n:02} verified receipts {} (want {want_tx})", count(&ev[i], " RECEIPT ")));
        c.check(count(&ev[i], " REFUSED ") == 0 && count(&ev[i], " REJECT msg ") == 0, format!("node{n:02} no refused messages in the clean exchange"));
        let last = logs[i].lines().rev().find(|l| l.starts_with("SW STAT ")).and_then(|l| SwStat::parse(l).ok());
        match last {
            Some(s) => {
                let peers_ok = (1..=3u8).filter(|p| usize::from(*p) != n).all(|p| s.get(&format!("s{p}")) == 1);
                c.check(peers_ok, format!("node{n:02} final SW STAT: both peers SEEN (s=1)"));
                c.check(s.get("accepted") >= 20, format!("node{n:02} beacons accepted {} (>= 20)", s.get("accepted")));
                c.check(s.get("rejected") >= 3, format!("node{n:02} beacons rejected {} (>= 3)", s.get("rejected")));
                c.check(s.get("records") as usize == want_rx, format!("node{n:02} records {} (want {want_rx})", s.get("records")));
            }
            None => c.check(false, format!("node{n:02} has a final SW STAT line")),
        }
    }
    let expect: [&[(&str, usize)]; 3] = [
        &[("REJECT beacon src=3 reason=Replay", 1), ("REJECT beacon src=2 reason=BadMac", 1), ("REJECT beacon src=3 reason=BadMac", 1),
          ("REJECT beacon src=2 reason=Frame(Length", 1), ("REJECT rpc src=3 code=401 reason=Replay", 1), ("STRAY response src=2", 1)],
        &[("REJECT beacon src=3 reason=Replay", 1), ("REJECT beacon src=1 reason=BadMac", 1), ("REJECT beacon src=1 reason=Frame(", 1),
          ("REJECT beacon src=3 reason=BadMac", 1), ("RETRY rpc src=1", 1), ("INCOMPLETE rpc src=1", 1), ("BADFRAME", 1)],
        &[("REJECT beacon src=2 reason=BadMac", 1), ("REJECT beacon src=1 reason=BadMac", 1), ("REJECT beacon src=1 reason=Frame(", 1),
          ("REJECT beacon src=2 reason=Frame(Length", 1), ("REJECT rpc src=2 code=401 reason=BadMac", 3), ("REJECT rpc src=1 code=401 reason=BadMac", 1)],
    ];
    for i in 0..3 {
        for (needle, k) in expect[i] { let got = count(&ev[i], needle); c.check(got >= *k, format!("node{:02} '{needle}' x{got} (want >= {k})", i + 1)); }
    }
    let attacks = read("attack.log");
    c.check(count(&attacks, " ATTACK ") == 14, format!("attacker ran {} of 14 attacks", count(&attacks, " ATTACK ")));
    c.check(count(&attacks, " frames=0") == 0, "every attack found a captured frame to use".into());
    let hub = read("hub.out");
    c.check(hub.contains("clients=4") && hub.contains("dropped=1"), format!("switch: {} (want clients=4 dropped=1)", hub.trim()));
    c.check(!dir.join("link.sock").exists() && !dir.join("swarm.keys").exists(), "socket and key file removed".into());
    let summary = format!("S4 link simulation: {} checks, {} failed\n{}\n", c.lines.len(), c.failed, c.lines.join("\n"));
    fs::write(dir.join("summary.txt"), &summary)?;
    print!("{summary}");
    if c.failed == 0 { Ok(()) } else { Err(format!("{} checks failed", c.failed).into()) }
}
