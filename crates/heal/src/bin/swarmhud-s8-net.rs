//! swarmhud-s8-net: the S7 tps_bar incident on three separate node processes over real IPv4 sockets on this host,
//! with real HMAC keys read from a test Keychain item set (SecItem) and real link failover at the socket layer.
//!
//!   run `<dir>` `<runs>` `<primary-ipv4>`  `<runs>` consecutive runs in `<dir>/run<N>/` (exit 0 = every check of every run passed)
//!   node `<dir>` `<id>` `<keychain>` `<swarm>` `<boot>` `<t0>` `<end>` `<primary-ipv4>`
//!
//! `<primary-ipv4>` is en5's address (primary en5, fallback lo0) or 127.0.0.1 (primary lo0a, fallback lo0b: two separate
//! socket sets on 127.0.0.1; used while the macOS Application Firewall holds inbound en5 flows of this unsigned binary).
//!   kc-probe `<dir>`                  create a temporary keychain, write/read/delete the 5 items, delete it; report the
//!                                   user keychain search list / default before, during and after
//!
//! Links (no Unix-domain switch, no relay process): every node binds one UDP socket per link and sends each frame
//! straight to the peer's socket (beacons to both peers). Each socket is connect(2)ed to exactly one peer socket,
//! so the kernel delivers only that peer's datagrams on it:
//!   ETH slot  = en5, UDP on the en5 IPv4 address (192.0.2.92 on BotMachine), primary
//!   WIFI slot = lo0, UDP on 127.0.0.1, fallback
//! The S5 selector ranks ETH above WIFI, so en5 is primary for every peer. Frames from any address that is not a
//! connected peer socket never reach a node. Nothing on any interface is configured: sockets are bound to existing addresses.
//! Traffic between two sockets on this host's own en5 address is looped back by the kernel (one host).
//!
//! Failover: when the Doctor is about to put the PATCH request on en5, it closes its en5 socket instead (the frame is
//! lost at the socket layer); its carrier goes down, the selector moves every peer to lo0 and the in-flight request is
//! resent byte for byte there. The Owner and Witness lose the Doctor's en5 beacons and fail over by timeout. 2.5 s
//! later the Doctor re-binds the same en5 address and port and the selector fails back after its hysteresis.
//!
//! Keys: the orchestrator creates a temporary keychain file (SecKeychainCreate, random in-memory password) inside the
//! run directory, writes the 5 swarm items with SecItemAdd naming that file, and every node process reads them with
//! SecItemCopyMatching naming that file (kSecMatchSearchList). No key file, no key on any argv or environment. At the
//! end the items are deleted (SecItemDelete) and the keychain file is deleted ("security delete-keychain `<path>`").
//! The search list and default keychain are never set by this program.
#![forbid(unsafe_code)]

use std::fs::{self, File};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use swarmhud_heal::status_http;
use swarmhud_heal::*;
use swarmhud_proto::net::BROADCAST;
use swarmhud_repair::repair_key;
use swarmhud_signing::keychain::{KeychainStore, TempKeychain};
use swarmhud_signing::keys::{forget, load_keys, os_random, provision};
use swarmhud_signing::SwarmKeys;
use swarmhud_transport::multilink::{rank, LinkPolicy, MultiLinkNode, Out as Frame};
use swarmhud_transport::node::{NodeConfig, SwarmNode};
use swarmhud_transport::simkit::{Kids, Res};
use swarmhud_transport::switch::epoch_ms;
use swarmhud_transport::LinkKind;

/// Slot kinds of the two real links: primary (ETH slot) and fallback (WIFI slot).
const KINDS: [LinkKind; 2] = [LinkKind::Ethernet, LinkKind::WiFi];

/// Names of the two links for a primary address: en5 + lo0, or (primary on loopback) lo0a + lo0b.
fn link_names(ip: Ipv4Addr) -> [&'static str; 2] { if ip.is_loopback() { ["lo0a", "lo0b"] } else { ["en5", "lo0"] } }
fn links(ip: Ipv4Addr) -> [(LinkKind, &'static str); 2] { let n = link_names(ip); [(KINDS[0], n[0]), (KINDS[1], n[1])] }
const SELFTEST_AT: u64 = 1000;
const THINK_MS: u64 = 1200;
const RESTORE_MS: u64 = 2500;
const END_MS: u64 = 9000;
const LEAD_MS: u64 = 2500;
/// lo0 carrier comes up this long after en5.
const LO_UP_MS: u64 = 300;

/// The CLI help (--help on stdout; after a usage error on stderr with exit code 2).
fn usage() -> String {
    "usage: swarmhud-s8-net run <dir> <runs> <primary-ipv4>   (127.0.0.1: lo0a + lo0b; en5 address: en5 + lo0)\n       swarmhud-s8-net kc-probe <dir>   (temporary keychain round trip + search list check)\n  internal, spawned by run: node <dir> <id> <keychain> <swarm> <boot-hex> <t0> <end> <primary-ipv4>".to_string()
}

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().collect();
    let rest = if a.len() > 2 { &a[2..] } else { &[] };
    let r = match a.get(1).map(String::as_str) {
        Some("run") => run(rest),
        Some("node") => node(rest),
        Some("kc-probe") => kc_probe(rest),
        Some("s9-run") => swarmhud_heal::s9net::run_main(rest).map_err(|e| e.to_string().into()),
        Some("s9-node") => swarmhud_heal::s9net::node_main(rest).map_err(|e| e.to_string().into()),
        Some("-h" | "--help" | "help") => { println!("{}", usage()); return ExitCode::SUCCESS; }
        Some(c) => { eprintln!("swarmhud-s8-net: unknown command '{c}'\n{}", usage()); return ExitCode::from(2); }
        None => { eprintln!("{}", usage()); return ExitCode::from(2); }
    };
    match r { Ok(()) => ExitCode::SUCCESS, Err(e) => { eprintln!("swarmhud-s8-net: {e}"); ExitCode::FAILURE } }
}

fn arg(a: &[String], i: usize) -> Res<&str> { a.get(i).map(String::as_str).ok_or_else(|| format!("missing argument {} (see --help)", i + 1).into()) }
fn random_u64() -> Res<u64> { let mut b = [0u8; 8]; os_random(&mut b)?; Ok(u64::from_be_bytes(b)) }
fn rel(t0: u64) -> u64 { epoch_ms().saturating_sub(t0) }
fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1e3 }

/// Read-only: the user keychain search list and default keychain, as the security tool prints them.
fn keychain_view() -> String {
    let q = |args: &[&str]| std::process::Command::new("/usr/bin/security").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_else(|e| format!("error {e}"));
    format!("search:{}default:{}", q(&["list-keychains", "-d", "user"]), q(&["default-keychain", "-d", "user"]))
}

/// Primary link address: an existing interface address (en5's IPv4), or 127.0.0.1 for the loopback-only run.
fn primary_ip(s: &str) -> Res<Ipv4Addr> {
    let ip: Ipv4Addr = s.parse()?;
    if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || (ip.is_loopback() && ip != Ipv4Addr::LOCALHOST) { return Err("primary address must be an interface address or 127.0.0.1".into()); }
    Ok(ip)
}

fn kc_probe(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    fs::create_dir_all(&dir)?;
    let before = keychain_view();
    let t = Instant::now();
    let (during, items, removed);
    {
        let tk = TempKeychain::create(&dir)?;
        during = keychain_view();
        let mut s = tk.store()?;
        let k = SwarmKeys::generate()?;
        provision(&mut s, 8_000_001, &k)?;
        items = if load_keys(&s, 8_000_001)? == k { 5 } else { 0 };
        removed = forget(&mut s, 8_000_001)?;
    }
    let after = keychain_view();
    let left = fs::read_dir(&dir)?.count();
    println!("KC-PROBE items_written_read={items} items_deleted={removed} keychain_dirs_left={left} ms={:.1}", ms(t));
    println!("KC-PROBE search_list_unchanged_during={} after={}", if during == before { "yes" } else { "no" }, if after == before { "yes" } else { "no" });
    if during != before { println!("KC-PROBE before:\n{before}KC-PROBE during:\n{during}"); }
    if during == before && after == before && items == 5 && removed == 5 && left == 0 { Ok(()) } else { Err("keychain probe failed".into()) }
}

fn run(a: &[String]) -> Res<()> {
    let root = PathBuf::from(arg(a, 0)?);
    let runs: u32 = arg(a, 1)?.parse()?;
    let ip = primary_ip(arg(a, 2)?)?;
    fs::create_dir_all(&root)?;
    let mut summary = String::new();
    let mut failed = 0;
    for n in 1..=runs {
        let dir = root.join(format!("run{n}"));
        if dir.exists() { fs::remove_dir_all(&dir)?; }
        fs::create_dir_all(&dir)?;
        let w = Instant::now();
        let (lines, f) = match one_run(&dir, ip) { Ok(c) => c, Err(e) => (vec![format!("FAIL run {n}: {e}")], 1) };
        failed += f;
        let head = format!("== run {n}: {} ({} checks, {} failed, {:.1} s)", if f == 0 { "PASS" } else { "FAIL" }, lines.iter().filter(|l| l.starts_with("PASS") || l.starts_with("FAIL")).count(), f, w.elapsed().as_secs_f64());
        println!("{head}");
        for l in &lines { println!("  {l}"); }
        summary.push_str(&head); summary.push('\n');
        for l in &lines { summary.push_str("  "); summary.push_str(l); summary.push('\n'); }
    }
    let last = format!("S8_NET {} runs={runs} failed_checks={failed}", if failed == 0 { "PASS" } else { "FAIL" });
    println!("{last}");
    summary.push_str(&last); summary.push('\n');
    fs::write(root.join("summary.txt"), summary)?;
    if failed == 0 { Ok(()) } else { Err(format!("{failed} checks failed").into()) }
}

struct Polled { gets: u64, changes: u64, not_found_ok: bool, port: u16, verified_at: Option<u64> }

fn poll_status(dir: &Path, t0: u64, stop: Arc<AtomicBool>) -> Polled {
    let mut out = Polled { gets: 0, changes: 0, not_found_ok: false, port: 0, verified_at: None };
    let mut tl = File::create(dir.join("status_timeline.txt")).ok();
    let mut last = String::new();
    let mut probed = false;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
        if out.port == 0 { out.port = fs::read_to_string(dir.join("node02.port")).ok().and_then(|p| p.trim().parse().ok()).unwrap_or(0); continue; }
        let Ok((code, body)) = status_http::get(out.port, "/swarm/status") else { continue };
        out.gets += 1;
        if code == 200 && body != last {
            out.changes += 1;
            if out.verified_at.is_none() && body.contains(r#""verify":{"state":"VERIFIED""#) { out.verified_at = Some(rel(t0)); }
            if let Some(f) = tl.as_mut() { let _ = writeln!(f, "{} {}", rel(t0), body); }
            let _ = fs::write(dir.join("status.json"), format!("{body}\n"));
            last = body;
        }
        if !probed { probed = true; out.not_found_ok = matches!(status_http::get(out.port, "/swarm/fault"), Ok((404, _))); }
    }
    out
}

fn sockets_of(pids: &[u32]) -> String {
    let list = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    std::process::Command::new("/usr/sbin/lsof").args(["-nP", "-a", "-p", &list, "-i4"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default()
}

fn one_run(dir: &Path, ip: Ipv4Addr) -> Res<(Vec<String>, usize)> {
    let wall = Instant::now();
    let mut timing: Vec<(String, String)> = Vec::new();
    let view0 = keychain_view();
    let t = Instant::now();
    let tk = TempKeychain::create(dir)?;
    timing.push(("kc_create_ms".into(), format!("{:.1}", ms(t))));
    let view_created = keychain_view();
    let mut swarm = 0u32;
    while swarm == 0 { swarm = (random_u64()? & 0x7fff_ffff) as u32; }
    let keys = SwarmKeys::generate()?;
    let mut store = tk.store()?;
    let t = Instant::now();
    provision(&mut store, swarm, &keys)?;
    timing.push(("secitem_add_ms".into(), format!("{:.1}", ms(t))));
    let t = Instant::now();
    let readback = load_keys(&store, swarm)? == keys;
    timing.push(("secitem_readback_ms".into(), format!("{:.1}", ms(t))));
    let mut boots = [0u64; 3];
    while boots.contains(&0) || boots[0] == boots[1] || boots[1] == boots[2] || boots[0] == boots[2] { for b in boots.iter_mut() { *b = random_u64()?; } }
    let t0 = epoch_ms() + LEAD_MS;
    let kc = tk.path().display().to_string();
    let p = |x: &Path| x.display().to_string();
    let mut kids = Kids::default();
    let spawn_t = Instant::now();
    for id in 1..=3u8 {
        kids.spawn(dir, &format!("node{id:02}"), &["node".into(), p(dir), id.to_string(), kc.clone(), swarm.to_string(), format!("{:016x}", boots[usize::from(id - 1)]), t0.to_string(), END_MS.to_string(), ip.to_string()])?;
    }
    // Peer table: every node publishes its two bound ports; the orchestrator writes peers.txt once all three exist.
    let ports = |id: u8| fs::read_to_string(dir.join(format!("node{id:02}.ports"))).ok();
    while (1..=3).any(|i| ports(i).is_none()) {
        if spawn_t.elapsed() > Duration::from_millis(LEAD_MS - 300) { return Err("nodes did not publish their ports (keychain read or bind failed)".into()); }
        std::thread::sleep(Duration::from_millis(5));
    }
    timing.push(("nodes_keys_loaded_and_bound_ms".into(), format!("{:.1}", ms(spawn_t))));
    let mut table = String::new();
    for id in 1..=3u8 { for l in ports(id).unwrap_or_default().lines() { table.push_str(&format!("{id} {l}\n")); } }
    let tmp = dir.join("peers.tmp");
    fs::write(&tmp, &table)?;
    fs::rename(&tmp, dir.join("peers.txt"))?;
    let pids: Vec<u32> = kids.0.iter().map(|(_, c)| c.id()).collect();
    let stop = Arc::new(AtomicBool::new(false));
    let poll = { let (d, s) = (dir.to_path_buf(), stop.clone()); std::thread::spawn(move || poll_status(&d, t0, s)) };
    // Socket proof while the exchange runs (lsof, read-only), taken just after t0 + the first heartbeats.
    while epoch_ms() < t0 + 600 { std::thread::sleep(Duration::from_millis(20)); }
    fs::write(dir.join("sockets.txt"), sockets_of(&pids))?;
    let view_running = keychain_view();
    let codes = kids.wait_all(Instant::now() + Duration::from_millis(t0.saturating_sub(epoch_ms()) + END_MS + 10_000));
    stop.store(true, Ordering::Relaxed);
    let polled = poll.join().map_err(|_| "poll thread")?;
    drop(kids);
    let t = Instant::now();
    let deleted = forget(&mut store, swarm)?;
    let after_delete = load_keys(&store, swarm).is_err();
    drop(store);
    let kc_dir = tk.path().parent().map(Path::to_path_buf);
    drop(tk);
    timing.push(("secitem_delete_and_keychain_delete_ms".into(), format!("{:.1}", ms(t))));
    let kc_gone = kc_dir.is_some_and(|d| !d.exists());
    let view_end = keychain_view();
    let codes = codes?;
    let mut kcl = format!("swarm_service=org.swarmhud.swarm.{swarm} keychain={kc}\nitems_added=5 readback_equal={readback} items_deleted={deleted} items_absent_after_delete={after_delete} keychain_file_deleted={kc_gone}\n");
    for (n, v) in [("created", &view_created), ("running", &view_running), ("end", &view_end)] { kcl.push_str(&format!("search_list_and_default_unchanged_{n}={}\n", if *v == view0 { "yes" } else { "no" })); }
    fs::write(dir.join("keychain_proof.txt"), &kcl)?;
    let mut r = check(dir, &codes, polled, ip, &timing)?;
    let mut c = Checks { lines: Vec::new(), failed: 0 };
    c.c(readback, "orchestrator wrote 5 swarm items with SecItemAdd into the temporary keychain file and read them back");
    c.c(deleted == 5 && after_delete && kc_gone, format!("teardown: {deleted} items deleted (SecItemDelete), temporary keychain file and folder deleted"));
    c.c([&view_created, &view_running, &view_end].iter().all(|v| **v == view0), "user keychain search list and default keychain identical at create, while running and after teardown");
    r.0.splice(0..0, c.lines);
    r.1 += c.failed;
    r.0.push(format!("WALL total_ms={:.0}", ms(wall)));
    Ok(r)
}

struct Checks { lines: Vec<String>, failed: usize }
impl Checks {
    fn c(&mut self, ok: bool, what: impl Into<String>) { if !ok { self.failed += 1; } self.lines.push(format!("{} {}", if ok { "PASS" } else { "FAIL" }, what.into())); }
}
fn rd(dir: &Path, f: &str) -> String { fs::read_to_string(dir.join(f)).unwrap_or_default() }
fn has(t: &str, n: &str) -> bool { t.contains(n) }
fn count(t: &str, n: &str) -> usize { t.lines().filter(|l| l.contains(n)).count() }
fn at(t: &str, n: &str) -> Option<u64> { t.lines().find(|l| l.contains(n)).and_then(|l| l.split_whitespace().next()?.parse().ok()) }
fn d(a: Option<u64>, b: Option<u64>) -> String { match (a, b) { (Some(a), Some(b)) if b >= a => format!("{}", b - a), _ => "?".into() } }

fn check(dir: &Path, codes: &[(String, Option<i32>)], p: Polled, ip: Ipv4Addr, timing: &[(String, String)]) -> Res<(Vec<String>, usize)> {
    let (o, dr, w) = (rd(dir, "node03.s8"), rd(dir, "node01.s8"), rd(dir, "node02.s8"));
    let (oe, de, we) = (rd(dir, "node03.events"), rd(dir, "node01.events"), rd(dir, "node02.events"));
    let st = rd(dir, "status.json");
    let socks = rd(dir, "sockets.txt");
    let mut c = Checks { lines: Vec::new(), failed: 0 };
    c.c(codes.iter().all(|(_, k)| *k == Some(0)), format!("3 node processes exited 0: {:?}", codes.iter().map(|(n, k)| format!("{n}={}", k.map(|k| k.to_string()).unwrap_or("-".into()))).collect::<Vec<_>>()));
    c.c((1..=3).all(|i| has(&rd(dir, &format!("node{i:02}.s8")), "S8 KEYS source=SecItemCopyMatching")), "every node read its 5 swarm keys from the temporary keychain with SecItemCopyMatching (no key file, no argv)");
    let [pn, fname] = link_names(ip);
    let mut names: Vec<String> = socks.lines().skip(1).filter_map(|l| { let v: Vec<&str> = l.split_whitespace().collect(); (v.len() > 8).then(|| format!("{} {}", v[1], v[7..].join(" "))) }).collect();
    names.sort();
    names.dedup();
    let socks = names.join("\n");
    fs::write(dir.join("sockets_unique.txt"), format!("{socks}\n"))?;
    let udp_conn = |a: &str| names.iter().filter(|n| n.contains(&format!("UDP {a}:")) && n.contains(&format!("->{a}:"))).count();
    let ok_socks = if ip.is_loopback() { udp_conn("127.0.0.1") == 12 } else { udp_conn(&ip.to_string()) == 6 && udp_conn("127.0.0.1") == 6 };
    c.c(ok_socks && count(&socks, "TCP 127.0.0.1:") == 1 && has(&socks, "(LISTEN)") && names.len() == 13,
        format!("lsof: 12 connected UDP sockets (6 {pn} on {ip}, 6 {fname} on 127.0.0.1; one per node and peer), Witness TCP listener on 127.0.0.1 only"));
    c.c(!socks.lines().any(|l| l.contains("LISTEN") && !l.contains("127.0.0.1:")), "no listener on any non-loopback address");
    c.c(has(&o, "S7 SELFTEST bank=A gen=1 forward=26/2501 reverse=26/2501 failed=2475"), "owner self-test of the factory image: 2475/2501 failed");
    c.c(has(&o, "kind=sos link=ETH") || o.lines().any(|l| l.contains("text=\"SOS tps_bar\"") && l.contains("link=ETH")), format!("signed SOS sent over {pn} (ETH slot, primary)"));
    c.c(has(&dr, "S7 SOS verified from=3 fail=2475/2501 bank=A gen=1") && has(&dr, "src=x/2500*100 vectors=5"), "doctor verified the signed SOS (source + 5 vectors)");
    let cut = at(&dr, "S8 CUT primary=");
    let sw = de.lines().find(|l| l.contains("SWITCH peer=3 from=ETH to=WIFI reason=Carrier")).and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
    c.c(cut.is_some(), format!("doctor closed its {pn} UDP sockets instead of sending the PATCH request (frame lost at the socket layer)"));
    c.c(sw.is_some() && cut.zip(sw).is_some_and(|(a, b)| b >= a && b - a <= 100), format!("doctor selector {pn}->{fname} for the owner {} ms after the cut (carrier bound 100 ms)", d(cut, sw)));
    c.c(has(&de, "RESEND dst=3 on=WIFI"), format!("in-flight PATCH request resent byte for byte on {fname}"));
    c.c(oe.lines().any(|l| l.contains("SWITCH peer=1 from=ETH to=WIFI")) && we.lines().any(|l| l.contains("SWITCH peer=1 from=ETH to=WIFI")), format!("owner and witness failed over to {fname} for the doctor ({pn} beacons stopped)"));
    c.c(count(&oe, "DELIVER src=1 kind=note") == 1 && oe.lines().any(|l| l.contains("DELIVER src=1 kind=note") && l.contains("link=WIFI")), format!("PATCH delivered exactly once to the owner, over {fname}"));
    c.c(has(&dr, "FINAL doctor sos_seen=1 patches=1"), "doctor saw exactly one SOS and sent exactly one patch");
    c.c(has(&o, "INSTALL bank=A->B gen=1->2") && has(&o, "forward=2501/2501 reverse=2501/2501"), "owner S6 swap A->B gen 1->2 after 2501+2501 vectors");
    c.c(has(&o, "FINAL owner state=Healed bank=B gen=2 crc=addd3577") && has(&o, "installs=1 refusals=0 rollbacks=0"), "owner healed: bank B gen 2 crc32 addd3577, exactly one install");
    c.c(has(&w, "VERIFY AGREE gen=2 crc=addd3577 forward=2501 reverse=2501"), "witness re-ran 2501+2501 vectors independently: AGREE");
    c.c(has(&st, r#""verify":{"state":"VERIFIED","owner":3,"slot":"tps_bar","bank":"B","gen":2,"crc32":"addd3577""#), "GET /swarm/status (127.0.0.1) reports VERIFIED bank B gen 2 crc addd3577");
    c.c(p.port > 0 && p.gets > 0 && p.not_found_ok, format!("GET /swarm/status on 127.0.0.1:{} answered {} times ({} distinct bodies); GET /swarm/fault -> 404", p.port, p.gets, p.changes));
    c.c(has(&dr, "RESULT from=3 state=HEALED"), "doctor got the signed RESULT HEALED");
    let restore = at(&dr, "S8 RESTORE primary=");
    let fb = de.lines().find(|l| l.contains("from=WIFI to=ETH reason=Failback")).and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
    c.c(restore.is_some() && fb.is_some(), format!("doctor re-bound {pn} at {} ms; failback to {pn} after hysteresis {} ms later", restore.map(|v| v.to_string()).unwrap_or("-".into()), d(restore, fb)));
    c.c(![&o, &dr, &w, &st].iter().any(|t| has(t, "witness-witness-")), "no witness-witness- text anywhere");
    let tt = |x: &str, n: &str| at(x, n);
    let marks = [("selftest", tt(&o, "S7 SELFTEST")), ("sos_tx", tt(&o, "text=\"SOS tps_bar\"")), ("sos_verified", tt(&dr, "S7 SOS verified")),
        ("patch_cut_primary", cut), ("failover_fallback", sw), ("patch_rx", tt(&o, "S7 PATCH received")), ("install", tt(&o, "S7 INSTALL")),
        ("witness_tx", tt(&o, "text=\"CLAIM bank")), ("verify", tt(&w, "S7 VERIFY")), ("verdict_rx", tt(&o, "S7 HEALED")), ("status_verified", p.verified_at),
        ("result_rx", dr.lines().rfind(|l| l.contains("S7 RESULT from=3")).and_then(|l| l.split_whitespace().next()?.parse().ok())), ("primary_restore", restore), ("failback_primary", fb)];
    let tl: Vec<String> = marks.iter().map(|(n, v)| format!("{n}={}", v.map(|v| v.to_string()).unwrap_or("-".into()))).collect();
    c.lines.push(format!("SETUP {}", timing.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")));
    c.lines.push(format!("TIMES(ms after t0) {}", tl.join(" ")));
    for i in 1..=3 { if let Some(l) = rd(dir, &format!("node{i:02}.events")).lines().rfind(|l| l.contains("STATS")) { c.lines.push(format!("node{i:02} {}", l.split_once(' ').map(|x| x.1).unwrap_or(l))); } }
    Ok((c.lines, c.failed))
}

enum Ev { Frame(LinkKind, Vec<u8>) }

/// One connected UDP socket to one peer on one link (connect(2): the kernel only delivers that peer's datagrams).
struct PeerSock { peer: u8, sock: UdpSocket, stop: Arc<AtomicBool>, local: SocketAddr, remote: SocketAddr }

/// Bind one UDP socket per peer on ip (port 0 the first time, the same port on restore).
fn bind_link(ip: IpAddr, id: u8, ports: &[(u8, u16)]) -> std::io::Result<Vec<(u8, UdpSocket)>> {
    let mut v = Vec::new();
    for p in (1..=3u8).filter(|p| *p != id) {
        let port = ports.iter().find(|(q, _)| *q == p).map(|x| x.1).unwrap_or(0);
        v.push((p, UdpSocket::bind(SocketAddr::new(ip, port))?));
    }
    Ok(v)
}

/// Connect each socket to its peer's socket and start one receive thread per socket.
fn start_link(kind: LinkKind, socks: Vec<(u8, UdpSocket)>, remotes: &[Option<SocketAddr>; 4], tx: &mpsc::Sender<Ev>, end: Instant) -> std::io::Result<Vec<PeerSock>> {
    let mut out = Vec::new();
    for (peer, sock) in socks {
        let Some(remote) = remotes[usize::from(peer)] else { return Err(std::io::Error::other(format!("no address for peer {peer}"))) };
        sock.connect(remote)?;
        // Non-blocking: a send never waits (a datagram the kernel cannot take now is counted as a write failure).
        sock.set_nonblocking(true)?;
        let local = sock.local_addr()?;
        let r = sock.try_clone()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, tx) = (stop.clone(), tx.clone());
        std::thread::spawn(move || {
            let mut b = [0u8; 2048];
            while !s2.load(Ordering::Relaxed) && Instant::now() < end {
                match r.recv(&mut b) {
                    Ok(n) => { if tx.send(Ev::Frame(kind, b[..n].to_vec())).is_err() { return; } }
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        });
        out.push(PeerSock { peer, sock, stop, local, remote });
    }
    Ok(out)
}

struct Io { links: [Option<Vec<PeerSock>>; 3], remote: [[Option<SocketAddr>; 4]; 3], local: [Vec<(u8, u16)>; 3], s8: File, events: File, log: File, ne: usize, nl: usize, nf: usize,
    write_fail: u64, sent: [u64; 3], rx: [u64; 3], cut_armed: bool, cut_at: Option<u64>, extra: Vec<String>, primary: &'static str }

fn find(h: &[u8], n: &[u8]) -> bool { h.windows(n.len()).any(|w| w == n) }

impl Io {
    fn cut(&mut self, k: LinkKind, now: u64) {
        if let Some(l) = self.links[rank(k)].take() {
            let names: Vec<String> = l.iter().map(|p| { p.stop.store(true, Ordering::Relaxed); format!("{}->{}", p.local, p.remote) }).collect();
            self.extra.push(format!("{now} S8 CUT primary={} node=1 closed its primary UDP sockets {} (PATCH request frame dropped at the socket layer, OS interface untouched)", self.primary, names.join(",")));
        }
    }
    fn put(&mut self, ml: &mut MultiLinkNode, outs: Vec<Frame>, now: u64) {
        for (k, f) in outs {
            let i = rank(k);
            if self.cut_armed && k == LinkKind::Ethernet && f.get(5) == Some(&OWNER) && find(&f, br#""kind":"note""#) {
                self.cut_armed = false;
                self.cut_at = Some(now);
                self.cut(k, now);
                let more = ml.carrier(k, false, now);
                self.put(ml, more, now);
                continue;
            }
            let Some(l) = self.links[i].as_ref() else {
                self.write_fail += 1;
                continue;
            };
            let bc = f.len() >= 6 && f[..6] == BROADCAST;
            for p in l.iter().filter(|p| bc || f.get(5) == Some(&p.peer)) {
                if p.sock.send(&f).is_ok() { self.sent[i] += 1; } else { self.write_fail += 1; }
            }
        }
    }
    fn flush(&mut self, ep: &mut Endpoint) -> Res<()> {
        ep.log.append(&mut self.extra);
        for l in &ep.log[self.nf..] { writeln!(self.s8, "{l}")?; }
        for l in &ep.ml.node.events[self.ne..] { writeln!(self.events, "{l}")?; }
        for l in &ep.ml.node.log[self.nl..] { writeln!(self.log, "{l}")?; }
        self.nf = ep.log.len(); self.ne = ep.ml.node.events.len(); self.nl = ep.ml.node.log.len();
        Ok(())
    }
}

fn node(a: &[String]) -> Res<()> {
    let dir = PathBuf::from(arg(a, 0)?);
    let id: u8 = arg(a, 1)?.parse()?;
    let kc = PathBuf::from(arg(a, 2)?);
    let swarm: u32 = arg(a, 3)?.parse()?;
    let boot = u64::from_str_radix(arg(a, 4)?, 16)?;
    let t0: u64 = arg(a, 5)?.parse()?;
    let end: u64 = arg(a, 6)?.parse()?;
    let ip = primary_ip(arg(a, 7)?)?;
    let f = |ext: &str| File::create(dir.join(format!("node{id:02}.{ext}")));
    let mut io = Io { links: [None, None, None], remote: [[None; 4]; 3], local: Default::default(), s8: f("s8")?, events: f("events")?, log: f("log")?, ne: 0, nl: 0, nf: 0,
        write_fail: 0, sent: [0; 3], rx: [0; 3], cut_armed: id == DOCTOR, cut_at: None, extra: Vec::new(), primary: link_names(ip)[0] };
    // Keys: SecItemCopyMatching on the named temporary keychain file only.
    let t = Instant::now();
    let store = KeychainStore::isolated(kc.clone())?;
    let keys = load_keys(&store, swarm)?;
    let mut pre = vec![format!("0 S8 KEYS source=SecItemCopyMatching keychain={} service=org.swarmhud.swarm.{swarm} items=5 load_ms={:.1} lead_ms={}", kc.display(), ms(t), t0.saturating_sub(epoch_ms()))];
    drop(store);
    let key = repair_key(&keys);
    let wall_end = Instant::now() + Duration::from_millis((t0 + end).saturating_sub(epoch_ms()) + 200);
    let (tx, rx) = mpsc::channel();
    let addr_of = |k: LinkKind| -> IpAddr { if k == KINDS[0] { IpAddr::V4(ip) } else { IpAddr::V4(Ipv4Addr::LOCALHOST) } };
    let mut ports = String::new();
    let mut bound: Vec<(LinkKind, Vec<(u8, UdpSocket)>)> = Vec::new();
    let lk = links(ip);
    let names = link_names(ip);
    for (k, name) in lk {
        let socks = bind_link(addr_of(k), id, &[])?;
        for (p, s) in &socks { let a = s.local_addr()?; ports.push_str(&format!("{name} {p} {a}
")); io.local[rank(k)].push((*p, a.port())); }
        bound.push((k, socks));
    }
    let tmp = dir.join(format!("node{id:02}.ports.tmp"));
    fs::write(&tmp, &ports)?;
    fs::rename(&tmp, dir.join(format!("node{id:02}.ports")))?;
    let peers_file = dir.join("peers.txt");
    let w = Instant::now();
    while !peers_file.exists() { if w.elapsed() > Duration::from_secs(5) { return Err("no peers.txt".into()); } std::thread::sleep(Duration::from_millis(5)); }
    // peers.txt: "<node> <link> <for-peer> <addr>"; node j's socket for us on link L is our remote for (L, j).
    for line in fs::read_to_string(&peers_file)?.lines() {
        let v: Vec<&str> = line.split_whitespace().collect();
        let (Some(j), Some(name), Some(p), Some(sa)) = (v.first().and_then(|x| x.parse::<u8>().ok()), v.get(1), v.get(2).and_then(|x| x.parse::<u8>().ok()), v.get(3).and_then(|x| x.parse::<SocketAddr>().ok())) else { continue };
        let Some((k, _)) = lk.iter().find(|(_, n)| n == name) else { continue };
        if p == id && j != id && (1..=3).contains(&j) { io.remote[rank(*k)][usize::from(j)] = Some(sa); }
    }
    for (k, socks) in bound { let r = io.remote[rank(k)]; io.links[rank(k)] = Some(start_link(k, socks, &r, &tx, wall_end)?); }
    let desc = |i: usize| io.links[i].as_ref().map(|l| l.iter().map(|p| format!("{}->{}(node{:02})", p.local, p.remote, p.peer)).collect::<Vec<_>>().join(",")).unwrap_or_default();
    pre.push(format!("0 S8 LINKS ETH-slot={} udp [{}] WIFI-slot={} udp [{}] TB-slot=absent (connected UDP, one socket per peer)", names[0], desc(1), names[1], desc(2)));
    let policy = LinkPolicy::default();
    let ml = MultiLinkNode::new(SwarmNode::new(NodeConfig { id, mask: 7, boot, fault: id == OWNER }, keys), policy);
    let agent: Box<dyn Agent> = match id {
        DOCTOR => Box::new(Doctor::new(key, DoctorMode::Good, THINK_MS)),
        WITNESS => Box::new(Witness::new(key, 0)?),
        _ => Box::new(Owner::new(key, OwnerFaults::default(), SELFTEST_AT)?),
    };
    let mut ep = Endpoint::new(ml, agent);
    ep.log.append(&mut pre);
    ep.ml.node.ready(&format!("IPV4:{}+{}", names[0], names[1]));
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
    while epoch_ms() < t0 { std::thread::sleep(Duration::from_millis(2)); }
    // en5 carrier first, lo0 one heartbeat window later: every peer recovers onto en5 (primary) deterministically.
    let o = ep.ml.carrier(LinkKind::Ethernet, true, 0); io.put(&mut ep.ml, o, 0);
    let mut lo_up = false;
    let (mut next_beacon, mut next_tick, mut next_status) = (0u64, 0u64, 0u64);
    while rel(t0) < end {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(3)) {
            let now = rel(t0);
            match ev {
                Ev::Frame(k, fr) => {
                    if io.links[rank(k)].is_some() { io.rx[rank(k)] += 1; let o = ep.ml.on_frame(k, &fr, now); io.put(&mut ep.ml, o, now); }
                }
            }
        }
        let now = rel(t0);
        if !lo_up && now >= LO_UP_MS { lo_up = true; let o = ep.ml.carrier(LinkKind::WiFi, true, now); io.put(&mut ep.ml, o, now); }
        if let Some(c) = io.cut_at {
            if now >= c + RESTORE_MS {
                io.cut_at = None;
                let r = io.remote[1];
                match bind_link(IpAddr::V4(ip), id, &io.local[1]).and_then(|s| start_link(KINDS[0], s, &r, &tx, wall_end)) {
                    Ok(l) => {
                        io.extra.push(format!("{now} S8 RESTORE primary={} node={id} re-bound and re-connected UDP sockets {}", names[0], l.iter().map(|p| format!("{}->{}", p.local, p.remote)).collect::<Vec<_>>().join(",")));
                        io.links[1] = Some(l);
                        let o = ep.ml.carrier(LinkKind::Ethernet, true, now); io.put(&mut ep.ml, o, now);
                    }
                    Err(e) => io.extra.push(format!("{now} S8 RESTORE primary={} failed {e}", names[0])),
                }
            }
        }
        if now >= next_beacon { let o = ep.ml.beacon(); io.put(&mut ep.ml, o, now); next_beacon = now + policy.heartbeat_ms; }
        if now >= next_tick { let o = ep.ml.tick(now); io.put(&mut ep.ml, o, now); next_tick = now + 10; }
        let o = ep.step(now);
        io.put(&mut ep.ml, o, now);
        if id == WITNESS && now >= next_status {
            let peers = (1..=3u8).filter(|p| *p != id && ep.ml.node.peer_seen(*p)).count() as u32;
            if let (Some(j), Ok(mut b)) = (ep.agent.status_json(now, peers), body.lock()) { *b = j; }
            next_status = now + 50;
        }
        io.flush(&mut ep)?;
    }
    let now = rel(t0);
    let fin = final_line(&ep, now);
    ep.log.push(fin);
    let s = ep.ml.stats;
    ep.ml.node.events.push(format!("{now} STATS link_names={}+{} udp_tx_primary={} udp_tx_fallback={} udp_rx_primary={} udp_rx_fallback={} copies={} sent_eth={} sent_wifi={} unroutable={} resent_on_switch={} switches={} write_fail={} retries={} rpc_refused={}",
        names[0], names[1], io.sent[1], io.sent[2], io.rx[1], io.rx[2], s.copies, s.sent[1], s.sent[2], s.unroutable, s.resent_on_switch, ep.ml.sel.switches.len(), io.write_fail, ep.ml.node.stats.retries, ep.ml.node.stats.rpc_refused));
    io.flush(&mut ep)?;
    for l in io.links.iter_mut() { if let Some(l) = l.take() { for p in l { p.stop.store(true, Ordering::Relaxed); } } }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_address_and_link_names() {
        assert_eq!(link_names("192.0.2.92".parse().unwrap()), ["en5", "lo0"]);
        assert_eq!(link_names(Ipv4Addr::LOCALHOST), ["lo0a", "lo0b"]);
        assert!(primary_ip("192.0.2.92").is_ok() && primary_ip("127.0.0.1").is_ok());
        for bad in ["0.0.0.0", "127.0.0.2", "255.255.255.255", "224.0.0.1", "nope"] { assert!(primary_ip(bad).is_err(), "{bad}"); }
        assert_eq!(links(Ipv4Addr::LOCALHOST)[0].0, LinkKind::Ethernet);
        assert!(rank(KINDS[0]) < rank(KINDS[1]), "primary outranks fallback in the S5 selector");
    }
}
