//! S5b: live, read-only interface discovery on this host, and the link the S5 selector would choose.
//!
//!   swarmhud-discover                 one snapshot: every interface, its mapping, and the selector choice
//!   swarmhud-discover --watch SECS    poll once a second for SECS seconds and print carrier changes as LINK events
//!
//! Read-only: getifaddrs, SystemConfiguration getters, SCDynamicStore reads and the SIOCGIFMEDIA get ioctl. Nothing
//! is changed on any interface.

use std::process::ExitCode;
use std::time::Duration;
use swarmhud_transport::discover::{DiscoveryFeed, HostSource, InterfaceSource, Snapshot};
use swarmhud_transport::multilink::{label, LinkPolicy, LinkSelector};
use swarmhud_transport::switch::epoch_ms;
use swarmhud_transport::LinkKind;

fn links_line(s: &Snapshot) -> String {
    let l = s.links();
    LinkKind::PRIORITY.iter().enumerate().map(|(i, k)| format!("{}={}", k.label(), if l[i] { "up" } else { "down" })).collect::<Vec<_>>().join(" ")
}

/// The CLI help (--help on stdout; after a usage error on stderr with exit code 2).
const USAGE: &str = "usage: swarmhud-discover [--watch SECONDS]   (read-only; nothing is changed on any interface)";

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().collect();
    let watch: Option<u64> = match a.get(1).map(String::as_str) {
        None => None,
        Some("--watch") => match a.get(2).and_then(|s| s.parse().ok()) { Some(n) => Some(n), None => { eprintln!("swarmhud-discover: --watch needs a whole number of seconds\n{USAGE}"); return ExitCode::from(2); } },
        Some("-h" | "--help") => { println!("{USAGE}"); return ExitCode::SUCCESS; }
        Some(x) => { eprintln!("swarmhud-discover: unknown argument '{x}'\n{USAGE}"); return ExitCode::from(2); }
    };
    let mut src = HostSource;
    let snap = match src.snapshot() { Ok(s) => s, Err(e) => { eprintln!("discovery failed: {e}"); return ExitCode::FAILURE; } };
    println!("SWARMHUD DISCOVER (read-only: getifaddrs + SystemConfiguration + SIOCGIFMEDIA get) os={} interfaces={}", std::env::consts::OS, snap.ifaces.len());
    print!("{}", snap.report());
    for k in LinkKind::PRIORITY {
        let v: Vec<&str> = snap.ifaces.iter().filter(|i| i.link() == Some(k)).map(|i| i.bsd.as_str()).collect();
        println!("KIND {} interfaces={}", k.label(), if v.is_empty() { "-".to_string() } else { v.join(",") });
    }
    println!("LINKS {}", links_line(&snap));
    println!("CARRIER-PREFERRED {}", label(snap.preferred()));
    // Feed the snapshot to the S5 selector as carrier events (node 1's view).
    let policy = LinkPolicy::default();
    let mut sel = LinkSelector::new(1, policy);
    let mut feed = DiscoveryFeed::new();
    let (ev, _) = feed.apply(&snap, &mut sel, 0);
    for e in &ev { println!("EVENT {e}"); }
    println!("SELECTOR no peer heard yet: active={} (a link becomes active for a peer only after a verified beacon on it)", label(sel.hud_link()));
    // Modelled: peer 2 heard on every carrier-up link for 1.5 s of heartbeats (no real traffic is sent).
    let mut t = 0;
    while t <= 1500 {
        for k in LinkKind::PRIORITY { if sel.carrier_up(k) { for s in sel.heard(2, k, t) { println!("MODEL {s} at={t}"); } } }
        for s in sel.tick(t) { println!("MODEL {s} at={t}"); }
        t += policy.heartbeat_ms;
    }
    println!("SELECTOR modelled peer 2 heard on every carrier-up link: active={} hud={}", label(sel.active(2)), label(sel.hud_link()));
    if let Some(secs) = watch {
        println!("WATCH {secs}s (1 s polls; carrier changes become selector carrier events)");
        let start = epoch_ms();
        while epoch_ms() - start < secs * 1000 {
            std::thread::sleep(Duration::from_secs(1));
            let now = epoch_ms() - start;
            match src.snapshot() {
                Ok(s) => { let (ev, sw) = feed.apply(&s, &mut sel, 1500 + now); for e in ev { println!("{e}"); } for x in sw { println!("{x}"); } }
                Err(e) => println!("{now} discovery failed: {e}"),
            }
        }
        println!("WATCH END LINKS {}", links_line(&src.snapshot().unwrap_or_default()));
    }
    ExitCode::SUCCESS
}
