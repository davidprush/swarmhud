//! SwarmHUD S9 live run: N real OS processes (`swarmhud-s8-net s9-node`) self-heal over real loopback UDP sockets.
//!
//! Each node loads its S9 config (`host=`, `roles=`, `peers=` plus per-peer `addr.<host>=`), derives its host-keyed id,
//! beacons its roles (signed HELLO; peers become reachable when a HELLO arrives and dark after 900 ms of silence), and runs
//! [crate::cluster::HealCoordinator]: SOS to every reachable off-host Doctor, first verified PATCH wins, VERIFY to every
//! reachable off-host Witness, strict-majority AGREE commits, DISAGREE majority or split rolls back, missing role holds.
//! Every datagram is HMAC-SHA256 signed with the swarm repair key read by SecItemCopyMatching from an isolated temporary
//! keychain (created and deleted by `s9-run`). GET /swarm/status (S9 fields) is served on 127.0.0.1 by every node.
//! The Doctor patch is the canonical S7 fixture (no live codegen) and a Witness's vote is its configured `vote=` (the
//! split-vote scenario injects one DISAGREE); the S7/S8 three-node runners are unchanged.

use crate::cluster::{node_id_for_host, normalize_host, status_json, HealCoordinator, NodeConfig, PatchOutcome, Registry, RoleSet, RoundState, S9Role};
use crate::status_http;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use swarmhud_repair::repair_key;
use swarmhud_signing::keychain::{KeychainStore, TempKeychain};
use swarmhud_signing::keys::{forget, load_keys, provision};
use swarmhud_signing::sha::{ct_eq, hex, hmac_sha256, unhex};
use swarmhud_signing::SwarmKeys;
use swarmhud_transport::switch::epoch_ms;

/// Errors.
pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

const HELLO_MS: u64 = 150;
const DARK_MS: u64 = 900;
const FAULT_AT: u64 = 1500;
const RESEND_MS: u64 = 400;
/// Node run length (ms after t0).
pub const END_MS: u64 = 4500;

fn sign(key: &[u8; 32], body: &str) -> String { format!("{body}|{}", hex(&hmac_sha256(key, body.as_bytes()))) }
fn open<'a>(key: &[u8; 32], msg: &'a str) -> Option<&'a str> {
    let (b, m) = msg.rsplit_once('|')?;
    let got = unhex(m, 32)?;
    ct_eq(&hmac_sha256(key, b.as_bytes()), &got).then_some(b)
}

struct Node {
    me: NodeConfig,
    reg: Registry,
    hc: HealCoordinator,
    sock: UdpSocket,
    key: [u8; 32],
    addrs: BTreeMap<String, SocketAddr>,
    seen: BTreeMap<String, u64>,
    log: Vec<String>,
    t0: u64,
    vote_agree: bool,
}

impl Node {
    fn now(&self) -> u64 { epoch_ms().saturating_sub(self.t0) }
    fn say(&mut self, s: String) { let n = self.now(); self.log.push(format!("{n} S9 {s}")); }
    fn send_to(&self, host: &str, body: &str) {
        if let Some(a) = self.addrs.get(host) { let _ = self.sock.send_to(sign(&self.key, body).as_bytes(), a); }
    }
    fn host_of(&self, id: u32) -> Option<String> { self.reg.peers().find(|p| p.id == id).map(|p| p.host.clone()) }
    fn send_ids(&self, ids: &[u32], body: &str) { for id in ids { if let Some(h) = self.host_of(*id) { self.send_to(&h, body); } } }
    fn my_state(&self) -> Option<RoundState> { self.hc.round(self.me.node_id).map(|r| r.state.clone()) }
    fn sos(&mut self) {
        let ds = self.reg.off_host(self.me.node_id, S9Role::Doctor);
        self.send_ids(&ds, &format!("S9|{}|SOS|{:08x}|1", self.me.host, self.me.node_id));
        self.say(format!("SOS -> {} Doctor(s)", ds.len()));
    }
    fn verify_req(&mut self) {
        let ws = self.reg.off_host(self.me.node_id, S9Role::Witness);
        self.send_ids(&ws, &format!("S9|{}|VERIFY|{:08x}|1", self.me.host, self.me.node_id));
        self.say(format!("VERIFY -> {} Witness(es)", ws.len()));
    }
    fn membership(&mut self) {
        let before = self.my_state();
        self.hc.membership_changed(&self.reg);
        let after = self.my_state();
        if before != after {
            self.say(format!("ROUND {before:?} -> {after:?} (membership)"));
            if after == Some(RoundState::AwaitPatch) { self.sos(); }
        }
    }
    fn on(&mut self, body: &str) {
        let f: Vec<&str> = body.split('|').collect();
        if f.len() < 4 || f[0] != "S9" { return; }
        let from = normalize_host(f[1]);
        if from == self.me.host { return; }
        let fid = node_id_for_host(&from);
        let me = self.me.node_id;
        match f[2] {
            "H" => {
                let Ok(roles) = RoleSet::parse(f[3]) else { return };
                let was = self.reg.peers().any(|p| p.id == fid && p.reachable && p.roles == Some(roles));
                if self.reg.observe(&from, roles).is_ok() {
                    let n = self.now();
                    self.seen.insert(from.clone(), n);
                    if !was { self.say(format!("JOIN {from} roles={roles}")); self.membership(); }
                }
            }
            "SOS" if self.me.roles.has(S9Role::Doctor) && f.len() >= 5 => {
                self.say(format!("SOS from {from}: PATCH x*100/2500 (canonical fixture, verified)"));
                self.send_to(&from, &format!("S9|{}|PATCH|{}|{}|1", self.me.host, f[3], f[4]));
            }
            "PATCH" if f.len() >= 6 && u32::from_str_radix(f[3], 16) == Ok(me) => {
                let out = self.hc.patch(&self.reg, me, f[4].parse().unwrap_or(0), fid, f[5] == "1");
                match out {
                    PatchOutcome::Accepted => { self.say(format!("PATCH from {from} ACCEPTED (first verified)")); self.verify_req(); }
                    PatchOutcome::IgnoredDuplicate => self.say(format!("PATCH from {from} IGNORED_DUPLICATE")),
                    o => self.say(format!("PATCH from {from} {o:?}")),
                }
            }
            "VERIFY" if self.me.roles.has(S9Role::Witness) => {
                let v = if self.vote_agree { "1" } else { "0" };
                self.say(format!("VERIFY from {from}: vote {}", if self.vote_agree { "AGREE" } else { "DISAGREE" }));
                self.send_to(&from, &format!("S9|{}|VOTE|{}|{v}", self.me.host, f[3]));
            }
            "VOTE" if f.len() >= 5 && u32::from_str_radix(f[3], 16) == Ok(me) => {
                let before = self.my_state();
                let st = self.hc.vote(&self.reg, me, fid, f[4] == "1");
                self.say(format!("VOTE from {from} {}", if f[4] == "1" { "AGREE" } else { "DISAGREE" }));
                if before.as_ref() != Some(&st) {
                    let s = self.hc.slot(me);
                    self.say(format!("ROUND {st:?} bank {} gen {}", s.bank, s.gen));
                }
            }
            _ => {}
        }
    }
}

/// One node process: `s9-node <dir> <conf> <keychain> <swarm> <t0>`.
pub fn node_main(a: &[String]) -> Res<()> {
    let g = |i: usize| a.get(i).cloned().ok_or_else(|| format!("missing argument {}", i + 1));
    let dir = PathBuf::from(g(0)?);
    let text = fs::read_to_string(g(1)?)?;
    let kc = PathBuf::from(g(2)?);
    let swarm: u32 = g(3)?.parse()?;
    let t0: u64 = g(4)?.parse()?;
    let me = NodeConfig::parse(&text)?;
    let kv = |k: &str| text.lines().find_map(|l| l.strip_prefix(&format!("{k}=")).map(|v| v.trim().to_string()));
    let mut addrs = BTreeMap::new();
    for l in text.lines() {
        if let Some(r) = l.strip_prefix("addr.") { if let Some((h, a)) = r.split_once('=') { addrs.insert(normalize_host(h), a.trim().parse::<SocketAddr>()?); } }
    }
    let port: u16 = kv("port").ok_or("port= missing")?.parse()?;
    let sock = UdpSocket::bind(SocketAddr::from(([127, 0, 0, 1], port)))?;
    sock.set_read_timeout(Some(Duration::from_millis(20)))?;
    let t = Instant::now();
    let keys = load_keys(&KeychainStore::isolated(kc.clone())?, swarm)?;
    let key = repair_key(&keys);
    let reg = Registry::new(me.clone())?;
    let mut n = Node { me: me.clone(), reg, hc: HealCoordinator::new(), sock, key, addrs, seen: BTreeMap::new(), log: Vec::new(), t0, vote_agree: kv("vote").as_deref() != Some("disagree") };
    n.log.push(format!("0 S9 NODE host={} id={:08x} roles={} peers={} keys=SecItemCopyMatching({}) load_ms={:.1}", me.host, me.node_id, me.roles, me.peers.join(","), kc.display(), t.elapsed().as_secs_f64() * 1e3));
    let body = Arc::new(Mutex::new(status_json(&n.reg, &n.hc)));
    let stop = Arc::new(AtomicBool::new(false));
    let l = status_http::bind_loopback()?;
    fs::write(dir.join(format!("{}.http", me.host)), l.local_addr()?.port().to_string())?;
    let (b2, s2) = (body.clone(), stop.clone());
    let http = std::thread::spawn(move || status_http::serve(l, b2, s2));
    let fault = kv("fault").as_deref() == Some("1") && me.roles.has(S9Role::Owner);
    let (mut last_hello, mut faulted, mut last_sos) = (0u64, false, 0u64);
    while epoch_ms() < t0 { std::thread::sleep(Duration::from_millis(5)); }
    let mut buf = [0u8; 1024];
    while n.now() < END_MS {
        let now = n.now();
        if now >= last_hello + HELLO_MS || last_hello == 0 {
            last_hello = now.max(1);
            let hb = format!("S9|{}|H|{}", n.me.host, n.me.roles);
            for h in n.addrs.keys().cloned().collect::<Vec<_>>() { n.send_to(&h, &hb); }
        }
        if let Ok((k, _)) = n.sock.recv_from(&mut buf) {
            let m = String::from_utf8_lossy(&buf[..k]).to_string();
            match open(&n.key, &m) { Some(b) => { let b = b.to_string(); n.on(&b); } None => n.say("DROP bad HMAC".into()) }
        }
        let now = n.now();
        let gone: Vec<String> = n.seen.iter().filter(|(_, t)| now > **t + DARK_MS).map(|(h, _)| h.clone()).collect();
        for h in gone { n.seen.remove(&h); n.reg.dark(&h); n.say(format!("DARK {h}")); n.membership(); }
        if fault && !faulted && now >= FAULT_AT {
            faulted = true;
            let st = n.hc.fault(&n.reg, n.me.node_id, 1);
            n.say(format!("SELFTEST FAIL 2475/2501 -> ROUND {st:?}"));
            if st == RoundState::AwaitPatch { n.sos(); last_sos = now; }
        }
        if faulted && n.my_state() == Some(RoundState::AwaitPatch) && now > last_sos + RESEND_MS { n.sos(); last_sos = now; }
        if let Ok(mut b) = body.lock() { *b = status_json(&n.reg, &n.hc); }
    }
    stop.store(true, Ordering::Relaxed);
    let _ = http.join();
    let fin = status_json(&n.reg, &n.hc);
    n.say("END".into());
    fs::write(dir.join(format!("{}.status.json", me.host)), &fin)?;
    let mut f = fs::File::create(dir.join(format!("{}.log", me.host)))?;
    for l in &n.log { writeln!(f, "{l}")?; }
    Ok(())
}

/// Scenario checks over the live /swarm/status bodies (by host) and the joined node logs.
type Checks = dyn Fn(&BTreeMap<String, String>, &str) -> Vec<(bool, String)>;

/// One scenario node: host, roles, faults (Owner self-test fails), Witness vote AGREE.
struct Sn { host: &'static str, roles: &'static str, fault: bool, agree: bool }
fn sn(host: &'static str, roles: &'static str, fault: bool, agree: bool) -> Sn { Sn { host, roles, fault, agree } }

fn keychain_view() -> String {
    let q = |args: &[&str]| std::process::Command::new("/usr/bin/security").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    format!("search:{}default:{}", q(&["list-keychains", "-d", "user"]), q(&["default-keychain", "-d", "user"]))
}

fn row(host: &str, state: &str, bank: char, gen: u32) -> String {
    format!(r#""id": "{:08x}", "state": "{state}", "bank": "{bank}", "gen": {gen}"#, node_id_for_host(host))
}

/// Run one scenario; returns check lines (PASS/FAIL).
fn scenario(root: &Path, exe: &Path, name: &str, nodes: &[Sn], checks: &Checks) -> Res<Vec<(bool, String)>> {
    let dir = root.join(name);
    if dir.exists() { fs::remove_dir_all(&dir)?; }
    fs::create_dir_all(&dir)?;
    let kv0 = keychain_view();
    let swarm = 9_000_000 + (epoch_ms() % 100_000) as u32;
    let mut out = Vec::new();
    let tk = TempKeychain::create(&dir)?;
    let mut store = tk.store()?;
    let keys = SwarmKeys::generate()?;
    provision(&mut store, swarm, &keys)?;
    let mut ports = Vec::new();
    {
        let held: Vec<UdpSocket> = nodes.iter().map(|_| UdpSocket::bind("127.0.0.1:0")).collect::<Result<_, _>>()?;
        for s in &held { ports.push(s.local_addr()?.port()); }
    }
    let hosts: Vec<&str> = nodes.iter().map(|n| n.host).collect();
    for (i, n) in nodes.iter().enumerate() {
        let peers: Vec<&str> = hosts.iter().copied().filter(|h| *h != n.host).collect();
        let mut c = format!("# S9 live-run node config
host={}
roles={}
peers={}
port={}
fault={}
vote={}
", n.host, n.roles, peers.join(","), ports[i], u8::from(n.fault), if n.agree { "agree" } else { "disagree" });
        for (j, h) in hosts.iter().enumerate() { if j != i { c.push_str(&format!("addr.{h}=127.0.0.1:{}
", ports[j])); } }
        fs::write(dir.join(format!("{}.conf", n.host)), c)?;
    }
    let t0 = epoch_ms() + 800;
    let mut kids = Vec::new();
    for n in nodes {
        let o = fs::File::create(dir.join(format!("{}.out", n.host)))?;
        let child = std::process::Command::new(exe).args(["s9-node", &dir.display().to_string(), &dir.join(format!("{}.conf", n.host)).display().to_string(), &tk.path().display().to_string(), &swarm.to_string(), &t0.to_string()])
            .stdout(o.try_clone()?).stderr(o).spawn()?;
        kids.push(child);
    }
    let pids: Vec<u32> = kids.iter().map(|k| k.id()).collect();
    while epoch_ms() < t0 + END_MS - 600 { std::thread::sleep(Duration::from_millis(20)); }
    let mut live = BTreeMap::new();
    for n in nodes {
        let port: u16 = fs::read_to_string(dir.join(format!("{}.http", n.host))).ok().and_then(|p| p.trim().parse().ok()).unwrap_or(0);
        let body = status_http::get(port, "/swarm/status").map(|(c, b)| if c == 200 { b } else { String::new() }).unwrap_or_default();
        fs::write(dir.join(format!("{}.swarm_status.json", n.host)), &body)?;
        live.insert(n.host.to_string(), body);
    }
    let deadline = Instant::now() + Duration::from_millis(4000);
    let mut codes = Vec::new();
    for mut k in kids {
        loop {
            if let Some(s) = k.try_wait()? { codes.push(s.code()); break; }
            if Instant::now() > deadline { let _ = k.kill(); let _ = k.wait(); codes.push(None); break; }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let logs: String = nodes.iter().map(|n| fs::read_to_string(dir.join(format!("{}.log", n.host))).unwrap_or_default()).collect();
    out.push((codes.iter().all(|c| *c == Some(0)), format!("{name}: {} node processes exited 0 ({codes:?})", nodes.len())));
    out.push((nodes.iter().all(|n| live.get(n.host).is_some_and(|b| b.contains(r#""stage": "S9""#))), format!("{name}: every node served GET /swarm/status (S9 fields) on 127.0.0.1 while running")));
    out.push((!logs.contains("DROP bad HMAC") && logs.matches("S9 NODE").count() == nodes.len() && logs.contains("keys=SecItemCopyMatching"), format!("{name}: keys from the temp keychain (SecItemCopyMatching), every datagram HMAC-verified")));
    out.extend(checks(&live, &logs));
    let removed = forget(&mut store, swarm)?;
    drop(store);
    drop(tk);
    let kv1 = keychain_view();
    let left_kc: Vec<String> = fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|f| f.contains("keychain") || f.ends_with(".key")).collect();
    let list = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    let socks = std::process::Command::new("/usr/sbin/lsof").args(["-nP", "-a", "-p", &list, "-i4"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let alive = std::process::Command::new("/bin/ps").args(["-o", "pid=", "-p", &list]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    out.push((removed == 5 && left_kc.is_empty() && kv1 == kv0, format!("{name}: keys forgotten ({removed}/5), temp keychain removed (left: {left_kc:?}), keychain_unchanged={}", if kv1 == kv0 { "yes" } else { "no" })));
    out.push((socks.trim().is_empty() && alive.is_empty(), format!("{name}: 0 leftover sockets, 0 stray processes")));
    Ok(out)
}

/// The S9 live run: `s9-run <dir>` (1, 2, 3, 4 and 6 node processes on 127.0.0.1).
pub fn run_main(a: &[String]) -> Res<()> {
    let root = PathBuf::from(a.first().ok_or("usage: s9-run <dir>")?);
    fs::create_dir_all(&root)?;
    let exe = std::env::current_exe()?;
    let mut progress = fs::OpenOptions::new().create(true).append(true).open(root.join("progress.log"))?;
    let mut summary = String::new();
    let has = |b: &BTreeMap<String, String>, h: &str, s: &str| b.get(h).is_some_and(|x| x.contains(s));
    let scs: Vec<(&str, Vec<Sn>, Box<Checks>)> = vec![
        ("n1_local", vec![sn("solo", "Owner,Doctor,Witness", true, true)], Box::new(move |b, _| vec![
            (has(b, "solo", r#""mode": "local""#) && has(b, "solo", r#""self_heal": "unavailable""#) && has(b, "solo", &row("solo", "unavailable", 'A', 1)), "1 node: mode local, self_heal unavailable, round unavailable, slot A/1".into())])),
        ("n2_heal", vec![sn("own", "Owner", true, true), sn("docwit", "Doctor,Witness", false, true)], Box::new(move |b, l| vec![
            (has(b, "own", &row("own", "committed", 'B', 2)) && has(b, "own", r#""mode": "swarm""#) && l.contains("ACCEPTED"), "2 nodes Owner + Doctor,Witness: healed over real sockets (committed, bank B gen 2)".into())])),
        ("n2_hold", vec![sn("own", "Owner", true, true), sn("doc", "Doctor", false, true)], Box::new(move |b, l| vec![
            (has(b, "own", r#""self_heal": "held""#) && has(b, "own", r#""missing_roles": ["Witness"]"#) && has(b, "own", &row("own", "held", 'A', 1)) && !l.contains("ACCEPTED"), "2 nodes Owner + Doctor: held safe, missing_roles [Witness], no patch accepted, slot A/1".into())])),
        ("n3_dynamic", vec![sn("alpha", "Owner,Witness", true, true), sn("beta", "Owner,Doctor", false, true), sn("gamma", "Doctor,Witness", false, true)], Box::new(move |b, l| vec![
            (has(b, "alpha", &row("alpha", "committed", 'B', 2)) && l.contains("IGNORED_DUPLICATE"), "3 nodes dynamic roles (Owner,Witness / Owner,Doctor / Doctor,Witness): healed, second Doctor's patch ignored".into()),
            (has(b, "beta", r#""self_heal": "ready""#), "3 nodes: non-faulty Owner beta reports self_heal ready".into())])),
        ("n4_split", vec![sn("own", "Owner", true, true), sn("doc", "Doctor", false, true), sn("wit1", "Witness", false, true), sn("wit2", "Witness", false, false)], Box::new(move |b, l| vec![
            (has(b, "own", &row("own", "rolled_back", 'A', 1)) && l.contains("vote AGREE") && l.contains("vote DISAGREE"), "4 nodes Witness split 1 AGREE / 1 DISAGREE: rolled back, no commit, slot A/1".into())])),
        ("n6_multi", vec![sn("own1", "Owner", true, true), sn("own2", "Owner", true, true), sn("doc1", "Doctor", false, true), sn("doc2", "Doctor", false, true), sn("wit1", "Witness", false, true), sn("dw", "Doctor,Witness", false, true)], Box::new(move |b, l| vec![
            (has(b, "own1", &row("own1", "committed", 'B', 2)) && has(b, "own2", &row("own2", "committed", 'B', 2)), "6 nodes: both Owners healed independently (committed B/2 each)".into()),
            (l.matches("IGNORED_DUPLICATE").count() >= 2 && l.matches("ACCEPTED").count() == 2, format!("6 nodes: 3 Doctors, first verified patch wins per Owner (accepted 2, duplicates ignored {})", l.matches("IGNORED_DUPLICATE").count())),
            (l.matches("vote AGREE").count() >= 4, "6 nodes: 2 Witnesses voted for each Owner (majority of 2 = both)".into())])),
    ];
    let mut failed = 0;
    for (name, nodes, ck) in &scs {
        let w = Instant::now();
        let lines = scenario(&root, &exe, name, nodes, ck.as_ref()).unwrap_or_else(|e| vec![(false, format!("{name}: error {e}"))]);
        let f = lines.iter().filter(|l| !l.0).count();
        failed += f;
        let head = format!("== {name}: {} ({} nodes, {} checks, {f} failed, {:.1} s)", if f == 0 { "PASS" } else { "FAIL" }, nodes.len(), lines.len(), w.elapsed().as_secs_f64());
        println!("{head}");
        writeln!(progress, "{head}")?;
        for (ok, l) in &lines { let s = format!("  {} {l}", if *ok { "PASS" } else { "FAIL" }); println!("{s}"); writeln!(progress, "{s}")?; }
        summary.push_str(&format!("S9_NET_{}={}
", name.to_ascii_uppercase(), if f == 0 { "PASS" } else { "FAIL" }));
    }
    let last = format!("S9_NET={}
S9_NET_FAILED_CHECKS={failed}
", if failed == 0 { "PASS" } else { "FAIL" });
    print!("{last}");
    summary.push_str(&last);
    fs::write(root.join("summary.env"), summary)?;
    if failed == 0 { Ok(()) } else { Err(format!("{failed} checks failed").into()) }
}
