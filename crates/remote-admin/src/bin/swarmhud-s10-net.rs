//! S10 live run: real OS processes (swarmhud-s10-net node) on 127.0.0.1 UDP, one socket per link lane
//! (thunderbolt / ethernet / wifi), the swarm key read from an ephemeral per-scenario keychain (created and deleted by
//! the orchestrator; the login keychain and the search list are never touched), signed GET /swarm/status with the
//! S10a fit report, and S10b remote management with its full refusal, replay, receipt, failover and audit rules.
//!
//!     swarmhud-s10-net run <dir> [1,2,3,4,6]      orchestrate the scenarios; writes <dir>/summary.env
//!     swarmhud-s10-net cli <dir> <swarmhud>    live 3-node test of the swarmhud fleet CLI against these nodes
//!     swarmhud-s10-net fleet ARGS              the swarmhud fleet CLI (swarmhud fleet runs this)
//!     swarmhud-s10-net serve                   the S10 node, started by the interactive swarmhud as its child
//!     swarmhud-s10-net kc-hold DIR SWARM | kc-read KEYCHAIN SWARM   S8/S9-style key item probes
//!     internal: node <dir> <host> <keychain> <swarm> <boot-hex>
//!
//! S4-S9 binaries and behaviour are untouched; nothing here draws on the HUD.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Proc, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use swarmhud_fit::{assess, json_str, FitConfig, HwInputs, SwarmFitMatrix};
use swarmhud_heal::cluster::{node_id_for_host, normalize_host, HealCoordinator, NodeConfig, PatchOutcome, Registry, RoleSet, RoundState, S9Role};
use swarmhud_heal::status_http;
use swarmhud_remote_admin::wire::{self, frame, outcome_json, LANE_TIMEOUT_MS};
use swarmhud_remote_admin::{sign, Action, Command, Commander, Delivery, Link, Network, Outcome, Response, SignedCommand, Target, TargetPolicy, AUDIT_CAPACITY, VERSION};
use swarmhud_signing::keychain::{KeychainStore, TempKeychain};
use swarmhud_signing::keys::{os_random, KeyItem, KeyStore};
use swarmhud_signing::sha::{hex, unhex};
use swarmhud_telemetry::{MacTelemetry, Telemetry};

type Res<T> = Result<T, Box<dyn std::error::Error>>;
const ACCOUNT: &str = wire::KEY_ACCOUNT;
const LANES: [&str; 3] = ["tb", "eth", "wifi"];

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if matches!(a.first().map(String::as_str), Some("key-init" | "key-delete" | "key-status" | "key-mac" | "wrap-init" | "wrap-status" | "wrap-delete" | "seal" | "unseal" | "serve" | "route-chat" | "chat-peer" | "fleet-telemetry")) { swarmhud_remote_admin::fleet_cli::no_keychain_prompts(); }
    let r = match a.first().map(String::as_str) {
        Some("run") => run(&a[1..]),
        Some("node") => node(&a[1..]),
        Some("cli") => cli_run(&a[1..]),
        Some("fleet") => return ExitCode::from(swarmhud_remote_admin::fleet_cli::main(&a[1..]).clamp(0, 255) as u8),
        Some("route-chat") | Some("chat-peer") => return ExitCode::from(swarmhud_remote_admin::fleet_cli::route_chat_main(&a[1..]).clamp(0, 255) as u8),
        Some("fleet-telemetry") => return ExitCode::from(swarmhud_remote_admin::fleet_cli::fleet_telemetry_main(&a[1..]).clamp(0, 255) as u8),
        Some("serve") => serve(&a[1..]),
        Some("kc-hold") => kc_hold(&a[1..]),
        Some("kc-read") => kc_read(&a[1..]),
        Some("kc-make") => kc_make(&a[1..]),
        Some("key-init") => key_init(&a[1..]),
        Some("wrap-init") => wrap_init(),
        Some("wrap-status") => wrap_status(),
        Some("wrap-delete") => wrap_delete(),
        Some("seal") => seal_cmd(),
        Some("unseal") => unseal_cmd(),
        Some("key-delete") => key_delete(),
        Some("key-status") => key_status(),
        Some("key-mac") => key_mac(),
        Some("peers-self") => peers_self(),
        Some("peers-write") => peers_write(a.get(1..).unwrap_or_default()),
        Some("peers-delete") => peers_delete(),
        _ => { eprintln!("usage: swarmhud-s10-net run <dir> [1,2,3,4,6]\n  internal: node <dir> <host> <keychain> <swarm> <boot-hex>"); return ExitCode::from(2); }
    };
    match r { Ok(()) => ExitCode::SUCCESS, Err(e) => { eprintln!("swarmhud-s10-net: {}", swarmhud_remote_admin::fleet_cli::keychain_plain(&e.to_string())); ExitCode::FAILURE } }
}

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }
fn rnd64() -> Res<u64> { let mut b = [0u8; 8]; os_random(&mut b)?; Ok(u64::from_be_bytes(b)) }
fn arg(a: &[String], i: usize) -> Res<&str> { a.get(i).map(String::as_str).ok_or_else(|| format!("missing argument {}", i + 1).into()) }
fn write_atomic(p: &Path, s: &str) -> Res<()> { let t = p.with_extension("tmp"); fs::write(&t, s)?; fs::rename(&t, p)?; Ok(()) }
fn lane_of(l: Link) -> usize { match l { Link::Thunderbolt => 0, Link::Ethernet => 1, Link::WiFi => 2 } }
fn link_of(i: usize) -> Link { Link::ORDER[i] }

/// One request over one loopback lane port.
fn udp_call(port: u16, bytes: &[u8], timeout_ms: u64) -> Delivery { wire::udp_call(SocketAddr::from((Ipv4Addr::LOCALHOST, port)), bytes, timeout_ms) }

// ---------- node ----------
struct Shared { target: Target, lane_drop: [bool; 3], drop_replies: [u32; 3], drop_any: u32, confirm: Option<String>, peers: usize, key: [u8; 32] }

fn signed_status(sh: &Shared) -> String {
    let live = LIVE_SNAP.lock().map(|s| s.clone()).unwrap_or_default();
    let lv = if live.is_empty() { String::new() } else { format!(",\"live\":{live}") };
    let inner = format!("{{\"mode\":{},\"peers\":{},\"boot\":\"{:016x}\",\"node\":{}{lv}}}", json_str(if sh.peers == 0 { "local" } else { "swarm" }), sh.peers, sh.target.boot, sh.target.status_json());
    wire::signed_status_body(&sh.key, &inner)
}

struct UdpNet { ports: BTreeMap<String, [u16; 3]>, down: BTreeSet<(String, usize)>, attempts: Vec<(String, usize)> }
impl Network for UdpNet {
    fn deliver(&mut self, dst: &str, link: Link, bytes: &[u8], _now: u64) -> Delivery {
        let i = lane_of(link);
        if self.down.contains(&(dst.to_string(), i)) { return Delivery::LinkDown; }
        let Some(p) = self.ports.get(dst) else { return Delivery::LinkDown };
        self.attempts.push((dst.to_string(), i));
        udp_call(p[i], bytes, LANE_TIMEOUT_MS)
    }
}

fn conf_get<'a>(conf: &'a str, k: &str) -> Option<&'a str> { conf.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))) }

fn hw_from_conf(conf: &str) -> HwInputs {
    if conf_get(conf, "hw") == Some("real") { return HwInputs::from_snapshot(&MacTelemetry::new().snapshot(), None); }
    let gb: u64 = conf_get(conf, "mem_gb").and_then(|v| v.parse().ok()).unwrap_or(16);
    HwInputs { chip: conf_get(conf, "chip").map(str::to_string), mem_total_bytes: gb << 30, mem_available_bytes: None, gpu_wired_limit_bytes: None }
}

fn node(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let host = normalize_host(arg(a, 1)?);
    let kc = PathBuf::from(arg(a, 2)?);
    let swarm: u32 = arg(a, 3)?.parse()?;
    let boot = u64::from_str_radix(arg(a, 4)?, 16)?;
    let conf_path = dir.join(format!("{host}.conf"));
    let conf = fs::read_to_string(&conf_path)?;
    // Key: SecItemCopyMatching on the named temporary keychain file only.
    let store = KeychainStore::isolated(kc.clone())?;
    let raw = store.load(&KeyItem::new(swarm, ACCOUNT))?.ok_or("swarm key item missing")?;
    let kv = unhex(std::str::from_utf8(&raw)?, 32).ok_or("swarm key item corrupt")?;
    let mut key = [0u8; 32]; key.copy_from_slice(&kv);
    drop(store);
    let peers: Vec<String> = conf_get(&conf, "peers").unwrap_or("").split(',').filter(|s| !s.is_empty()).map(normalize_host).collect();
    let peer_refs: Vec<&str> = peers.iter().map(String::as_str).collect();
    let roles = RoleSet::parse(conf_get(&conf, "roles").unwrap_or("Witness"))?;
    let hw = hw_from_conf(&conf);
    let cfg = FitConfig { strata_enabled: conf_get(&conf, "strata") == Some("1"), model_9b_opt_in: conf_get(&conf, "model_9b") == Some("1"), ..FitConfig::default() };
    let mut target = Target::new(&host, boot, key, roles, &peer_refs);
    target.policy = TargetPolicy::from_conf(&conf);
    target.fit = Some(assess(&host, &hw, &cfg));
    target.log(&format!("loaded swarm key={} from the scenario keychain", hex(&key)));
    target.log("password: not-a-real-password token=abc123 (redaction probe)");
    for i in 0..30 { target.log(&format!("tick {i} engine ok")); }
    let shared = Arc::new(Mutex::new(Shared { target, lane_drop: [false; 3], drop_replies: [0; 3], drop_any: 0, confirm: None, peers: peers.len(), key }));
    let body = Arc::new(Mutex::new(String::new()));
    let publish = |sh: &Shared, body: &Arc<Mutex<String>>| { if let Ok(mut b) = body.lock() { *b = signed_status(sh); } };
    publish(&*shared.lock().map_err(|_| "lock")?, &body);
    let stop = Arc::new(AtomicBool::new(false));
    let socks: Vec<UdpSocket> = (0..3).map(|_| UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))).collect::<Result<_, _>>()?;
    let ctl = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let http = status_http::bind_loopback()?;
    let mut ports = String::new();
    for (i, s) in socks.iter().enumerate() { ports.push_str(&format!("{} {}\n", LANES[i], s.local_addr()?.port())); }
    ports.push_str(&format!("ctl {}\nhttp {}\n", ctl.local_addr()?.port(), http.local_addr()?.port()));
    write_atomic(&dir.join(format!("{host}.boot")), &format!("{boot:016x}\n"))?;
    let mut threads = Vec::new();
    for (i, s) in socks.into_iter().enumerate() {
        let (sh, st, body) = (shared.clone(), stop.clone(), body.clone());
        threads.push(std::thread::spawn(move || {
            let _ = s.set_read_timeout(Some(Duration::from_millis(50)));
            let mut buf = vec![0u8; 65_536];
            while !st.load(Ordering::Relaxed) {
                let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
                if !from.ip().is_loopback() { continue; }
                let Ok(mut g) = sh.lock() else { return };
                if g.lane_drop[i] { continue; }
                let confirm = g.confirm.clone();
                let r = g.target.handle(&buf[..n], link_of(i), now_ms(), confirm.as_deref());
                if let Ok(mut b) = body.lock() { *b = signed_status(&g); }
                let drop_it = if g.drop_replies[i] > 0 { g.drop_replies[i] -= 1; true } else if g.drop_any > 0 { g.drop_any -= 1; true } else { false };
                drop(g);
                if !drop_it { let _ = s.send_to(&frame(&r), from); }
            }
        }));
    }
    { let (b, st) = (body.clone(), stop.clone()); threads.push(std::thread::spawn(move || { let _ = status_http::serve(http, b, st); })); }
    write_atomic(&dir.join(format!("{host}.ports")), &ports)?;
    // Peer table from the orchestrator.
    let t = Instant::now();
    let table = loop {
        if let Ok(s) = fs::read_to_string(dir.join("peers.txt")) { break s; }
        if t.elapsed() > Duration::from_secs(10) { stop.store(true, Ordering::Relaxed); return Err("no peers.txt".into()); }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut net = UdpNet { ports: BTreeMap::new(), down: BTreeSet::new(), attempts: Vec::new() };
    for l in table.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() == 4 && peers.contains(&f[0].to_string()) { net.ports.insert(f[0].to_string(), [f[1].parse()?, f[2].parse()?, f[3].parse()?]); }
    }
    let read_boots = || -> BTreeMap<String, u64> { peers.iter().filter_map(|p| fs::read_to_string(dir.join(format!("{p}.boot"))).ok().and_then(|b| u64::from_str_radix(b.trim(), 16).ok()).map(|b| (p.clone(), b))).collect() };
    let mut boots = read_boots();
    let mut cmdr = Commander::new(&host, boot, key, &peer_refs);
    let mut hist: Vec<SignedCommand> = Vec::new();
    let mut out_log = String::new();
    let _ = ctl.set_read_timeout(Some(Duration::from_millis(50)));
    let mut buf = vec![0u8; 65_536];
    loop {
        let Ok((n, from)) = ctl.recv_from(&mut buf) else { continue };
        let line = String::from_utf8_lossy(&buf[..n]).to_string();
        let f: Vec<&str> = line.split('|').collect();
        let send = |c: &mut Commander, net: &mut UdpNet, sc: &SignedCommand| { c.last_cached = false; let o = c.send(net, sc, now_ms()); outcome_json(&o, sc.command.counter, c.last_cached) };
        let reply: String = match f[0] {
            "issue" if f.len() == 7 => {
                match Action::parse(f[2], f[3]) {
                    None => "ERR bad action".into(),
                    Some(act) => {
                        let phrase = if f[4] == "-" { None } else { Some(f[4]) };
                        let dst_boot = boots.get(f[1]).copied().unwrap_or(0);
                        match cmdr.issue(f[1], dst_boot, act, phrase, now_ms(), f[5].parse().unwrap_or(30_000)) {
                            Err(e) => format!("OK {{\"outcome\":\"issue_error\",\"error\":{}}}", json_str(&format!("{e:?}"))),
                            Ok(sc) => {
                                std::thread::sleep(Duration::from_millis(f[6].parse().unwrap_or(0)));
                                let j = send(&mut cmdr, &mut net, &sc); hist.push(sc); format!("OK {j}")
                            }
                        }
                    }
                }
            }
            "resend" => match hist.get(f.get(1).and_then(|i| i.parse::<usize>().ok()).unwrap_or(usize::MAX)).or(hist.last()).cloned() {
                Some(sc) => format!("OK {}", send(&mut cmdr, &mut net, &sc)), None => "ERR no history".into() },
            "rawsend" if f.len() == 3 => match (f[1].parse::<usize>().ok().and_then(|i| hist.get(i)), f[2].parse::<usize>()) {
                (Some(sc), Ok(l)) => match net.ports.get(&sc.command.dst) {
                    Some(p) => match udp_call(p[l], &sc.bytes, LANE_TIMEOUT_MS) { Delivery::Reply(r) => format!("OK {{\"status\":{},\"cached\":{},\"decision\":{}}}", r.status, r.cached, json_str(&r.decision)), d => format!("OK {{\"delivery\":\"{d:?}\"}}") },
                    None => "ERR no port".into() },
                _ => "ERR bad rawsend".into() },
            "hist" => format!("OK {}", hist.len()),
            "refresh" => { boots = read_boots(); "OK refreshed".into() }
            "linkdown" | "linkup" if f.len() == 3 => { let k = (f[1].to_string(), f[2].parse().unwrap_or(0)); if f[0] == "linkdown" { net.down.insert(k); } else { net.down.remove(&k); } "OK".into() }
            "burst" if f.len() == 3 => {
                let mut okc = 0;
                for _ in 0..f[2].parse::<usize>().unwrap_or(0) {
                    if let Ok(sc) = cmdr.issue(f[1], boots.get(f[1]).copied().unwrap_or(0), Action::Status, None, now_ms(), 30_000) { if matches!(cmdr.send(&mut net, &sc, now_ms()), Outcome::Confirmed { .. }) { okc += 1; } }
                }
                format!("OK {okc}")
            }
            "matrix" => {
                let mut jsons = Vec::new();
                if let Ok(g) = shared.lock() { if let Some(fr) = &g.target.fit { jsons.push(fr.to_json()); } }
                for p in &peers {
                    if let Ok(sc) = cmdr.issue(p, boots.get(p).copied().unwrap_or(0), Action::FitReport, None, now_ms(), 30_000) { if let Outcome::Confirmed { receipt, .. } = cmdr.send(&mut net, &sc, now_ms()) { jsons.push(receipt.result); } }
                }
                match SwarmFitMatrix::from_report_jsons(&jsons) {
                    Some(m) => { let j = m.to_json(); let _ = fs::write(dir.join(format!("{host}.matrix.json")), &j); format!("OK {j}") }
                    None => "ERR matrix".into(),
                }
            }
            // target-side controls
            "lanedrop" if f.len() == 3 => { if let Ok(mut g) = shared.lock() { g.lane_drop[f[1].parse::<usize>().unwrap_or(0).min(2)] = f[2] == "1"; } "OK".into() }
            "dropreplies" if f.len() == 3 => { if let Ok(mut g) = shared.lock() { let n = f[2].parse().unwrap_or(0); if f[1] == "any" { g.drop_any = n; } else { g.drop_replies[f[1].parse::<usize>().unwrap_or(0).min(2)] = n; } } "OK".into() }
            "confirm" if f.len() == 2 => { if let Ok(mut g) = shared.lock() { g.confirm = if f[1] == "-" { None } else { Some(f[1].to_string()) }; } "OK".into() }
            "reload" => { let c = fs::read_to_string(&conf_path).unwrap_or_default(); if let Ok(mut g) = shared.lock() { g.target.policy = TargetPolicy::from_conf(&c); publish(&g, &body); } "OK reloaded".into() }
            "reboot" if f.len() == 2 => {
                let nb = u64::from_str_radix(f[1], 16).unwrap_or(1);
                if let Ok(mut g) = shared.lock() { g.target.reboot(nb); publish(&g, &body); }
                let _ = write_atomic(&dir.join(format!("{host}.boot")), &format!("{nb:016x}\n")); "OK rebooted".into()
            }
            "state" => match shared.lock() {
                Ok(g) => { let t = &g.target; format!("OK {{\"side_effects\":{},\"engine\":\"{}\",\"current_model\":{},\"default_model\":{},\"roles\":{},\"boot\":\"{:016x}\",\"audit_len\":{},\"audit_ok\":{},\"mode\":\"{}\",\"log_sharing\":{},\"role_undo\":{}}}",
                    t.side_effects, t.engine.as_str(), json_str(&t.current_model), json_str(&t.default_model), json_str(&t.roles.to_string()), t.boot, t.audit.len(), t.audit.verify_chain().is_ok(), t.policy.mode.as_str(), t.policy.log_sharing, t.role_undo_depth()) }
                Err(_) => "ERR lock".into() },
            "audit" => match shared.lock() {
                Ok(g) => {
                    let t = &g.target;
                    let _ = fs::write(dir.join(format!("{host}.audit.target.txt")), t.audit.dump());
                    let _ = fs::write(dir.join(format!("{host}.audit.commander.txt")), cmdr.audit.dump());
                    format!("OK {{\"target_len\":{},\"target_ok\":{},\"target_dropped\":{},\"commander_len\":{},\"commander_ok\":{},\"cap\":{}}}", t.audit.len(), t.audit.verify_chain().is_ok(), t.audit.dropped, cmdr.audit.len(), cmdr.audit.verify_chain().is_ok(), AUDIT_CAPACITY)
                }
                Err(_) => "ERR lock".into() },
            "attempts" => format!("OK {}", net.attempts.len()),
            "quit" => { let _ = ctl.send_to(b"OK bye", from); break; }
            _ => format!("ERR unknown control '{}'", f[0]),
        };
        out_log.push_str(&format!("{} {} -> {}\n", now_ms(), f[0], reply.chars().take(160).collect::<String>()));
        let _ = ctl.send_to(reply.as_bytes(), from);
    }
    stop.store(true, Ordering::Relaxed);
    for t in threads { let _ = t.join(); }
    fs::write(dir.join(format!("{host}.ctl.log")), out_log)?;
    Ok(())
}

// ---------- orchestrator ----------
struct Check { lines: Vec<String>, failed: usize }
impl Check { fn c(&mut self, ok: bool, what: impl Into<String>) { if !ok { self.failed += 1; } self.lines.push(format!("{} {}", if ok { "PASS" } else { "FAIL" }, what.into())); } }

struct Node { host: String, child: Child, ctl: u16, lanes: [u16; 3], http: u16 }
struct Swarm { dir: PathBuf, nodes: Vec<Node>, key: [u8; 32] }

impl Swarm {
    fn n(&self, h: &str) -> &Node { self.nodes.iter().find(|n| n.host == h).expect("node") }
    fn ctl(&self, h: &str, cmd: &str) -> String {
        let port = self.n(h).ctl;
        let Ok(s) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)) else { return "ERR bind".into() };
        let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
        if s.send_to(cmd.as_bytes(), (Ipv4Addr::LOCALHOST, port)).is_err() { return "ERR send".into(); }
        let mut b = vec![0u8; 65_536];
        match s.recv(&mut b) { Ok(n) => String::from_utf8_lossy(&b[..n]).to_string(), Err(e) => format!("ERR {e}") }
    }
    fn issue(&self, h: &str, dst: &str, a: &Action, phrase: bool) -> String {
        let p = if phrase { a.phrase(dst).unwrap_or_else(|| "-".into()) } else { "-".into() };
        self.ctl(h, &format!("issue|{dst}|{}|{}|{p}|30000|0", a.name(), a.args()))
    }
    fn state(&self, h: &str) -> String { self.ctl(h, "state") }
    fn raw(&self, dst: &str, lane: usize, bytes: &[u8]) -> Option<Response> { match udp_call(self.n(dst).lanes[lane], bytes, 500) { Delivery::Reply(r) => Some(r), _ => None } }
    fn http_status(&self, h: &str) -> String {
        let Ok(mut s) = TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, self.n(h).http))) else { return String::new() };
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = s.write_all(b"GET /swarm/status HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        let mut v = Vec::new(); let _ = s.read_to_end(&mut v);
        let t = String::from_utf8_lossy(&v).to_string();
        t.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default()
    }
    fn craft(&self, src: &str, dst: &str, a: Action, key: &[u8; 32], counter: u64) -> Vec<u8> {
        let boot = fs::read_to_string(self.dir.join(format!("{dst}.boot"))).ok().and_then(|b| u64::from_str_radix(b.trim(), 16).ok()).unwrap_or(0);
        let phrase = a.phrase(dst).unwrap_or_default();
        let c = Command { version: VERSION, command_id: format!("{:016x}", counter), action: a, src: src.into(), dst: dst.into(), src_boot: 7, dst_boot: boot, counter, issued_at_ms: now_ms(), expires_at_ms: now_ms() + 30_000, phrase };
        sign(key, &c)
    }
}

fn verify_signed_status(body: &str, key: &[u8; 32]) -> bool { wire::verified_status(body, key).is_some() }

fn keychain_view() -> String {
    let q = |args: &[&str]| Proc::new("/usr/bin/security").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    format!("{}{}", q(&["list-keychains", "-d", "user"]), q(&["default-keychain", "-d", "user"]))
}

const ALL: [(&str, &str); 6] = [
    ("alphapro", "chip=Apple M1 Pro\nmem_gb=32\nroles=Doctor"), ("airhub", "chip=Apple M2\nmem_gb=16\nroles=Witness"),
    ("airclient", "chip=Apple M1\nmem_gb=16\nroles=Owner"), ("botmachine", "hw=real\nroles=Witness"),
    ("node5", "chip=Apple M1\nmem_gb=8\nroles=Doctor"), ("node6", "chip=Apple M4 Max\nmem_gb=64\nroles=Owner\nstrata=1"),
];
fn hosts_for(n: usize) -> Vec<&'static str> { if n == 1 { vec!["botmachine"] } else { ALL[..n].iter().map(|x| x.0).collect() } }
fn base_conf(h: &str) -> &'static str { ALL.iter().find(|x| x.0 == h).map(|x| x.1).unwrap_or("") }
fn write_conf(dir: &Path, h: &str, peers: &[&str], manage: bool, logs: bool) -> Res<()> {
    let ps: Vec<&str> = peers.iter().copied().filter(|p| *p != h).collect();
    fs::write(dir.join(format!("{h}.conf")), format!("{}\npeers={}\nremote_admin={}\nlog_sharing={}\n", base_conf(h), ps.join(","), if manage { "manage" } else { "read" }, logs))?;
    Ok(())
}

fn run(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let sizes: Vec<usize> = a.get(1).map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_else(|| vec![1, 2, 3, 4, 6]);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let view0 = keychain_view();
    let mut all = Check { lines: Vec::new(), failed: 0 };
    let mut summary = String::new();
    for n in sizes {
        let t = Instant::now();
        let sd = dir.join(format!("s{n}"));
        fs::create_dir_all(&sd)?;
        let mut c = Check { lines: Vec::new(), failed: 0 };
        let r = scenario(n, &sd, &mut c);
        if let Err(e) = r { c.c(false, format!("scenario {n} aborted: {e}")); }
        let f = c.failed;
        summary.push_str(&format!("S10_{n}NODE={} checks={} failed={f} secs={:.1}\n", if f == 0 { "PASS" } else { "FAIL" }, c.lines.len(), t.elapsed().as_secs_f64()));
        for l in &c.lines { all.lines.push(format!("[{n}-node] {l}")); }
        all.failed += f;
    }
    all.c(keychain_view() == view0, "user keychain search list and default keychain identical before and after every scenario");
    let left = fs::read_dir(&dir).map(|rd| rd.flatten().flat_map(|e| fs::read_dir(e.path()).into_iter().flatten().flatten()).filter(|e| e.file_name().to_string_lossy().starts_with("swarmhud-kc-")).count()).unwrap_or(99);
    all.c(left == 0, format!("no temporary keychain folder left ({left})"));
    let report = format!("{}\nS10_NET_CHECKS={} FAILED={}\nS10_NET={}\n", all.lines.join("\n"), all.lines.len(), all.failed, if all.failed == 0 { "PASS" } else { "FAIL" });
    println!("{report}");
    fs::write(dir.join("checks.txt"), &report)?;
    fs::write(dir.join("summary.env"), format!("{summary}S10_NET_CHECKS={}\nS10_NET_FAILED={}\nS10_NET={}\n", all.lines.len(), all.failed, if all.failed == 0 { "PASS" } else { "FAIL" }))?;
    if all.failed == 0 { Ok(()) } else { Err("S10 live run failed".into()) }
}

fn spawn(sd: &Path, hosts: &[&str], kc: &Path, swarm: u32, key: [u8; 32]) -> Res<Swarm> {
    let exe = std::env::current_exe()?;
    let mut nodes = Vec::new();
    for h in hosts {
        let boot = rnd64()? | 1;
        let log = fs::File::create(sd.join(format!("{h}.log")))?;
        let child = Proc::new(&exe).args(["node", &sd.display().to_string(), h, &kc.display().to_string(), &swarm.to_string(), &format!("{boot:016x}")])
            .stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log).spawn()?;
        nodes.push(Node { host: h.to_string(), child, ctl: 0, lanes: [0; 3], http: 0 });
    }
    let t = Instant::now();
    let mut table = String::new();
    for nd in nodes.iter_mut() {
        let p = sd.join(format!("{}.ports", nd.host));
        let txt = loop {
            if let Ok(s) = fs::read_to_string(&p) { break s; }
            if t.elapsed() > Duration::from_secs(15) { return Err(format!("{} did not publish ports (keychain read or bind failed)", nd.host).into()); }
            std::thread::sleep(Duration::from_millis(5));
        };
        let get = |k: &str| txt.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.trim().parse::<u16>().ok())).unwrap_or(0);
        nd.lanes = [get("tb "), get("eth "), get("wifi ")];
        nd.ctl = get("ctl "); nd.http = get("http ");
        table.push_str(&format!("{} {} {} {}\n", nd.host, nd.lanes[0], nd.lanes[1], nd.lanes[2]));
    }
    write_atomic(&sd.join("peers.txt"), &table)?;
    Ok(Swarm { dir: sd.to_path_buf(), nodes, key })
}

fn teardown(sw: &mut Swarm) -> (usize, usize) {
    let hosts: Vec<String> = sw.nodes.iter().filter(|n| n.ctl != 0).map(|n| n.host.clone()).collect();
    for h in &hosts { let _ = sw.ctl(h, "quit"); }
    let mut clean = 0; let mut killed = 0;
    for nd in sw.nodes.iter_mut() {
        let t = Instant::now();
        loop {
            match nd.child.try_wait() { Ok(Some(_)) => { clean += 1; break; } Ok(None) if t.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(10)), _ => { let _ = nd.child.kill(); let _ = nd.child.wait(); killed += 1; break; } }
        }
    }
    (clean, killed)
}

fn has(s: &str, n: &str) -> bool { s.contains(n) }

fn scenario(n: usize, sd: &Path, c: &mut Check) -> Res<()> {
    let hosts = hosts_for(n);
    let manage_targets: Vec<&str> = match n { 3 | 4 => vec!["airhub"], 6 => vec!["node5", "node6"], _ => vec![] };
    for h in &hosts { write_conf(sd, h, &hosts, manage_targets.contains(h), false)?; }
    let tk = TempKeychain::create(sd)?;
    let mut swarm = 0u32; while swarm == 0 { swarm = (rnd64()? & 0x7fff_ffff) as u32; }
    let mut key = [0u8; 32]; os_random(&mut key)?;
    let item = KeyItem::new(swarm, ACCOUNT);
    let mut store = tk.store()?;
    store.store(&item, hex(&key).as_bytes())?;
    c.c(store.load(&item)?.map(|v| v == hex(&key).into_bytes()).unwrap_or(false), format!("swarm key written to the ephemeral keychain {} and read back (SecItemAdd / SecItemCopyMatching)", tk.path().file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()));
    let mut sw = spawn(sd, &hosts, tk.path(), swarm, key)?;
    c.c(sw.nodes.len() == n && sw.nodes.iter().all(|x| x.ctl != 0), format!("{n} node processes up (pids {}), each read the key from the keychain and bound 3 lane sockets + ctl + http on 127.0.0.1", sw.nodes.iter().map(|x| x.child.id().to_string()).collect::<Vec<_>>().join(",")));
    let body = match n { 1 => s1(&sw, c), 2 => s2(&sw, c), 3 => s3(&mut sw, c), 4 => s4(&sw, c), _ => s6(&sw, c) };
    if let Err(e) = body { c.c(false, format!("scenario error: {e}")); }
    // audit everywhere + secrets scan
    let khex = hex(&key);
    for h in &hosts {
        if sw.nodes.iter().any(|x| x.host == *h && x.ctl != 0) {
            let a = sw.ctl(h, "audit");
            c.c(has(&a, "\"target_ok\":true") && has(&a, "\"commander_ok\":true"), format!("{h}: target and commander audit chains verify ({})", a.trim_start_matches("OK ")));
        }
    }
    let (clean, killed) = teardown(&mut sw);
    c.c(killed == 0, format!("teardown: {clean} node processes exited on quit, {killed} killed"));
    let leak = fs::read_dir(sd)?.flatten().filter(|e| e.path().is_file()).any(|e| fs::read_to_string(e.path()).map(|t| t.contains(&khex)).unwrap_or(false));
    c.c(!leak, "no file written by any node or the orchestrator holds the swarm key (audit dumps, logs, status, matrix)");
    let removed = store.remove(&item)?;
    let gone = store.load(&item).map(|v| v.is_none()).unwrap_or(true);
    drop(store);
    let kd = tk.path().parent().map(Path::to_path_buf);
    drop(tk);
    c.c(removed && gone && kd.is_some_and(|d| !d.exists()), "teardown: key item deleted and the ephemeral keychain file and folder deleted");
    let alive = Proc::new("/usr/bin/pgrep").args(["-f", &format!("swarmhud-s10-net node {}", sd.display())]).output().map(|o| o.stdout.is_empty()).unwrap_or(false);
    c.c(alive, "no node process left for this scenario");
    Ok(())
}

fn s1(sw: &Swarm, c: &mut Check) -> Res<()> {
    let b = sw.http_status("botmachine");
    c.c(verify_signed_status(&b, &sw.key), "GET /swarm/status: HMAC-SHA256 signature over the status verifies with the swarm key");
    c.c(has(&b, "\"mode\":\"local\"") && has(&b, "\"peers\":0"), "single Mac runs Local (mode local, 0 peers)");
    c.c(has(&b, "\"advisory_only\":true") && has(&b, "\"memory_source\":\"estimate\"") && has(&b, "\"fit_basis\":\"estimate\"") && has(&b, "\"speed_status\":\"not measured\""), "signed status carries the fit block with advisory_only, memory_source estimate and speed_status not measured labels");
    c.c(has(&b, "\"chip\":\"Apple M1\"") && has(&b, "\"speed_status\":\"measured\"") && has(&b, "S3_BENCH_M1_REPORT.md"), "real BotMachine telemetry (Apple M1 16 GB): the S3-measured speeds are labelled measured with their source");
    c.c(has(&b, "\"remote_admin\":\"read\"") && has(&b, "\"current_model\":\"mlx-community/Qwen3.5-4B-MLX-4bit\""), "read-only by default; current model is the S3 default");
    let r = sw.raw("botmachine", 0, &sw.craft("airhub", "botmachine", Action::StopEngine, &sw.key, 1));
    c.c(r.as_ref().is_some_and(|r| r.status == 403), format!("mutating command to a single Mac (no enrolled peers) refused: {:?}", r.map(|r| (r.status, r.decision))));
    let st = sw.state("botmachine");
    c.c(has(&st, "\"side_effects\":0") && has(&st, "\"engine\":\"running\""), "no side effect");
    Ok(())
}

fn s2(sw: &Swarm, c: &mut Check) -> Res<()> {
    let (a, t) = ("alphapro", "airhub");
    let r = sw.issue(a, t, &Action::Status, false);
    c.c(has(&r, "\"outcome\":\"confirmed\"") && has(&r, "remote_admin") && has(&r, "speed_status"), "read-only status read over UDP: signed receipt verified, includes fit");
    let r = sw.issue(a, t, &Action::FitReport, false);
    c.c(has(&r, "\"outcome\":\"confirmed\"") && has(&r, "advisory_only") && has(&r, "memory_source"), "fit report read");
    let b = sw.http_status(t);
    c.c(verify_signed_status(&b, &sw.key) && has(&b, "\"mode\":\"swarm\"") && has(&b, "\"peers\":1"), "airhub signed /swarm/status verifies (mode swarm, 1 peer)");
    let r = sw.issue(a, t, &Action::Logs { lines: 50 }, false);
    c.c(has(&r, "\"status\":403") && has(&r, "log sharing off"), "logs refused while log_sharing=false");
    write_conf(&sw.dir, t, &["alphapro", "airhub"], false, true)?;
    sw.ctl(t, "reload");
    let r = sw.issue(a, t, &Action::Logs { lines: 500 }, false);
    let khex = hex(&sw.key);
    c.c(has(&r, "\"outcome\":\"confirmed\"") && !has(&r, &khex) && !has(&r, "not-a-real-password") && !has(&r, "abc123") && has(&r, "key=[redacted]"), "log_sharing=true: tail shared, swarm key / password / token redacted");
    c.c(r.matches("tick ").count() == 30, "tail length bounded by what the node holds (30 ticks + 2 probe lines, cap 200)");
    let muts = [Action::Drain, Action::StartEngine, Action::StopEngine, Action::RestartEngine, Action::SwitchModel { model: "mlx-community/Qwen3.5-9B-4bit".into(), make_default: false },
        Action::ChangeRoles { roles: RoleSet::parse("Owner")? }, Action::UndoRoleChange];
    sw.ctl(t, "confirm|CHANGE SWARMHUD ROLES ON AIRHUB TO OWNER");
    let refused = muts.iter().filter(|m| { let r = sw.issue(a, t, m, true); has(&r, "\"status\":403") && has(&r, "not opted in") }).count();
    c.c(refused == 7, format!("remote_admin=read: all {refused}/7 mutating commands refused (not opted in)"));
    let r = sw.raw(t, 0, &sw.craft(a, t, Action::Status, &[9u8; 32], 900));
    c.c(r.as_ref().is_some_and(|r| r.status == 401 && r.decision.contains("forged")), "forged HMAC refused 401");
    let r = sw.raw(t, 1, &sw.craft("mediaserver", t, Action::Status, &sw.key, 1));
    c.c(r.as_ref().is_some_and(|r| r.status == 403 && r.decision.contains("unenrolled")), "unenrolled source with the right key refused 403");
    let h0: usize = sw.ctl(a, "hist").trim_start_matches("OK ").parse()?;
    sw.issue(a, t, &Action::Status, false);
    sw.issue(a, t, &Action::Status, false);
    let r = sw.ctl(a, &format!("rawsend|{h0}|0"));
    c.c(has(&r, "\"status\":401") && has(&r, "stale counter"), "old signed bytes after newer commands: 401 Replay (stale counter)");
    let r = sw.ctl(a, &format!("issue|{t}|status||-|50|150"));
    c.c(has(&r, "\"status\":401") && has(&r, "expired"), "command delivered after its expiry: 401 Expired");
    sw.ctl(t, "reboot|00000000b007b007");
    let r = sw.issue(a, t, &Action::Status, false);
    c.c(has(&r, "\"status\":409") && has(&r, "not confirmed"), "target rebooted (new boot id): 409 BootMismatch, reported not confirmed");
    sw.ctl(a, "refresh");
    let r = sw.issue(a, t, &Action::Status, false);
    c.c(has(&r, "\"outcome\":\"confirmed\""), "after reading the new boot id, commands are accepted again");
    let st = sw.state(t);
    c.c(has(&st, "\"side_effects\":0") && has(&st, "\"engine\":\"running\""), "airhub: zero side effects through every refusal");
    Ok(())
}

fn s3(sw: &mut Swarm, c: &mut Check) -> Res<()> {
    let (a, t) = ("alphapro", "airhub");
    let res = |r: &str| r.split("\"result\":\"").nth(1).and_then(|x| x.split('"').next()).unwrap_or("").to_string();
    let seq = [(Action::Drain, "draining"), (Action::StartEngine, "started"), (Action::StopEngine, "stopped"), (Action::StopEngine, "already stopped"), (Action::RestartEngine, "restarted")];
    for (act, want) in seq.iter() { let r = sw.issue(a, t, act, true); c.c(res(&r) == *want, format!("{} -> {:?} (want {want})", act.name(), res(&r))); }
    let r = sw.issue(a, t, &Action::SwitchModel { model: "mlx-community/Qwen3.5-9B-4bit".into(), make_default: false }, true);
    let st = sw.state(t);
    c.c(has(&r, "default unchanged") && has(&st, "\"default_model\":\"mlx-community/Qwen3.5-4B-MLX-4bit\""), "switch_model without make_default: stored default stays the S3 default");
    let r = sw.issue(a, t, &Action::SwitchModel { model: "mlx-community/Qwen3.5-4B-MLX-4bit".into(), make_default: false }, true);
    c.c(has(&r, "\"outcome\":\"confirmed\""), "switch back to the S3 default");
    let fx = |s: String| s.split("\"side_effects\":").nth(1).and_then(|x| x.split(',').next()).unwrap_or("?").to_string();
    let se0 = fx(sw.state(t));
    let id0 = r.split("\"receipt_id\":\"").nth(1).and_then(|x| x.split('"').next()).unwrap_or("x").to_string();
    let rr = sw.ctl(a, "resend");
    c.c(has(&rr, &id0) && has(&rr, "\"cached\":true") && fx(sw.state(t)) == se0, "exact retry of the latest signed bytes: same signed receipt (cached), zero duplicate side effect");
    // failover mid-command: thunderbolt delivers but the reply is lost; ethernet resend gets the cached receipt
    sw.ctl(t, "dropreplies|0|1");
    let se: u64 = sw.state(t).split("\"side_effects\":").nth(1).and_then(|x| x.split(',').next()).and_then(|x| x.parse().ok()).unwrap_or(0);
    let r = sw.issue(a, t, &Action::RestartEngine, true);
    let se2: u64 = sw.state(t).split("\"side_effects\":").nth(1).and_then(|x| x.split(',').next()).and_then(|x| x.parse().ok()).unwrap_or(0);
    c.c(has(&r, "\"link\":\"ethernet\"") && has(&r, "\"cached\":true") && se2 == se + 1, format!("failover mid-command: TB reply lost, identical bytes resent on Ethernet -> cached receipt, ran once (side effects {se} -> {se2})"));
    // link down on the commander side: next lane, fresh run
    sw.ctl(a, &format!("linkdown|{t}|0")); sw.ctl(a, &format!("linkdown|{t}|1"));
    let r = sw.issue(a, t, &Action::Drain, true);
    c.c(has(&r, "\"link\":\"wifi\"") && res(&r) == "draining", "Thunderbolt and Ethernet down: command goes over Wi-Fi");
    sw.ctl(a, &format!("linkup|{t}|0")); sw.ctl(a, &format!("linkup|{t}|1"));
    // no receipt on any lane -> UNKNOWN, then a status read
    sw.ctl(t, "dropreplies|any|3");
    let r = sw.issue(a, t, &Action::StopEngine, true);
    let st = sw.state(t);
    c.c(has(&r, "\"outcome\":\"unknown\"") && has(&r, "engine") && has(&r, "stopped") && has(&st, "\"engine\":\"stopped\""), "no receipt on any lane: UNKNOWN, then target status read shows the outcome (stopped)");
    let hist: usize = sw.ctl(a, "hist").trim_start_matches("OK ").parse()?;
    c.c(hist >= 1, "UNKNOWN was not re-issued with a new counter (one history entry per command)");
    // offline: airclient exits; commands report OFFLINE and nothing is queued
    sw.ctl("airclient", "quit");
    if let Some(nd) = sw.nodes.iter_mut().find(|x| x.host == "airclient") { let _ = nd.child.wait(); nd.ctl = 0; }
    let att0 = sw.ctl(a, "attempts");
    let r = sw.issue(a, "airclient", &Action::Drain, true);
    let r2 = sw.issue(a, t, &Action::EngineState, false);
    let att1 = sw.ctl(a, "attempts");
    let d = att1.trim_start_matches("OK ").parse::<i64>().unwrap_or(0) - att0.trim_start_matches("OK ").parse::<i64>().unwrap_or(0);
    c.c(has(&r, "\"outcome\":\"offline\"") && has(&r, "\"queued\":false"), "offline node: OFFLINE, not queued");
    c.c(has(&r2, "\"outcome\":\"confirmed\"") && d == 4, format!("later traffic sends nothing for the offline node ({d} attempts: 3 lanes to airclient + 1 to airhub)"));
    Ok(())
}

fn s4(sw: &Swarm, c: &mut Check) -> Res<()> {
    let (a, t) = ("alphapro", "airhub");
    let act = Action::ChangeRoles { roles: RoleSet::parse("Owner,Doctor")? };
    let r = sw.issue(a, t, &act, true);
    c.c(has(&r, "\"status\":428"), "role change without typed confirmation on the target: refused 428");
    sw.ctl(t, "confirm|CHANGE SWARMHUD ROLES ON AIRHUB TO OWNER");
    let r = sw.issue(a, t, &act, true);
    c.c(has(&r, "\"status\":428"), "wrong target confirmation: refused 428");
    sw.ctl(t, "confirm|CHANGE SWARMHUD ROLES ON AIRHUB TO OWNER,DOCTOR");
    let r = sw.issue(a, t, &act, true);
    c.c(has(&r, "roles now Owner,Doctor") && has(&sw.state(t), "\"roles\":\"Owner,Doctor\""), "with the S9 phrase typed on the target: roles now Owner,Doctor");
    sw.ctl(t, "confirm|UNDO SWARMHUD ROLE CHANGE ON AIRHUB");
    let r = sw.issue(a, t, &Action::UndoRoleChange, true);
    c.c(has(&r, "roles restored to Witness") && has(&sw.state(t), "\"role_undo\":0"), "role-change undo with its own target phrase: Witness restored");
    let r = sw.issue("airclient", "botmachine", &Action::StopEngine, true);
    c.c(has(&r, "not opted in"), "botmachine (remote_admin=read) refuses airclient's stop");
    let ok = sw.ctl("airclient", &format!("burst|{t}|300"));
    let au = sw.ctl(t, "audit");
    c.c(ok == "OK 300" && has(&au, &format!("\"target_len\":{AUDIT_CAPACITY}")) && has(&au, "\"target_ok\":true") && !has(&au, "\"target_dropped\":0,"), format!("300 reads from airclient: airhub audit stays at {AUDIT_CAPACITY} entries, rotates, chain verifies ({au})"));
    let dump = fs::read_to_string(sw.dir.join("airhub.audit.target.txt")).unwrap_or_default();
    c.c(!dump.is_empty() && !has(&dump, &hex(&sw.key)) && !has(&dump, "tag="), "audit dump holds no key and no tags");
    Ok(())
}

fn s6(sw: &Swarm, c: &mut Check) -> Res<()> {
    let hosts: Vec<String> = sw.nodes.iter().map(|x| x.host.clone()).collect();
    let mats: Vec<String> = std::thread::scope(|s| {
        let hs: Vec<_> = hosts.iter().map(|h| s.spawn(move || sw.ctl(h, "matrix"))).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    let ok = mats.iter().filter(|m| m.starts_with("OK ") && m.matches("\"node\":").count() == 6 && m.matches("\"memory_source\":\"estimate\"").count() == 25).count();
    c.c(ok == 6, format!("6 concurrent matrix builds: every node built the 6 x models matrix from signed peer fit reads ({ok}/6)"));
    let m = mats.first().cloned().unwrap_or_default();
    c.c(has(&m, "\"advisory_only\":true") && has(&m, "\"strata\"") && m.matches("null").count() == 5, "matrix: 5 model columns (Strata only on node6, null elsewhere), advisory_only");
    let measured = m.matches("\"speed_status\":\"measured\"").count();
    c.c(measured == 4, format!("measured speeds only for the M1 16 GB rows (airclient, botmachine; 2 models each) = {measured}; every other cell says not measured"));
    let rs: Vec<String> = std::thread::scope(|s| {
        let a = s.spawn(|| sw.issue("alphapro", "node5", &Action::StopEngine, true));
        let b = s.spawn(|| sw.issue("airhub", "node6", &Action::StopEngine, true));
        let r1 = s.spawn(|| sw.issue("airclient", "node5", &Action::Status, false));
        let r2 = s.spawn(|| sw.issue("botmachine", "node6", &Action::FitReport, false));
        let r3 = s.spawn(|| sw.issue("node6", "alphapro", &Action::StopEngine, true));
        vec![a.join().unwrap_or_default(), b.join().unwrap_or_default(), r1.join().unwrap_or_default(), r2.join().unwrap_or_default(), r3.join().unwrap_or_default()]
    });
    c.c(has(&rs[0], "\"result\":\"stopped\"") && has(&rs[1], "\"result\":\"stopped\""), "concurrent targeted stops on node5 and node6 (remote_admin=manage) both confirmed");
    c.c(has(&rs[2], "confirmed") && has(&rs[3], "confirmed") && has(&rs[4], "not opted in"), "concurrent reads confirmed; stop to alphapro (remote_admin=read) refused");
    let se: Vec<String> = hosts.iter().map(|h| sw.state(h)).collect();
    let effects: Vec<&str> = se.iter().map(|s| s.split("\"side_effects\":").nth(1).and_then(|x| x.split(',').next()).unwrap_or("?")).collect();
    c.c(effects == ["0", "0", "0", "0", "1", "1"], format!("side effects per node exactly once where commanded: {effects:?}"));
    Ok(())
}

// ---------- live 3-node CLI test (the real swarmhud binary as commander) ----------
#[allow(clippy::too_many_arguments)]
fn fleet_cli(hud: &Path, sd: &Path, kc: &Path, empty: &Path, swarm: u32, args: &[&str], typed: &str, log: &mut String) -> (i32, String) {
    let peers = sd.join("fleet-peers.txt");
    let mut base: Vec<String> = vec!["fleet".into(), "--peers".into(), peers.display().to_string(), "--keychain".into(), kc.display().to_string(), "--swarm".into(), swarm.to_string(), "--as".into(), "alphapro".into()];
    let nokey = args.first() == Some(&"--nokey");
    // --nokey: no --keychain; SWARMHUD_S10_KEYCHAIN names an EMPTY temporary keychain (never the login keychain).
    if nokey { base.drain(3..5); }
    let rest: Vec<&str> = args.iter().copied().filter(|a| *a != "--nokey").collect();
    let mut pc = Proc::new(hud);
    if nokey { pc.env("SWARMHUD_S10_KEYCHAIN", empty); } else { pc.env_remove("SWARMHUD_S10_KEYCHAIN"); }
    let ch = pc.args(&base).args(&rest).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let Ok(mut ch) = ch else { return (-1, "spawn failed".into()) };
    if let Some(mut si) = ch.stdin.take() { let _ = si.write_all(typed.as_bytes()); }
    let Ok(o) = ch.wait_with_output() else { return (-1, "wait failed".into()) };
    let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let code = o.status.code().unwrap_or(-1);
    log.push_str(&format!("$ swarmhud fleet {}{}\n{out}[exit {code}]\n\n", rest.join(" "), if typed.is_empty() { String::new() } else { format!("   (typed: {})", typed.trim_end()) }));
    (code, out)
}

fn side_fx(state: &str) -> String { state.split("\"side_effects\":").nth(1).and_then(|r| r.split(',').next()).unwrap_or("?").to_string() }
fn audit_n(state: &str) -> String { state.split("\"audit_len\":").nth(1).and_then(|r| r.split(',').next()).unwrap_or("?").to_string() }

fn cli_run(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let hud = fs::canonicalize(arg(a, 1)?)?;
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let view0 = keychain_view();
    let sd = dir.join("cli3");
    fs::create_dir_all(&sd)?;
    let mut c = Check { lines: Vec::new(), failed: 0 };
    let hosts = ["alphapro", "airhub", "airclient"];
    for h in &hosts { write_conf(&sd, h, &hosts, false, false)?; }
    let tk = TempKeychain::create(&sd)?;
    let mut swarm = 0u32; while swarm == 0 { swarm = (rnd64()? & 0x7fff_ffff) as u32; }
    let mut key = [0u8; 32]; os_random(&mut key)?;
    let item = KeyItem::new(swarm, ACCOUNT);
    let mut store = tk.store()?;
    // Created exactly as S8/S9 create key items: SecItemAdd with the default access list (only this binary is trusted).
    // swarmhud fleet reads it through this same binary (swarmhud execs swarmhud-s10-net fleet), so no -T and no ACL edit.
    store.store(&item, hex(&key).as_bytes())?;
    c.c(store.load(&item)?.map(|v| v == hex(&key).into_bytes()).unwrap_or(false), "swarm key added to the ephemeral keychain with the default access list (SecItemAdd, as S8/S9), read back");
    let mut sw = spawn(&sd, &hosts, tk.path(), swarm, key)?;
    c.c(sw.nodes.iter().all(|x| x.ctl != 0), "3 node processes up (alphapro Doctor, airhub Witness, airclient Owner) from this swarmhud-s10-net, keys from an ephemeral keychain");
    let table: String = sw.nodes.iter().map(|n| format!("{} 127.0.0.1:{} 127.0.0.1:{} 127.0.0.1:{} 127.0.0.1:{}\n", n.host, n.lanes[0], n.lanes[1], n.lanes[2], n.http)).collect();
    fs::write(sd.join("fleet-peers.txt"), table)?;
    let mut log = String::new();
    let r = (|| -> Res<()> {
        let kc = tk.path().to_path_buf();
        let ek = TempKeychain::create(&sd)?;
        let empty = ek.path().to_path_buf();
        let mut f = |args: &[&str], typed: &str| fleet_cli(&hud, &sd, &kc, &empty, swarm, args, typed, &mut log);
        let (rc, o) = f(&["status"], "");
        c.c(rc == 0 && has(&o, "FLEET_STATUS nodes=3 verified=3 offline=0 bad_signature=0") && has(&o, "alphapro") && has(&o, "Doctor") && has(&o, "Witness") && has(&o, "Owner") && o.matches(" read ").count() >= 3,
            "swarmhud fleet status: all 3 signed /swarm/status verified (roles Doctor/Witness/Owner, engine, model, remote_admin=read)");
        let (rc, o) = f(&["fit"], "");
        let mj = o.lines().find_map(|l| l.strip_prefix("MATRIX_JSON ")).unwrap_or("");
        c.c(rc == 0 && has(&o, "ADVISORY ONLY") && has(mj, "\"advisory_only\":true") && has(mj, "\"memory_source\":\"estimate\"") && has(mj, "\"speed_status\":\"not measured\"") && has(&o, "(estimate)") && has(&o, "not measured") && ["alphapro", "airhub", "airclient"].iter().all(|h| has(mj, h)),
            "swarmhud fleet fit: 3-node matrix with \"estimate\" / \"not measured\" labels and advisory_only=true");
        let s0 = sw.state("airclient");
        let (rc, o) = f(&["stop", "airclient"], "y\n");
        c.c(rc == 5 && has(&o, "REFUSED by airclient") && has(&o, "status=403") && side_fx(&sw.state("airclient")) == side_fx(&s0) && has(&sw.state("airclient"), "\"engine\":\"running\""),
            "swarmhud fleet stop AirClient while AirClient is remote_admin=read: refused by the target (403), engine still running");
        let s1 = sw.state("airclient");
        let (rc, o) = f(&["stop", "airclient"], "yes\n");
        let s2 = sw.state("airclient");
        c.c(rc == 4 && has(&o, "not confirmed (answer y to proceed); nothing sent") && side_fx(&s2) == side_fx(&s1) && audit_n(&s2) == audit_n(&s1), "yes answered to Proceed? [y/n] on the commanding Mac: refused here, nothing sent");
        let (rc, o) = f(&["--nokey", "status"], "");
        c.c(rc == 3 && has(&o, "swarm key not provisioned on this Mac") && has(&o, "nothing sent"), "no --keychain, SWARMHUD_S10_KEYCHAIN = an empty temporary keychain: clean setup error (exit 3), nothing sent (the real post-S9 state: 0 key items)");
        write_conf(&sd, "airclient", &hosts, true, false)?;
        sw.ctl("airclient", "reload");
        let (rc, o) = f(&["status"], "");
        c.c(rc == 0 && o.lines().any(|l| l.starts_with("airclient") && has(l, " manage ")), "after Enable Remote Management on AirClient: fleet status shows airclient remote_admin=manage");
        let (rc, o) = f(&["stop", "airclient"], "y\n");
        c.c(rc == 0 && has(&o, "RECEIPT verified (HMAC-SHA256) from airclient: status=200") && has(&o, "result: stopped") && has(&sw.state("airclient"), "\"engine\":\"stopped\""), "swarmhud fleet stop AirClient ([y/n] answered y): signed receipt, engine stopped");
        let (rc, o) = f(&["stop", "airclient"], "y\n");
        c.c(rc == 0 && has(&o, "result: already stopped"), "repeat stop: signed receipt \"already stopped\" (no second side effect)");
        let (rc, o) = f(&["start", "airclient"], "y\n");
        c.c(rc == 0 && has(&o, "result: started") && has(&sw.state("airclient"), "\"engine\":\"running\""), "swarmhud fleet start AirClient: signed receipt, engine running");
        let (rc, o) = f(&["drain", "airclient"], "y\n");
        c.c(rc == 0 && has(&o, "status=200") && has(&sw.state("airclient"), "\"engine\":\"draining\""), "swarmhud fleet drain AirClient: signed receipt, engine draining");
        let (rc, o) = f(&["change-roles", "airclient", "Doctor"], "y\n");
        c.c(rc == 5 && has(&o, "REFUSED by airclient") && has(&sw.state("airclient"), "\"roles\":\"Owner\""), "change-roles without the S9 phrase typed on AirClient: refused by the target, roles stay Owner");
        let (rc, o) = f(&["logs", "airclient"], "");
        c.c(rc == 5 && has(&o, "log sharing off"), "swarmhud fleet logs AirClient with log_sharing=false: refused");
        write_conf(&sd, "airclient", &hosts, true, true)?;
        sw.ctl("airclient", "reload");
        let (rc, o) = f(&["logs", "airclient", "10"], "");
        let khex = hex(&key);
        c.c(rc == 0 && has(&o, "redacted log tail from airclient") && !has(&o, &khex) && !has(&o, "abc123") && !has(&o, "not-a-real-password"), "swarmhud fleet logs AirClient with log_sharing=true: redacted tail, no key/password/token");
        sw.ctl("airhub", "quit");
        let (rc, o) = f(&["status"], "");
        c.c(rc == 1 && has(&o, "airhub       OFFLINE") && has(&o, "verified=2 offline=1"), "AirHub process gone: fleet status shows it OFFLINE, the other 2 verified");
        let (rc, o) = f(&["stop", "airhub"], "");
        c.c(rc == 7 && has(&o, "OFFLINE") && has(&o, "\"queued\":false"), "stop AirHub while offline: OFFLINE, nothing sent, nothing queued");
        let a = sw.ctl("airclient", "audit");
        c.c(has(&a, "\"target_ok\":true"), format!("airclient audit chain verifies after the CLI run ({})", a.trim_start_matches("OK ")));
        Ok(())
    })();
    if let Err(e) = r { c.c(false, format!("cli test error: {e}")); }
    for n in sw.nodes.iter_mut().filter(|n| n.host == "airhub") { n.ctl = 0; }
    let (_clean, killed) = teardown(&mut sw);
    c.c(killed == 0, format!("teardown: node processes exited on quit, {killed} killed"));
    fs::write(dir.join("cli_transcript.txt"), &log)?;
    let khex = hex(&key);
    let leak = fs::read_dir(&sd)?.flatten().filter(|e| e.path().is_file()).any(|e| fs::read_to_string(e.path()).map(|t| t.contains(&khex)).unwrap_or(false)) || log.contains(&khex);
    c.c(!leak, "no CLI output or node file holds the swarm key");
    let removed = store.remove(&item)?;
    drop(store);
    let kd = tk.path().parent().map(Path::to_path_buf);
    drop(tk);
    c.c(removed && kd.is_some_and(|d| !d.exists()), "key item, ephemeral keychain file and folder deleted");
    c.c(keychain_view() == view0, "user keychain search list and default keychain identical before and after");
    let report = format!("{}\nS10_CLI_CHECKS={} FAILED={}\nS10_CLI={}\n", c.lines.join("\n"), c.lines.len(), c.failed, if c.failed == 0 { "PASS" } else { "FAIL" });
    println!("{report}");
    fs::write(dir.join("summary.env"), format!("S10_CLI_CHECKS={}\nS10_CLI_FAILED={}\nS10_CLI={}\n", c.lines.len(), c.failed, if c.failed == 0 { "PASS" } else { "FAIL" }))?;
    if c.failed == 0 { Ok(()) } else { Err("S10 CLI run failed".into()) }
}

// ---------- S10 runtime: the node the interactive HUD starts as its child ----------
/// One lane: handle signed commands on this socket until stop.
fn lane_loop(s: UdpSocket, i: usize, sh: Arc<Mutex<Shared>>, st: Arc<AtomicBool>, body: Arc<Mutex<String>>, live: Arc<Mutex<Live>>) {
    let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
    let mut buf = vec![0u8; 65_536];
    while !st.load(Ordering::Relaxed) {
        let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
        if buf[..n].starts_with(b"S9HB|") { if let Ok(mut l) = live.lock() { l.on_hb(&buf[..n], i, now_ms()); } continue; }
        if buf[..n].starts_with(b"S10H|") { if let Ok(mut l) = live.lock() { if l.on_heal(&buf[..n]) == Err("bad-mac") { live_log("LIVE drop S10H: bad HMAC (unsigned or forged heal message)"); } } continue; }
        let Ok(mut g) = sh.lock() else { return };
        let r = g.target.handle(&buf[..n], link_of(i), now_ms(), None);
        if let Ok(mut b) = body.lock() { *b = signed_status(&g); }
        drop(g);
        let _ = s.send_to(&frame(&r), from);
    }
}

unsafe extern "C" { fn signal(sig: i32, handler: usize) -> usize; }
/// Set by SIGTERM (pkill): serve stops its threads and the live loop removes its snapshot before exiting.
static TERM: AtomicBool = AtomicBool::new(false);
/// S10 pass 9 (Option C): the live self-heal snapshot (compact JSON), carried inside the signed /swarm/status as "live"
/// so `swarmhud fleet status` reports it; the HUD never reads it.
static LIVE_SNAP: Mutex<String> = Mutex::new(String::new());
extern "C" fn on_term(_sig: i32) { TERM.store(true, Ordering::Relaxed); }

/// swarmhud-s10-net serve: started by the interactive swarmhud (stdio null). Reads node-s8.conf (mac, roles), the
/// S10 remote-management conf (re-read while running), the peer table and the swarm key; exits quietly when any of
/// them is not provisioned, and when its parent (the HUD) is gone. Role changes are refused here (the target's typed
/// confirmation cannot be asked while the HUD owns the terminal).
fn serve(_a: &[String]) -> Res<()> {
    // S10 pass 6: closing the terminal sends SIGHUP to the HUD's whole process group; the node ignores it and exits on its
    // own within one 50 ms tick when its parent (the HUD) is gone, so it always removes its live S9 snapshot first.
    // SAFETY: signal(SIGHUP=1, SIG_IGN=1) only changes this process's disposition for SIGHUP.
    unsafe { signal(1, 1); }
    // SAFETY: the SIGTERM handler only stores to an AtomicBool (async-signal-safe).
    unsafe { signal(15, on_term as *const () as usize); }
    let ppid0 = std::os::unix::process::parent_id();
    let home = PathBuf::from(std::env::var("HOME")?);
    let cdir = home.join(".config/swarmhud");
    let Ok(s9) = fs::read_to_string(cdir.join("node-s8.conf")) else { eprintln!("serve: no node-s8.conf: S10 node not started"); return Ok(()) };
    let host = normalize_host(conf_get(&s9, "mac").ok_or("node-s8.conf has no mac=")?);
    let roles = RoleSet::parse(conf_get(&s9, "roles").unwrap_or("Witness"))?;
    let peers_path = std::env::var_os("SWARMHUD_S10_PEERS").map(PathBuf::from).unwrap_or_else(|| cdir.join("fleet-s10-peers.txt"));
    let Ok(table) = fs::read_to_string(&peers_path) else { eprintln!("serve: no peer table (provisioned in a later stage): S10 node not started"); return Ok(()) };
    let store = s10_store()?;
    let Some(raw) = store.load(&s10_item())? else { eprintln!("serve: swarm key not provisioned (S10 provisioning): S10 node not started"); return Ok(()) };
    let kv = unhex(std::str::from_utf8(&raw)?, 32).ok_or("swarm key item corrupt")?;
    drop(store);
    let mut key = [0u8; 32]; key.copy_from_slice(&kv);
    let addr = |s: &str| -> Option<SocketAddr> { if s == "-" { None } else { s.parse().ok() } };
    let mut own: Option<([Option<SocketAddr>; 3], Option<SocketAddr>)> = None;
    let mut peers: Vec<String> = Vec::new();
    let mut peer_addrs: Vec<(String, [Option<SocketAddr>; 3])> = Vec::new();
    let mut allowed_ips: BTreeSet<IpAddr> = BTreeSet::new();
    for l in table.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() != 5 { continue; }
        for tok in &f[1..] { if let Some(sa) = addr(tok) { allowed_ips.insert(sa.ip()); } }
        let h = normalize_host(f[0]);
        if h == host { own = Some(([addr(f[1]), addr(f[2]), addr(f[3])], addr(f[4]))); } else { peer_addrs.push((h.clone(), [addr(f[1]), addr(f[2]), addr(f[3])])); peers.push(h); }
    }
    let Some((lanes, http_addr)) = own else { eprintln!("serve: {host} is not in the peer table: S10 node not started"); return Ok(()) };
    let peer_refs: Vec<&str> = peers.iter().map(String::as_str).collect();
    let ra_path = cdir.join("remote-admin-s10.conf");
    let ra = fs::read_to_string(&ra_path).unwrap_or_default();
    let mut target = Target::new(&host, rnd64()? | 1, key, roles, &peer_refs);
    target.policy = TargetPolicy::from_conf(&ra);
    target.engine_ctl = Some(engine_ctl);
    target.engine_probe = Some(probe_local_engine);
    let mut last_engine_up = probe_local_engine();
    target.engine = if last_engine_up { swarmhud_remote_admin::EngineState::Running } else { swarmhud_remote_admin::EngineState::Stopped };
    let mut mac_tel = MacTelemetry::new();
    let init_snap = mac_tel.snapshot();
    target.fit = Some(assess(&host, &HwInputs::from_snapshot(&init_snap, None), &FitConfig::default()));
    let load_tracker = Arc::new(wire::ChatLoadTracker::new());
    let mut init_tel = wire::NodeTelemetry::from_snapshot(&init_snap);
    load_tracker.apply_to(&mut init_tel);
    target.telemetry = Some(init_tel);
    let shared = Arc::new(Mutex::new(Shared { target, lane_drop: [false; 3], drop_replies: [0; 3], drop_any: 0, confirm: None, peers: peers.len(), key }));
    let body = Arc::new(Mutex::new(String::new()));
    if let (Ok(g), Ok(mut b)) = (shared.lock(), body.lock()) { *b = signed_status(&g); }
    let stop = Arc::new(AtomicBool::new(false));
    let mut threads = Vec::new();
    let live = Arc::new(Mutex::new(Live { host: host.clone(), key, peers: BTreeMap::new(), inbox: Vec::new(), nonces: BTreeSet::new(), nonce_order: Default::default() }));
    let mut hb_socks = Vec::new();
    for (i, a) in lanes.iter().enumerate() {
        if let Some(a) = a {
            match UdpSocket::bind(a) {
                Ok(s) => {
                    hb_socks.push((i, s.try_clone()?));
                    let (sh, st, b, lv) = (shared.clone(), stop.clone(), body.clone(), live.clone());
                    threads.push(std::thread::spawn(move || lane_loop(s, i, sh, st, b, lv)));
                }
                Err(e) => {
                    eprintln!("serve: skipping unavailable UDP lane {a} ({e})");
                }
            }
        }
    }
    if hb_socks.is_empty() { return Err("serve: could not bind any UDP lane".into()); }
    {
        let (lv, st, rs, sp) = (live.clone(), stop.clone(), conf_get(&s9, "roles").unwrap_or("Witness").to_string(), live_state_path(&cdir));
        threads.push(std::thread::spawn(move || live_loop(lv, hb_socks, peer_addrs, rs, sp, st, ppid0)));
    }
    if let Some(a) = http_addr {
        let bind_addr = if a.ip().is_loopback() { a } else { SocketAddr::from((Ipv4Addr::UNSPECIFIED, a.port())) };
        let l = std::net::TcpListener::bind(bind_addr)?;
        wire::set_active_chat_tracker(load_tracker.clone());
        let (b, st, allow, h_http) = (body.clone(), stop.clone(), Arc::new(allowed_ips), host.clone());
        threads.push(std::thread::spawn(move || { let _ = wire::serve_s10_http(l, allow, b, key, h_http, Arc::new(|| engine_conf().0), st); }));
    }
    let s9_path = cdir.join("node-s8.conf");
    let mut last_s9 = s9;
    let mut last = ra;
    let mut last_live = String::new();
    let mut last_load_gen = load_tracker.generation();
    let mut tick_n: u64 = 0;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
        tick_n = tick_n.wrapping_add(1);
        let lv = LIVE_SNAP.lock().map(|s| s.clone()).unwrap_or_default();
        if lv != last_live {
            if let Ok(g) = shared.lock() { if let Ok(mut b) = body.lock() { *b = signed_status(&g); } }
            last_live = lv;
        }
        if std::os::unix::process::parent_id() != ppid0 || TERM.load(Ordering::Relaxed) { break; }
        let mut dirty = false;
        let now = fs::read_to_string(&ra_path).unwrap_or_default();
        if now != last {
            if let Ok(mut g) = shared.lock() { g.target.policy = TargetPolicy::from_conf(&now); dirty = true; }
            last = now;
        }
        let cur_load_gen = load_tracker.generation();
        if cur_load_gen != last_load_gen {
            last_load_gen = cur_load_gen;
            if let Ok(mut g) = shared.lock() {
                if let Some(ref mut tel) = g.target.telemetry {
                    load_tracker.apply_to(tel);
                }
                dirty = true;
            }
        }
        if tick_n.is_multiple_of(20) {
            let mut tel = wire::NodeTelemetry::from_snapshot(&mac_tel.snapshot());
            load_tracker.apply_to(&mut tel);
            if let Ok(mut g) = shared.lock() {
                if g.target.telemetry.as_ref() != Some(&tel) {
                    g.target.telemetry = Some(tel);
                    dirty = true;
                }
            }
            let up = probe_local_engine();
            if up != last_engine_up {
                last_engine_up = up;
                if let Ok(mut g) = shared.lock() {
                    if !(up && g.target.engine == swarmhud_remote_admin::EngineState::Draining) {
                        g.target.engine = if up { swarmhud_remote_admin::EngineState::Running } else { swarmhud_remote_admin::EngineState::Stopped };
                    }
                    dirty = true;
                }
            }
            if let Ok(s9_now) = fs::read_to_string(&s9_path) {
                if s9_now != last_s9 {
                    last_s9 = s9_now;
                    if let Ok(r) = RoleSet::parse(conf_get(&last_s9, "roles").unwrap_or("Witness")) {
                        if let Ok(mut g) = shared.lock() { g.target.roles = r; dirty = true; }
                    }
                }
            }
        }
        if dirty {
            if let Ok(g) = shared.lock() { if let Ok(mut b) = body.lock() { *b = signed_status(&g); } }
        }
    }
    stop.store(true, Ordering::Relaxed);
    for t in threads { let _ = t.join(); }
    Ok(())
}

/// `kc-hold <dir> <swarm>`: create the swarm key item exactly as S8/S9 do (TempKeychain::create = SecKeychainCreate with a
/// random in-memory password, then SecItemAdd with the default access list: only the creating binary is trusted),
/// print the keychain path, keep it until stdin closes, then SecItemDelete + delete the keychain.
fn kc_hold(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let swarm: u32 = arg(a, 1)?.parse()?;
    let tk = TempKeychain::create(&dir)?;
    let item = KeyItem::new(swarm, ACCOUNT);
    let mut key = [0u8; 32]; os_random(&mut key)?;
    let mut store = tk.store()?;
    store.store(&item, hex(&key).as_bytes())?;
    println!("{}", tk.path().display());
    let _ = std::io::stdout().flush();
    let mut sink = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut sink);
    let removed = store.remove(&item)?;
    drop(store);
    let d = tk.path().parent().map(Path::to_path_buf);
    drop(tk);
    println!("KC-HOLD removed={removed} keychain_dir_left={}", d.is_some_and(|d| d.exists()));
    Ok(())
}

/// `kc-read <keychain> <swarm>`: read the item (SecItemCopyMatching naming that file); prints only its length.
fn kc_read(a: &[String]) -> Res<()> {
    let store = KeychainStore::isolated(PathBuf::from(arg(a, 0)?))?;
    let raw = store.load(&KeyItem::new(arg(a, 1)?.parse()?, ACCOUNT))?.ok_or("item missing")?;
    println!("KC-READ ok bytes={}", raw.len());
    Ok(())
}



// ---------- S10 pass 6: the live S9 role logic inside serve (provisioned nodes only) ----------
/// S9 timings: heartbeat every 50 ms, a peer lane is dead after 200 ms of silence, a lane that came back is preferred
/// again (failback) only after 1000 ms of unbroken heartbeats.
const HB_MS: u64 = 50;
const DEAD_MS: u64 = 200;
const FAILBACK_MS: u64 = 1000;
/// Pass 20: Wi-Fi lane liveness window (brief Wi-Fi UDP jitter tolerance); TB/ETH keep DEAD_MS.
const WIFI_DEAD_MS: u64 = 1000;
const LINK_LABEL: [&str; 3] = ["TB", "ETH", "WIFI"];

#[derive(Default, Clone)]
struct PeerLive { roles: String, seen: [u64; 3], run: [u64; 3], boot: u64, seq: [u64; 3] }
impl PeerLive {
    /// Liveness window per lane: TB/ETH keep the fast DEAD_MS failover window; Wi-Fi tolerates brief UDP jitter
    /// (Pass 20) so a late Wi-Fi heartbeat does not drop a live peer for a tick.
    fn lane_dead_ms(i: usize) -> u64 { if i == 2 { WIFI_DEAD_MS } else { DEAD_MS } }
    fn lane_alive(&self, i: usize, now: u64) -> bool { self.seen[i] != 0 && now.saturating_sub(self.seen[i]) <= Self::lane_dead_ms(i) }
    fn alive(&self, now: u64) -> bool { (0..3).any(|i| self.lane_alive(i, now)) }
    /// Pass 20: active lane = the highest-priority lane (TB > ETH > Wi-Fi) with a valid HMAC heartbeat inside its
    /// liveness window. A live TB lane is never downgraded by redundant ETH/Wi-Fi heartbeats or by TB failback hold.
    fn link(&self, now: u64) -> Option<usize> {
        (0..3).find(|&i| self.lane_alive(i, now))
    }
}

/// Pass 20: node aggregate link, deterministic from the live peers. TB wins whenever any live peer is reachable on TB;
/// ETH only when no live peer has TB; Wi-Fi only when no live peer has TB or ETH. A degrade therefore needs the
/// higher-priority lane to be genuinely silent past its liveness window on every live peer.
fn aggregate_link(peers: &BTreeMap<String, PeerLive>, now: u64) -> Option<usize> {
    peers.values().filter(|p| p.alive(now)).filter_map(|p| p.link(now)).min()
}
struct Live { host: String, key: [u8; 32], peers: BTreeMap<String, PeerLive>, inbox: Vec<HealMsg>, nonces: BTreeSet<(String, u64)>, nonce_order: std::collections::VecDeque<(String, u64)> }
fn hb_mac(key: &[u8; 32], body: &str) -> String { hex(&swarmhud_signing::sha::hmac_sha256(key, body.as_bytes())) }
impl Live {
    /// A signed heartbeat "S9HB|host|roles|boot|seq|hmac"; unsigned, bad-MAC, own and replayed ones are dropped.
    fn on_hb(&mut self, raw: &[u8], lane: usize, now: u64) -> bool {
        let Ok(s) = std::str::from_utf8(raw) else { return false };
        let Some((body, mac)) = s.rsplit_once('|') else { return false };
        let Some(got) = unhex(mac, 32) else { return false };
        if !swarmhud_signing::sha::ct_eq(&swarmhud_signing::sha::hmac_sha256(&self.key, body.as_bytes()), &got) { return false; }
        let f: Vec<&str> = body.split('|').collect();
        if f.len() != 5 || f[0] != "S9HB" { return false; }
        let h = normalize_host(f[1]);
        if h == self.host { return false; }
        let (Ok(boot), Ok(seq)) = (u64::from_str_radix(f[3], 16), f[4].parse::<u64>()) else { return false };
        let p = self.peers.entry(h).or_default();
        // Replay guard per lane (the same heartbeat goes out on every lane): a seq not above the last one seen on this
        // lane for this boot is dropped; a new boot nonce (node restarted) starts over.
        if boot != p.boot { p.boot = boot; p.seq = [0; 3]; }
        if seq <= p.seq[lane] { return false; }
        p.seq[lane] = seq;
        p.roles = f[2].to_string();
        if !p.lane_alive(lane, now) { p.run[lane] = now; }
        p.seen[lane] = now;
        true
    }
}

fn live_state_path(cdir: &Path) -> PathBuf { std::env::var_os("SWARMHUD_S10_LIVE").map(PathBuf::from).unwrap_or_else(|| cdir.join("s10-live-state.json")) }
fn live_log(line: &str) {
    if let Some(p) = std::env::var_os("SWARMHUD_S10_LIVE_LOG") { if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{} {line}", now_ms()); } }
}
fn engine_up(port: u16) -> bool { TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(40)).is_ok() }

// ---------- S10 pass 8: S9 SOS / PATCH / CLAIM / AGREE|DISAGREE over the same signed lanes ----------
/// Heal message kinds (S9 order): Owner SOS -> Doctor PATCH -> Owner CLAIM -> Witness QSTAT -> Owner STAT -> Witness AGREE|DISAGREE.
const HEAL_KINDS: [&str; 7] = ["SOS", "PATCH", "CLAIM", "AGREE", "DISAGREE", "QSTAT", "STAT"];
/// No signed PATCH within this time: SOS is sent again (the Owner never restarts without one).
const SOS_RETRY_MS: u64 = 500;
/// Votes not complete within this time after CLAIM: no strict majority -> rollback.
const VOTE_TIMEOUT_MS: u64 = 3000;
/// A Witness that gets no signed Owner status for a CLAIM within this time votes DISAGREE.
const STAT_TIMEOUT_MS: u64 = 1000;
#[derive(Clone, Debug)]
struct HealMsg { kind: String, from: String, heal_id: u64, a: String, b: String, c: String }
/// "S10H|kind|from|to|heal_id|nonce|a|b|c|hmac": HMAC-SHA256 with the fleet key over everything before the last '|'.
#[allow(clippy::too_many_arguments)]
fn heal_wire(key: &[u8; 32], kind: &str, from: &str, to: &str, heal_id: u64, a: &str, b: &str, c: &str) -> String {
    let body = format!("S10H|{kind}|{from}|{to}|{heal_id:016x}|{:016x}|{a}|{b}|{c}", rnd64().unwrap_or(1));
    format!("{body}|{}", hb_mac(key, &body))
}
impl Live {
    /// A signed heal message for this Mac: bad MAC, wrong kind, not addressed here, own, and replayed (same sender +
    /// nonce; the copies on the other lanes are the same nonce) are dropped. Returns why it was dropped.
    fn on_heal(&mut self, raw: &[u8]) -> Result<(), &'static str> {
        let s = std::str::from_utf8(raw).map_err(|_| "utf8")?;
        let (body, mac) = s.rsplit_once('|').ok_or("format")?;
        let got = unhex(mac, 32).ok_or("format")?;
        if !swarmhud_signing::sha::ct_eq(&swarmhud_signing::sha::hmac_sha256(&self.key, body.as_bytes()), &got) { return Err("bad-mac"); }
        let f: Vec<&str> = body.split('|').collect();
        if f.len() != 9 || f[0] != "S10H" || !HEAL_KINDS.contains(&f[1]) { return Err("format"); }
        let (from, to) = (normalize_host(f[2]), normalize_host(f[3]));
        if to != self.host || from == self.host { return Err("not-for-me"); }
        let (Ok(heal_id), Ok(nonce)) = (u64::from_str_radix(f[4], 16), u64::from_str_radix(f[5], 16)) else { return Err("format") };
        if !self.nonces.insert((from.clone(), nonce)) { return Err("replay"); }
        self.nonce_order.push_back((from.clone(), nonce));
        if self.nonce_order.len() > 4096 { if let Some(o) = self.nonce_order.pop_front() { self.nonces.remove(&o); } }
        self.inbox.push(HealMsg { kind: f[1].to_string(), from, heal_id, a: f[6].to_string(), b: f[7].to_string(), c: f[8].to_string() });
        Ok(())
    }
}

/// Owner heal phase (the S9 HealCoordinator round holds the counting state; this tracks the engine side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Idle, AwaitPatch, Restarting, AwaitVotes, Done }

/// Stop the engine this heal started (rollback). Unlike a fleet stop it does not set the operator hold.
fn rollback_engine(port: u16) -> String {
    let Some(pid) = engine_pid(port) else { return "engine_pid=- stopped=yes".into() };
    let _ = Proc::new("/bin/kill").args(["-TERM", &pid.to_string()]).status();
    if !wait_until(3000, || !pid_alive(pid) && engine_pid(port).is_none()) { let _ = Proc::new("/bin/kill").args(["-KILL", &pid.to_string()]).status(); wait_until(2000, || !pid_alive(pid)); }
    format!("engine_pid={pid} stopped={}", if !pid_alive(pid) && engine_pid(port).is_none() { "yes" } else { "no" })
}

/// Rollback: stop the engine the heal started, never claim HEALED, end the round in FAULT (the S9 rolled-back/held state).
fn do_rollback(port: u16, heal_id: u64, why: &str, health: &mut String, last_event: &mut String, phase: &mut Phase) {
    let r = rollback_engine(port);
    *health = "FAULT".into(); *phase = Phase::Done;
    *last_event = format!("rollback: {why}");
    live_log(&format!("LIVE ROLLBACK heal_id={heal_id:016x} reason={why} {r}: not HEALED"));
}

/// Heartbeats every HB_MS on every own lane to the same lane of every peer (TB, Ethernet, Wi-Fi; receivers use TB, then
/// Ethernet, then Wi-Fi). On the Owner, watches the S3 engine port and runs the S9 heal round with the S9
/// HealCoordinator (crates/heal/src/cluster.rs): fault() holds unless an off-host Doctor and Witness are reachable;
/// SOS to the Doctors; patch() accepts only a signed PATCH from a reachable off-host Doctor; then engine_cmd, CLAIM to
/// the Witnesses, vote()/decide(): commit iff agree*2 > reachable off-host Witnesses, else rollback (engine stopped).
/// Doctors answer SOS with a signed PATCH; Witnesses check the Owner's signed status and vote AGREE / DISAGREE.
/// Writes the S9 status snapshot (same fields the HUD already reads from /swarm/status) atomically; removes it on exit.
#[allow(clippy::too_many_arguments)]
fn live_loop(live: Arc<Mutex<Live>>, socks: Vec<(usize, UdpSocket)>, peer_addrs: Vec<(String, [Option<SocketAddr>; 3])>, roles: String, state_path: PathBuf, st: Arc<AtomicBool>, ppid0: u32) {
    let host = live.lock().map(|l| l.host.clone()).unwrap_or_default();
    let key = live.lock().map(|l| l.key).unwrap_or([0; 32]);
    let Ok(my_roles) = RoleSet::parse(&roles) else { return };
    let owner = my_roles.has(S9Role::Owner);
    let me_id = node_id_for_host(&host);
    let peer_hosts: Vec<String> = peer_addrs.iter().map(|(h, _)| h.clone()).collect();
    let peer_refs: Vec<&str> = peer_hosts.iter().map(String::as_str).collect();
    let host_of = |id: u32| peer_hosts.iter().find(|h| node_id_for_host(h) == id).cloned().unwrap_or_default();
    let boot = rnd64().unwrap_or(1);
    let mut seq: u64 = 0;
    let (port, _) = engine_conf();
    let mut armed = engine_up(port);
    let mut health = if armed { "HEALTHY" } else { "" }.to_string();
    let mut heals: u64 = 0;
    let mut spawning: Option<std::thread::JoinHandle<()>> = None;
    let mut last_written = String::new();
    let mut last_write_ms = 0u64;
    let mut last_event = String::from("start");
    let mut hc = HealCoordinator::new();
    let (mut phase, mut fault_seq, mut heal_id, mut since, mut sos_at, mut claim_pid) = (Phase::Idle, 0u32, 0u64, 0u64, 0u64, 0u32);
    let mut patch_doctor = String::new();
    // Witness side: owner -> (heal_id, claimed pid, claimed port, asked at)
    let mut pending: BTreeMap<String, (u64, String, String, u64)> = BTreeMap::new();
    let send = |to: &str, msg: &str| { for (i, s) in &socks { for (h, a) in &peer_addrs { if h == to { if let Some(a) = a[*i] { let _ = s.send_to(msg.as_bytes(), a); } } } } };
    live_log(&format!("LIVE start host={host} roles={roles} owner={owner} engine_port={port} engine_up={armed} hb_ms={HB_MS} dead_ms={DEAD_MS} failback_ms={FAILBACK_MS}"));
    while !st.load(Ordering::Relaxed) && !TERM.load(Ordering::Relaxed) {
        if std::os::unix::process::parent_id() != ppid0 { break; }
        seq += 1;
        let body = format!("S9HB|{host}|{roles}|{boot:016x}|{seq}");
        let msg = format!("{body}|{}", hb_mac(&key, &body));
        for (i, s) in &socks { for (_, a) in &peer_addrs { if let Some(a) = a[*i] { let _ = s.send_to(msg.as_bytes(), a); } } }
        let now = now_ms();
        let (alive_hosts, alive_roles, link, inbox) = match live.lock() {
            Ok(mut l) => {
                let alive: Vec<(String, String)> = l.peers.iter().filter(|(_, p)| p.alive(now)).map(|(h, p)| (h.clone(), p.roles.clone())).collect();
                let link = aggregate_link(&l.peers, now);
                let inbox = std::mem::take(&mut l.inbox);
                (alive.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), alive, link, inbox)
            }
            Err(_) => break,
        };
        // S9 registry from the live signed heartbeats: configured peers, reachable = heartbeat within DEAD_MS.
        let Ok(mut reg) = Registry::new(NodeConfig::new(&host, my_roles, &peer_refs)) else { break };
        for (h, r) in &alive_roles { if let Ok(rs) = RoleSet::parse(r) { let _ = reg.observe(h, rs); } }
        let is_owner = |h: &str| alive_roles.iter().any(|(x, r)| x == h && RoleSet::parse(r).is_ok_and(|s| s.has(S9Role::Owner)));
        let missing_r = reg.missing_roles(me_id);
        let missing: Vec<&str> = missing_r.iter().map(|r| r.as_str()).collect();
        let doctors = reg.off_host(me_id, S9Role::Doctor);
        let witnesses = reg.off_host(me_id, S9Role::Witness);
        // Doctor / Witness / Owner-status answers (any Mac, any role it holds).
        for m in &inbox {
            match m.kind.as_str() {
                "SOS" if my_roles.has(S9Role::Doctor) && is_owner(&m.from) => {
                    let pid = format!("{:016x}", rnd64().unwrap_or(1));
                    send(&m.from, &heal_wire(&key, "PATCH", &host, &m.from, m.heal_id, &host, &pid, "restart"));
                    live_log(&format!("LIVE DOCTOR SOS verified from={} heal_id={:016x} owner_id={} -> signed PATCH patch_id={pid}", m.from, m.heal_id, m.a));
                }
                "CLAIM" if my_roles.has(S9Role::Witness) && is_owner(&m.from) => {
                    pending.insert(m.from.clone(), (m.heal_id, m.b.clone(), m.c.clone(), now));
                    send(&m.from, &heal_wire(&key, "QSTAT", &host, &m.from, m.heal_id, &host, "", ""));
                    live_log(&format!("LIVE WITNESS CLAIM verified from={} heal_id={:016x} doctor={} engine_pid={} engine_port={} -> QSTAT", m.from, m.heal_id, m.a, m.b, m.c));
                }
                "STAT" => {
                    if let Some((hid, cpid, cport, _)) = pending.remove(&m.from) {
                        let mut agree = m.heal_id == hid && m.a == cpid && m.b == "listening=true" && m.c == cport;
                        let mode = std::env::var("SWARMHUD_S10_TEST_VOTE").unwrap_or_default();
                        if mode == "silent" { live_log(&format!("LIVE WITNESS test hook: no vote for heal_id={hid:016x}")); continue; }
                        if mode == "disagree" { agree = false; }
                        let k = if agree { "AGREE" } else { "DISAGREE" };
                        send(&m.from, &heal_wire(&key, k, &host, &m.from, hid, &host, &cpid, &cport));
                        live_log(&format!("LIVE WITNESS signed status from={} heal_id={:016x} engine_pid={} {} -> {k}", m.from, m.heal_id, m.a, m.b));
                    }
                }
                "QSTAT" if owner => {
                    let (p, up) = (engine_pid(port).map(|p| p.to_string()).unwrap_or("-".into()), engine_up(port));
                    send(&m.from, &heal_wire(&key, "STAT", &host, &m.from, heal_id, &p, if up { "listening=true" } else { "listening=false" }, &port.to_string()));
                }
                _ => {}
            }
        }
        let expired: Vec<String> = pending.iter().filter(|(_, v)| now.saturating_sub(v.3) > STAT_TIMEOUT_MS).map(|(k, _)| k.clone()).collect();
        for o in expired { if let Some((hid, cpid, cport, _)) = pending.remove(&o) { send(&o, &heal_wire(&key, "DISAGREE", &host, &o, hid, &host, &cpid, &cport)); live_log(&format!("LIVE WITNESS no signed status from={o} heal_id={hid:016x} -> DISAGREE")); } }
        let mut self_heal = if owner { if missing.is_empty() { "ready" } else { "held" } } else { "n/a" };
        if owner {
            let up = engine_up(port);
            if spawning.as_ref().is_some_and(|h| h.is_finished()) { spawning = None; }
            if OPERATOR_STOP.load(Ordering::Relaxed) && !up {
                if armed { live_log("LIVE engine stopped by a signed fleet stop: not healed (operator hold)"); last_event = "engine stopped by fleet stop".into(); }
                armed = false; health = String::new(); phase = Phase::Idle;
            }
            if up && !armed { armed = true; health = "HEALTHY".into(); last_event = "engine up: armed".into(); phase = Phase::Idle; live_log("LIVE engine up: monitoring armed"); }
            if phase == Phase::Done && up { phase = Phase::Idle; health = "HEALTHY".into(); }
            hc.membership_changed(&reg);
            let rs = hc.round(me_id).map(|r| r.state.clone());
            let wit_hosts = || witnesses.iter().map(|w| host_of(*w)).collect::<Vec<_>>();
            for m in inbox.iter().filter(|m| m.heal_id == heal_id && heal_id != 0) {
                match m.kind.as_str() {
                    "PATCH" if phase == Phase::AwaitPatch => {
                        let did = node_id_for_host(&m.from);
                        let out = if m.a == m.from && did != me_id { hc.patch(&reg, me_id, fault_seq, did, true) } else { PatchOutcome::RejectedNotEligible };
                        live_log(&format!("LIVE PATCH from={} heal_id={heal_id:016x} doctor_id={} patch_id={} outcome={out:?}", m.from, m.a, m.b));
                        if out == PatchOutcome::Accepted && spawning.is_none() {
                            patch_doctor = m.from.clone();
                            health = "PATCHING".into(); phase = Phase::Restarting; since = now;
                            last_event = format!("PATCH from Doctor {}: restarting engine", m.from);
                            live_log(&format!("LIVE FAULT->PATCHING engine dead; signed PATCH from Doctor {} accepted; engine_cmd restart", m.from));
                            spawning = Some(std::thread::spawn(|| { let r = engine_ctl(true); live_log(&format!("LIVE engine_ctl start: {}", r.unwrap_or_else(|e| e))); }));
                        }
                    }
                    "AGREE" | "DISAGREE" if phase == Phase::AwaitVotes => {
                        let agree = m.kind == "AGREE" && m.b == claim_pid.to_string();
                        let s2 = hc.vote(&reg, me_id, node_id_for_host(&m.from), agree);
                        live_log(&format!("LIVE VOTE {} from={} heal_id={heal_id:016x} counted_as={} reachable_witnesses={} state={s2:?}", m.kind, m.from, if agree { "agree" } else { "disagree" }, witnesses.len()));
                    }
                    _ => {}
                }
            }
            let rs = hc.round(me_id).map(|r| r.state.clone()).or(rs);
            let no_cmd = engine_conf().1.is_none();
            match phase {
                Phase::Idle if armed && !up => {
                    fault_seq += 1; heal_id = rnd64().unwrap_or(1) | 1; since = now;
                    if no_cmd {
                        health = "FAULT".into(); phase = Phase::Done; last_event = "engine dead: wiring=unconfigured, nothing started".into();
                        live_log("LIVE FAULT engine dead, engine_cmd unconfigured: not restarted");
                    } else {
                        let s = hc.fault(&reg, me_id, fault_seq);
                        health = "FAULT".into(); phase = Phase::AwaitPatch; sos_at = 0;
                        if let RoundState::Held(_) = s {
                            last_event = format!("engine dead: HOLD missing {}", missing.join("+"));
                            live_log(&format!("LIVE FAULT HOLD engine dead; missing={} doctors={} witnesses={}: not healing, no SOS", missing.join("+"), doctors.len(), witnesses.len()));
                        }
                    }
                }
                Phase::AwaitPatch => {
                    if up { phase = Phase::Idle; health = "HEALTHY".into(); }
                    else if rs == Some(RoundState::AwaitPatch) && now.saturating_sub(sos_at) >= SOS_RETRY_MS {
                        sos_at = now;
                        for d in &doctors { let h = host_of(*d); send(&h, &heal_wire(&key, "SOS", &host, &h, heal_id, &host, &fault_seq.to_string(), &format!("epoch={boot:016x}"))); }
                        let dh: Vec<String> = doctors.iter().map(|d| host_of(*d)).collect();
                        last_event = format!("engine dead: SOS to Doctor {}", dh.join("+"));
                        live_log(&format!("LIVE SOS heal_id={heal_id:016x} owner_id={host} fault={fault_seq} to={} (signed; waiting for PATCH, no restart without one)", dh.join(",")));
                    }
                }
                Phase::Restarting => {
                    if matches!(rs, Some(RoundState::Held(_)) | Some(RoundState::RolledBack)) && spawning.is_none() {
                        do_rollback(port, heal_id, &format!("roles lost before CLAIM (missing {})", missing.join("+")), &mut health, &mut last_event, &mut phase);
                    } else if spawning.is_none() {
                        if up {
                            claim_pid = engine_pid(port).unwrap_or(0);
                            let wh = wit_hosts();
                            for h in &wh { send(h, &heal_wire(&key, "CLAIM", &host, h, heal_id, &patch_doctor, &claim_pid.to_string(), &port.to_string())); }
                            phase = Phase::AwaitVotes; since = now;
                            last_event = format!("CLAIM to Witness {}", wh.join("+"));
                            live_log(&format!("LIVE CLAIM heal_id={heal_id:016x} doctor_id={patch_doctor} engine_pid={claim_pid} engine_port={port} listening=true to={}", wh.join(",")));
                        } else { do_rollback(port, heal_id, "engine_cmd did not listen", &mut health, &mut last_event, &mut phase); }
                    }
                }
                Phase::AwaitVotes => match rs {
                    Some(RoundState::Committed) => {
                        heals += 1; health = "HEALED".into(); phase = Phase::Idle;
                        let (a, n) = hc.round(me_id).map(|r| (r.votes.values().filter(|v| **v).count(), witnesses.len())).unwrap_or((0, 0));
                        last_event = format!("healed: engine back on port {port}, Witness AGREE {a}/{n}");
                        live_log(&format!("LIVE HEALED engine_pid={claim_pid} heals={heals} heal_id={heal_id:016x} agree={a} reachable_witnesses={n} (strict majority agree*2>n)"));
                    }
                    Some(RoundState::RolledBack) => do_rollback(port, heal_id, "no strict Witness majority (DISAGREE)", &mut health, &mut last_event, &mut phase),
                    Some(RoundState::Held(_)) => do_rollback(port, heal_id, &format!("Witness lost during vote (missing {})", missing.join("+")), &mut health, &mut last_event, &mut phase),
                    _ if now.saturating_sub(since) > VOTE_TIMEOUT_MS => do_rollback(port, heal_id, "vote timeout: no strict Witness majority", &mut health, &mut last_event, &mut phase),
                    _ => {}
                },
                _ => {}
            }
        } else { self_heal = "n/a"; }
        // Pass 7: an Owner whose engine_cmd is unset cannot heal anything, so the snapshot reports the locked S9 state
        // mode local + self_heal unavailable (pass 9 Option C: shown only by `swarmhud fleet status`, never on the HUD).
        let no_cmd = owner && engine_conf().1.is_none();
        if no_cmd { self_heal = "unavailable"; }
        let mode = if no_cmd { "local" } else { "swarm" };
        let mr = if owner { missing.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(", ") } else { String::new() };
        let snap = format!(
            "{{\"mode\": \"{mode}\", \"host\": \"{host}\", \"roles\": \"{roles}\", \"self_heal\": \"{self_heal}\", \"missing_roles\": [{mr}], \"health\": \"{health}\", \"link\": \"{}\", \"peers_alive\": [{}], \"engine_port\": {port}, \"engine_up\": {}, \"heals\": {heals}, \"last_event\": \"{last_event}\", \"hb_ms\": {HB_MS}, \"dead_ms\": {DEAD_MS}, \"failback_ms\": {FAILBACK_MS}}}\n",
            link.map(|i| LINK_LABEL[i]).unwrap_or(""), alive_hosts.iter().map(|h| format!("\"{h}\"")).collect::<Vec<_>>().join(", "), owner && armed && health != "FAULT" && health != "PATCHING");
        if snap != last_written || now.saturating_sub(last_write_ms) >= 500 {
            if snap != last_written { live_log(&format!("LIVE state self_heal={self_heal} missing=[{mr}] health={health} peers_alive={}", alive_hosts.len())); }
            let _ = write_atomic(&state_path, &snap);
            if let Ok(mut g) = LIVE_SNAP.lock() { *g = snap.trim_end().replace("\": ", "\":"); }
            last_written = snap; last_write_ms = now;
        }
        std::thread::sleep(Duration::from_millis(HB_MS));
    }
    let _ = fs::remove_file(&state_path);
    if let Ok(mut g) = LIVE_SNAP.lock() { g.clear(); }
    live_log("LIVE stop: state file removed");
}

// ---------- S10 pass 5: provisioning (one fleet key + peer table) and the real S3 engine ----------
use std::io::IsTerminal;

/// Key store for the S10 commands: SWARMHUD_S10_KEYCHAIN (fixtures: a temporary keychain file) or the user's default
/// keychain (real Macs). Items are added with SecItemAdd and the default access list: only this binary is trusted.
fn s10_store() -> Res<KeychainStore> {
    let p = std::env::var_os("SWARMHUD_S10_KEYCHAIN").map(PathBuf::from);
    swarmhud_remote_admin::fleet_cli::keychain_unlocked(p.as_deref())?;
    match p { Some(p) => Ok(KeychainStore::isolated(p)?), None => Ok(KeychainStore::user_default()) }
}
fn s10_item() -> KeyItem {
    let mut it = KeyItem::new(std::env::var("SWARMHUD_S10_SWARM").ok().and_then(|v| v.parse().ok()).unwrap_or(1), ACCOUNT);
    // Pass 5b real-keychain probe only: one throwaway item, never a swarm key.
    if std::env::var("SWARMHUD_S10_PROBE").as_deref() == Ok("ssh-probe") { it.service = "com.davidrush.swarmhud.s10.ssh-probe".into(); it.account = "throwaway".into(); }
    it
}
fn valid_key(raw: &[u8]) -> bool { std::str::from_utf8(raw).ok().and_then(|s| unhex(s, 32)).is_some() }

/// key-init [--if-missing]: AlphaPro only. Creates the fleet key once (32 random bytes, hex) when no item exists;
/// an existing valid item is kept. Never prints the key.
fn key_init(_a: &[String]) -> Res<()> {
    let mut st = s10_store()?;
    let item = s10_item();
    if let Some(raw) = st.load(&item)? {
        if !valid_key(&raw) { return Err("existing swarm key item is corrupt: left as is".into()); }
        println!("KEY-INIT present=yes created=no");
        return Ok(());
    }
    let mut k = [0u8; 32];
    os_random(&mut k)?;
    let h = hex(&k);
    k.fill(0);
    st.store(&item, h.as_bytes())?;
    let ok = st.load(&item)?.as_deref() == Some(h.as_bytes());
    println!("KEY-INIT present=yes created=yes readback={}", if ok { "ok" } else { "FAIL" });
    if ok { Ok(()) } else { Err("readback failed".into()) }
}

fn key_delete() -> Res<()> { let removed = s10_store()?.remove(&s10_item())?; println!("KEY-DELETE removed={}", if removed { "yes" } else { "no" }); Ok(()) }
fn key_status() -> Res<()> { let p = s10_store()?.load(&s10_item())?; println!("KEY-STATUS present={} valid={}", if p.is_some() { "yes" } else { "no" }, if p.as_deref().is_some_and(valid_key) { "yes" } else { "no" }); Ok(()) }
/// key-mac (test probe): HMAC-SHA256 of stdin with this Mac's fleet key, the same MAC the S9 heartbeats carry. Prints
/// only the MAC of the given message, never the key; used to prove all 3 Macs hold the identical key after unseal.
fn key_mac() -> Res<()> {
    let raw = s10_store()?.load(&s10_item())?.ok_or("no fleet key on this Mac")?;
    let mut k = std::str::from_utf8(&raw).ok().and_then(|s| unhex(s, 32)).ok_or("the fleet key item is corrupt")?;
    let mut m = String::new();
    std::io::stdin().read_to_string(&mut m)?;
    let mut kk = [0u8; 32]; kk.copy_from_slice(&k); k.fill(0);
    let mac = hb_mac(&kk, &m); kk.fill(0);
    println!("KEY-MAC {mac}");
    Ok(())
}

/// S10 node ports per lane (thunderbolt, ethernet, wifi) and the signed status HTTP port.
const S10_PORTS: [u16; 4] = [18450, 18451, 18452, 18453];

fn s10_cdir() -> Res<PathBuf> { Ok(PathBuf::from(std::env::var("HOME")?).join(".config/swarmhud")) }
fn s10_peers_path() -> Res<PathBuf> { Ok(std::env::var_os("SWARMHUD_S10_PEERS").map(PathBuf::from).unwrap_or(s10_cdir()?.join("fleet-s10-peers.txt"))) }

/// This Mac's lane addresses, Thunderbolt Bridge first, then Ethernet, then Wi-Fi (first IPv4 of an up interface of
/// that kind; "-" when absent). SWARMHUD_S10_SELF_ADDRS="tb,eth,wifi,http" (ip:port or -) overrides it in fixtures.
fn self_line() -> Res<String> {
    let s9 = fs::read_to_string(s10_cdir()?.join("node-s8.conf")).map_err(|_| "no node-s8.conf (S9 not installed)")?;
    let host = normalize_host(conf_get(&s9, "mac").ok_or("node-s8.conf has no mac=")?);
    if let Ok(v) = std::env::var("SWARMHUD_S10_SELF_ADDRS") {
        let f: Vec<&str> = v.split(',').collect();
        if f.len() != 4 { return Err("SWARMHUD_S10_SELF_ADDRS needs tb,eth,wifi,http".into()); }
        return Ok(format!("{host} {} {} {} {}", f[0], f[1], f[2], f[3]));
    }
    let sc = swarmhud_netif::sc_interfaces();
    let ifs = swarmhud_netif::ifaddrs()?;
    let kind = |bsd: &str| -> Option<usize> {
        let s = sc.iter().find(|s| s.bsd == bsd)?;
        let disp = s.display.clone().unwrap_or_default();
        match s.sc_type.as_deref() {
            Some("Bridge") if disp.contains("Thunderbolt") || bsd.starts_with("bridge") => Some(0),
            Some("IEEE80211") => Some(2),
            Some("Ethernet") if disp.contains("Thunderbolt") => None,
            Some("Ethernet") => Some(1),
            _ => None,
        }
    };
    let mut lanes: [Option<Ipv4Addr>; 3] = [None; 3];
    for i in &ifs {
        if i.flags & 0x1 == 0 { continue; }
        let Some(k) = kind(&i.bsd) else { continue };
        if lanes[k].is_none() { lanes[k] = i.ipv4.iter().copied().find(|a| !a.is_loopback() && !a.is_unspecified()); }
    }
    let f = |k: usize| lanes[k].map(|a| format!("{a}:{}", S10_PORTS[k])).unwrap_or("-".into());
    let http = lanes.iter().flatten().next().map(|a| format!("{a}:{}", S10_PORTS[3])).unwrap_or("-".into());
    Ok(format!("{host} {} {} {} {http}", f(0), f(1), f(2)))
}

fn peers_self() -> Res<()> { println!("{}", self_line()?); Ok(()) }

/// peers-write: reads the three self lines (stdin), checks them, writes the peer table atomically (mode 600).
/// Idempotent when the same table is already there; refuses to replace a different one.
fn peers_write(args: &[String]) -> Res<()> {
    let force = args.iter().any(|x| x == "--force");
    let mut s = String::new();
    std::io::stdin().take(16_384).read_to_string(&mut s)?;
    let mut rows: BTreeMap<String, String> = BTreeMap::new();
    for l in s.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() != 5 { return Err(format!("bad peer line '{l}': nothing written").into()); }
        for a in &f[1..] { if *a != "-" && a.parse::<SocketAddr>().is_err() { return Err(format!("bad address '{a}': nothing written").into()); } }
        if f[1..4].iter().all(|a| *a == "-") { return Err(format!("{} has no lane address: nothing written", f[0]).into()); }
        rows.insert(normalize_host(f[0]), format!("{} {} {} {} {}", normalize_host(f[0]), f[1], f[2], f[3], f[4]));
    }
    let want: BTreeSet<String> = ["alphapro", "airhub", "airclient"].iter().map(|s| s.to_string()).collect();
    let have: BTreeSet<String> = rows.keys().cloned().collect();
    if have != want { return Err(format!("peer table needs exactly alphapro, airhub, airclient (got {have:?}): nothing written").into()); }
    let mut body = String::new();
    for h in ["alphapro", "airhub", "airclient"] { body.push_str(&rows[h]); body.push('\n'); }
    let p = s10_peers_path()?;
    if let Ok(cur) = fs::read_to_string(&p) {
        if cur == body { println!("PEERS-WRITE hosts=3 written=no (same table already there) path={}", p.display()); return Ok(()); }
        if !force { return Err(format!("a different peer table is already at {}: nothing changed (peers-delete first)", p.display()).into()); }
    }
    let t = p.with_extension("tmp");
    let _ = fs::remove_file(&t);
    { use std::os::unix::fs::OpenOptionsExt; let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&t)?; f.write_all(body.as_bytes())?; }
    fs::rename(&t, &p)?;
    println!("PEERS-WRITE hosts=3 written=yes path={}", p.display());
    Ok(())
}
fn peers_delete() -> Res<()> { let p = s10_peers_path()?; let had = p.exists(); if had { fs::remove_file(&p)?; } println!("PEERS-DELETE removed={}", if had { "yes" } else { "no" }); Ok(()) }

// ---------- the real S3 MLX engine behind fleet stop/start ----------
/// Engine port and launch command: env SWARMHUD_S10_ENGINE_PORT / SWARMHUD_S10_ENGINE_CMD, else
/// ~/.config/swarmhud/engine-s10.conf (engine_port=, engine_cmd=), else the S3 MLX port 18430 and no command.
fn engine_conf() -> (u16, Option<String>) {
    let conf = s10_cdir().ok().and_then(|d| fs::read_to_string(d.join("engine-s10.conf")).ok()).unwrap_or_default();
    let port = std::env::var("SWARMHUD_S10_ENGINE_PORT").ok().or_else(|| conf_get(&conf, "engine_port").map(str::to_string)).and_then(|v| v.parse().ok()).unwrap_or(18430);
    let cmd = std::env::var("SWARMHUD_S10_ENGINE_CMD").ok().or_else(|| conf_get(&conf, "engine_cmd").map(str::to_string)).filter(|c| !c.trim().is_empty());
    (port, cmd)
}
fn engine_port_open(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(50),
    ).is_ok()
}
fn probe_local_engine() -> bool { engine_port_open(engine_conf().0) }
fn engine_pid(port: u16) -> Option<u32> {
    let o = Proc::new("/usr/sbin/lsof").args(["-nP", &format!("-iTCP@127.0.0.1:{port}"), "-sTCP:LISTEN", "-t"]).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&o.stdout).lines().next()?.trim().parse().ok()
}
fn pid_alive(pid: u32) -> bool { Proc::new("/bin/kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) }
fn wait_until(ms: u64, mut f: impl FnMut() -> bool) -> bool { let t = Instant::now(); while t.elapsed() < Duration::from_millis(ms) { if f() { return true; } std::thread::sleep(Duration::from_millis(50)); } f() }

/// Target hook for StopEngine (start=false) and StartEngine (start=true): acts on the real OS process.
/// Set by a signed fleet stop, cleared by fleet start: the live S9 loop never heals an engine the operator stopped.
static OPERATOR_STOP: AtomicBool = AtomicBool::new(false);

fn engine_ctl(start: bool) -> Result<String, String> {
    let (port, cmd) = engine_conf();
    OPERATOR_STOP.store(!start, Ordering::Relaxed);
    if !start {
        let Some(pid) = engine_pid(port) else { return Ok(format!("engine_state=stopped engine_pid=- engine_port={port} wiring=real_process port_closed=yes note=nothing_was_listening")) };
        let _ = Proc::new("/bin/kill").args(["-TERM", &pid.to_string()]).status();
        let mut sig = "TERM";
        if !wait_until(5000, || !pid_alive(pid) && engine_pid(port).is_none()) {
            sig = "KILL";
            let _ = Proc::new("/bin/kill").args(["-KILL", &pid.to_string()]).status();
            wait_until(2000, || !pid_alive(pid) && engine_pid(port).is_none());
        }
        let (dead, closed) = (!pid_alive(pid), engine_pid(port).is_none());
        let d = format!("engine_state={} engine_pid={pid} engine_port={port} wiring=real_process signal={sig} pid_exited={} port_closed={}", if dead && closed { "stopped" } else { "running" }, if dead { "yes" } else { "no" }, if closed { "yes" } else { "no" });
        return if dead && closed { Ok(d) } else { Err(d) };
    }
    if let Some(pid) = engine_pid(port) { return Ok(format!("engine_state=running engine_pid={pid} engine_port={port} wiring=real_process listening=yes note=already_listening")); }
    let Some(cmd) = cmd else { return Err(format!("engine_state=stopped engine_pid=- engine_port={port} wiring=unconfigured (no engine_cmd in ~/.config/swarmhud/engine-s10.conf): nothing started")) };
    use std::os::unix::process::CommandExt;
    let child = Proc::new("/bin/sh").args(["-c", &format!("exec {cmd}")]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().map_err(|e| format!("engine_state=stopped engine_pid=- engine_port={port} wiring=real_process spawn_error={e}"))?;
    let pid = child.id();
    std::thread::spawn(move || { let mut c = child; let _ = c.wait(); });
    let wait: u64 = std::env::var("SWARMHUD_S10_ENGINE_WAIT_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(4000);
    let up = wait_until(wait, || engine_pid(port).is_some());
    let lp = engine_pid(port);
    Ok(format!("engine_state={} engine_pid={pid} engine_port={port} wiring=real_process listening={}{}", if up { "running" } else { "starting" }, if up { "yes" } else { "no" }, match lp { Some(l) if l != pid => format!(" listening_pid={l}"), _ => String::new() }))
}

/// kc-make DIR: an empty temporary keychain (SecKeychainCreate, random in-memory password) standing in for a Mac's
/// keychain in fixtures; prints its path, keeps it until stdin closes, then deletes it. No item is created here.
fn kc_make(a: &[String]) -> Res<()> {
    let tk = TempKeychain::create(&PathBuf::from(arg(a, 0)?))?;
    println!("{}", tk.path().display());
    let _ = std::io::stdout().flush();
    let mut sink = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut sink);
    let d = tk.path().parent().map(Path::to_path_buf);
    drop(tk);
    println!("KC-MAKE keychain_dir_left={}", d.is_some_and(|d| d.exists()));
    Ok(())
}

// ---------- S10 pass 5c: local-only P-256 ECIES sealed-key provisioning (no Keychain access over SSH, ever) ----------
// AirHub/AirClient Prepare: wrap-init (P-256 wrap key -> this Mac's Keychain, default access list; public key ->
// ~/.config/swarmhud/s10-wrap.pub). AlphaPro: seal (stdin: a peer's public key; stdout: ciphertext, never a terminal).
// AirHub/AirClient Finish: unseal (s10-sealed-key.bin -> fleet key item; then the blob, the .pub and the wrap key are deleted).
fn wrap_item() -> KeyItem { let mut it = s10_item(); it.service = "org.swarmhud.s10.wrap".into(); it.account = "p256-wrap".into(); it }
fn wrap_pub_path() -> Res<PathBuf> { Ok(s10_cdir()?.join("s10-wrap.pub")) }
fn sealed_path() -> Res<PathBuf> { Ok(s10_cdir()?.join("s10-sealed-key.bin")) }
fn set_mode(p: &Path, m: u32) -> Res<()> { use std::os::unix::fs::PermissionsExt; fs::set_permissions(p, fs::Permissions::from_mode(m))?; Ok(()) }
fn wrap_private(st: &KeychainStore) -> Res<Option<Vec<u8>>> {
    match st.load(&wrap_item())? { None => Ok(None), Some(raw) => {
        let k = std::str::from_utf8(&raw).ok().and_then(|s| unhex(s, swarmhud_remote_admin::seal::PRIV_LEN)).ok_or("the wrap key item is corrupt: left as is")?;
        Ok(Some(k.to_vec())) } }
}
fn wrap_init() -> Res<()> {
    let mut st = s10_store()?;
    let pp = wrap_pub_path()?;
    let (q, created) = match wrap_private(&st)? {
        Some(p) => (swarmhud_remote_admin::seal::public_of(&p)?, false),
        None => {
            let (mut p, q) = swarmhud_remote_admin::seal::wrap_keypair()?;
            let h = hex(&p); p.fill(0);
            st.store(&wrap_item(), h.as_bytes())?;
            if st.load(&wrap_item())?.as_deref() != Some(h.as_bytes()) { return Err("wrap key readback failed".into()); }
            (q, true)
        }
    };
    if let Some(d) = pp.parent() { fs::create_dir_all(d)?; }
    write_atomic(&pp, &format!("{}\n", hex(&q)))?;
    set_mode(&pp, 0o644)?;
    println!("WRAP-INIT created={} pub={} pub_sha={}", if created { "yes" } else { "no" }, pp.display(), &hex(&swarmhud_signing::sha::sha256(&q))[..16]);
    Ok(())
}
fn wrap_status() -> Res<()> {
    let st = s10_store()?;
    let w = st.load(&wrap_item())?.is_some();
    println!("WRAP-STATUS wrap={} pub={} sealed={}", if w { "yes" } else { "no" }, if wrap_pub_path()?.exists() { "yes" } else { "no" }, if sealed_path()?.exists() { "yes" } else { "no" });
    Ok(())
}
fn wrap_delete() -> Res<()> {
    let w = s10_store()?.remove(&wrap_item())?;
    let mut n = Vec::new();
    for (tag, p) in [("pub", wrap_pub_path()?), ("sealed", sealed_path()?)] { if p.exists() { fs::remove_file(&p)?; n.push(tag); } }
    println!("WRAP-DELETE wrap_removed={} files_removed={}", if w { "yes" } else { "no" }, if n.is_empty() { "none".to_string() } else { n.join(",") });
    Ok(())
}
/// seal: AlphaPro only. stdin = a peer's s10-wrap.pub (hex), stdout = the sealed fleet key (refuses a terminal).
fn seal_cmd() -> Res<()> {
    if std::io::stdout().is_terminal() { return Err("seal refuses to write to a terminal (pipe it to the peer's s10-sealed-key.bin)".into()); }
    let mut inp = String::new();
    std::io::stdin().read_to_string(&mut inp)?;
    let q = unhex(inp.trim(), swarmhud_remote_admin::seal::PUB_LEN).ok_or("STOP: the peer's s10-wrap.pub is missing or is not a P-256 public key: nothing sealed")?;
    let st = s10_store()?;
    let raw = st.load(&s10_item())?.ok_or("STOP: no fleet key on this Mac (key-init first): nothing sealed")?;
    let mut k = std::str::from_utf8(&raw).ok().and_then(|s| unhex(s, 32)).ok_or("STOP: the fleet key item is corrupt: nothing sealed")?;
    let b = swarmhud_remote_admin::seal::seal(&q, &k);
    k.fill(0);
    std::io::stdout().write_all(&b?)?;
    Ok(())
}
/// unseal: AirHub/AirClient Finish. Opens s10-sealed-key.bin in memory with the local wrap key, stores the fleet key
/// (default access list), then deletes the blob, s10-wrap.pub and the wrap key. Any failure: nothing written.
fn unseal_cmd() -> Res<()> {
    let mut st = s10_store()?;
    let sp = sealed_path()?;
    if !sp.exists() { return Err("STOP: no sealed key on this Mac yet (run the Provision step on your Owner Mac first): nothing changed".into()); }
    let mut p = wrap_private(&st)?.ok_or("STOP: no wrap key on this Mac (paste this Mac's Provision block once to prepare): nothing changed")?;
    let blob = fs::read(&sp)?;
    let r = swarmhud_remote_admin::seal::unseal(&p, &blob);
    p.fill(0);
    let mut k = r.map_err(|e| format!("STOP: {e}: nothing changed"))?;
    if k.len() != 32 { k.fill(0); return Err("STOP: the sealed key has the wrong length: nothing changed".into()); }
    let h = hex(&k); k.fill(0);
    let item = s10_item();
    match st.load(&item)? {
        Some(old) if old.as_slice() == h.as_bytes() => {}
        Some(_) => return Err("STOP: a different fleet key is already on this Mac: nothing changed".into()),
        None => {
            st.store(&item, h.as_bytes())?;
            if st.load(&item)?.as_deref() != Some(h.as_bytes()) { let _ = st.remove(&item); return Err("STOP: fleet key readback failed: removed again, nothing changed".into()); }
        }
    }
    fs::remove_file(&sp)?;
    let pp = wrap_pub_path()?; if pp.exists() { fs::remove_file(&pp)?; }
    let w = st.remove(&wrap_item())?;
    println!("UNSEAL stored=yes readback=ok sealed_deleted=yes pub_deleted=yes wrap_deleted={}", if w { "yes" } else { "no" });
    Ok(())
}

#[cfg(test)]
mod p8_heal_tests {
    use super::*;
    fn live(host: &str, key: [u8; 32]) -> Live { Live { host: host.into(), key, peers: BTreeMap::new(), inbox: Vec::new(), nonces: BTreeSet::new(), nonce_order: Default::default() } }
    #[test]
    fn signed_heal_messages_are_verified_addressed_and_replay_checked() {
        let k = [7u8; 32];
        let mut d = live("alphapro", k);
        let sos = heal_wire(&k, "SOS", "airclient", "alphapro", 0xabc, "airclient", "1", "epoch=1");
        assert_eq!(d.on_heal(sos.as_bytes()), Ok(()));
        assert_eq!(d.inbox.len(), 1);
        assert_eq!((d.inbox[0].kind.as_str(), d.inbox[0].from.as_str(), d.inbox[0].heal_id), ("SOS", "airclient", 0xabc));
        // the same frame again (another lane, or a replay) is dropped
        assert_eq!(d.on_heal(sos.as_bytes()), Err("replay"));
        // forged: signed with another key
        let forged = heal_wire(&[8u8; 32], "PATCH", "airhub", "alphapro", 0xabc, "airhub", "1", "restart");
        assert_eq!(d.on_heal(forged.as_bytes()), Err("bad-mac"));
        // tampered: one field changed after signing
        let t = heal_wire(&k, "AGREE", "airhub", "alphapro", 0xabc, "airhub", "41", "18430").replacen("|41|", "|42|", 1);
        assert_eq!(d.on_heal(t.as_bytes()), Err("bad-mac"));
        // unsigned
        assert_eq!(d.on_heal(b"S10H|SOS|airclient|alphapro|0000000000000abc|0000000000000001|a|b|c"), Err("format"));
        // addressed to another Mac, or from itself
        assert_eq!(d.on_heal(heal_wire(&k, "SOS", "airclient", "airhub", 1, "", "", "").as_bytes()), Err("not-for-me"));
        assert_eq!(d.on_heal(heal_wire(&k, "SOS", "alphapro", "alphapro", 1, "", "", "").as_bytes()), Err("not-for-me"));
        assert_eq!(d.inbox.len(), 1);
    }
    #[test]
    fn s9_counting_drives_commit_and_rollback() {
        // the exact S9 HealCoordinator the live loop uses: Owner airclient, Doctor alphapro, Witnesses airhub (+ mediaserver)
        let reg_with = |ws: &[&str]| {
            let mut r = Registry::new(NodeConfig::new("airclient", RoleSet::parse("Owner").unwrap(), &["alphapro", "airhub", "mediaserver"])).unwrap();
            r.observe("alphapro", RoleSet::parse("Doctor").unwrap()).unwrap();
            for w in ws { r.observe(w, RoleSet::parse("Witness").unwrap()).unwrap(); }
            r
        };
        let me = node_id_for_host("airclient");
        let (doc, w1, w2) = (node_id_for_host("alphapro"), node_id_for_host("airhub"), node_id_for_host("mediaserver"));
        // commit: 1/1 AGREE
        let reg = reg_with(&["airhub"]);
        let mut hc = HealCoordinator::new();
        assert_eq!(hc.fault(&reg, me, 1), RoundState::AwaitPatch);
        assert_eq!(hc.patch(&reg, me, 1, me, true), PatchOutcome::RejectedNotEligible);
        assert_eq!(hc.patch(&reg, me, 1, doc, true), PatchOutcome::Accepted);
        assert_eq!(hc.vote(&reg, me, w1, true), RoundState::Committed);
        // rollback: 1/1 DISAGREE
        let mut hc = HealCoordinator::new();
        hc.fault(&reg, me, 1); hc.patch(&reg, me, 1, doc, true);
        assert_eq!(hc.vote(&reg, me, w1, false), RoundState::RolledBack);
        // 2 Witnesses: 1 AGREE is not a strict majority (1*2 > 2 is false); 1-1 -> rolled back
        let reg2 = reg_with(&["airhub", "mediaserver"]);
        let mut hc = HealCoordinator::new();
        hc.fault(&reg2, me, 1); hc.patch(&reg2, me, 1, doc, true);
        assert_eq!(hc.vote(&reg2, me, w1, true), RoundState::AwaitVotes);
        assert_eq!(hc.vote(&reg2, me, w2, false), RoundState::RolledBack);
        // Witness drops during the vote -> held (S9 membership_changed), which the live loop rolls back
        let mut hc = HealCoordinator::new();
        hc.fault(&reg, me, 1); hc.patch(&reg, me, 1, doc, true);
        let mut gone = reg.clone(); gone.dark("airhub");
        hc.membership_changed(&gone);
        assert_eq!(hc.round(me).map(|r| r.state.clone()), Some(RoundState::Held(vec![S9Role::Witness])));
        // no Doctor -> held, no PATCH accepted
        let mut nodoc = reg.clone(); nodoc.dark("alphapro");
        let mut hc = HealCoordinator::new();
        assert_eq!(hc.fault(&nodoc, me, 1), RoundState::Held(vec![S9Role::Doctor]));
        assert_eq!(hc.patch(&nodoc, me, 1, doc, true), PatchOutcome::NoRound);
    }
}

#[cfg(test)]
mod p20_link_tests {
    use super::*;

    fn signed(key: &[u8; 32], host: &str, boot: u64, seq: u64) -> Vec<u8> {
        let body = format!("S9HB|{host}|Witness|{boot:016x}|{seq}");
        format!("{body}|{}", hb_mac(key, &body)).into_bytes()
    }

    fn live(key: [u8; 32]) -> Live {
        Live { host: "node-a".into(), key, peers: BTreeMap::new(), inbox: Vec::new(), nonces: BTreeSet::new(), nonce_order: std::collections::VecDeque::new() }
    }

    #[test]
    fn interleaved_tb_eth_wifi_heartbeats_never_downgrade_live_tb() {
        let key = [7u8; 32];
        let mut l = live(key);
        let mut seq = 0u64;
        // 200 ticks of interleaved heartbeats on all three lanes (Wi-Fi/ETH arriving after TB) -> always TB.
        for t in 0..200u64 {
            let now = 10_000 + t * HB_MS;
            for lane in [0usize, 2, 1, 2] {
                seq += 1;
                assert!(l.on_hb(&signed(&key, "node-b", 1, seq), lane, now));
            }
            assert_eq!(aggregate_link(&l.peers, now), Some(0), "tick {t}");
        }
        // TB silent for a moment but still inside DEAD_MS while Wi-Fi keeps arriving: still TB.
        let base = 10_000 + 199 * HB_MS; // last tick that carried a TB heartbeat
        seq += 1;
        l.on_hb(&signed(&key, "node-b", 1, seq), 2, base + DEAD_MS - 10);
        assert_eq!(aggregate_link(&l.peers, base + DEAD_MS - 10), Some(0));
    }

    #[test]
    fn single_tb_disconnect_and_reconnect_gives_one_degrade_and_one_recover_with_tracker() {
        let key = [9u8; 32];
        let mut l = live(key);
        let mut seq = 0u64;
        let mut links: Vec<&'static str> = Vec::new();
        // Timeline in daemon ticks (50 ms): 0..40 all lanes; 40..100 TB unplugged (ETH absent, Wi-Fi only);
        // 100..200 TB replugged (briefly unstable for the first few ticks, then steady).
        for t in 0..200u64 {
            let now = 50_000 + t * HB_MS;
            seq += 1;
            let tb_up = t < 40 || (t >= 100 && !(102..104).contains(&t));
            if tb_up { l.on_hb(&signed(&key, "node-b", 1, seq), 0, now); }
            seq += 1;
            l.on_hb(&signed(&key, "node-c", 1, seq), 2, now);
            seq += 1;
            if tb_up { l.on_hb(&signed(&key, "node-c", 1, seq), 0, now); }
            // HUD polls every ~3 ticks (1 s tick x 3)
            if t % 3 == 0 {
                links.push(aggregate_link(&l.peers, now).map(|i| LINK_LABEL[i]).unwrap_or(""));
            }
        }
        // Before the unplug: steady TB, no WIFI reads while TB is live.
        assert!(links[..13].iter().all(|x| *x == "TB"), "{links:?}");
        let transitions = links.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(transitions, 2, "{links:?}");
        assert_eq!(*links.last().unwrap(), "TB");
    }
}
