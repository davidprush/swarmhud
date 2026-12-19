//! S5b: interface classification, snapshot diff -> selector feed, and a live read-only smoke test.

use std::net::Ipv4Addr;
use swarmhud_transport::discover::{classify, diff, flags, Class, DiscoveryFeed, HostSource, Iface, InterfaceSource, LinkEvent, RawIf, ScInfo, Snapshot};
use swarmhud_transport::multilink::{LinkPolicy, LinkSelector, SwitchReason};
use swarmhud_transport::LinkKind::{self, Ethernet as ETH, Thunderbolt as TB, WiFi as WIFI};

type Case = (&'static str, Option<&'static str>, Option<&'static str>, u32, Class);

const UPRUN: u32 = flags::UP | flags::RUNNING | flags::BROADCAST | flags::MULTICAST;

#[test]
fn classifies_thunderbolt_bridge_ethernet_usb_ethernet_wifi_and_ignored_interfaces() {
    let cases: [Case; 20] = [
        ("bridge0", Some("Bridge"), Some("Thunderbolt Bridge"), UPRUN, Class::Link(TB)),
        ("bridge0", Some("Bridge"), None, UPRUN, Class::Link(TB)),
        ("en0", Some("IEEE80211"), Some("Wi-Fi"), UPRUN, Class::Link(WIFI)),
        ("en0", Some("Ethernet"), Some("Ethernet"), UPRUN, Class::Link(ETH)),
        ("en7", Some("Ethernet"), Some("USB 10/100/1000 LAN"), UPRUN, Class::Link(ETH)),
        ("en8", Some("Ethernet"), Some("Belkin USB-C LAN"), UPRUN, Class::Link(ETH)),
        ("en1", Some("Ethernet"), Some("Thunderbolt 1"), UPRUN, Class::Ignored("Thunderbolt port (member of the Thunderbolt Bridge)")),
        ("en2", Some("Ethernet"), Some("Thunderbolt 2"), UPRUN, Class::Ignored("Thunderbolt port (member of the Thunderbolt Bridge)")),
        ("bridge100", Some("Bridge"), Some("Bridge"), UPRUN, Class::Ignored("bridge that is not the Thunderbolt Bridge")),
        ("lo0", None, None, flags::UP | flags::RUNNING | flags::LOOPBACK, Class::Ignored("loopback")),
        ("utun3", None, None, flags::UP | flags::RUNNING | flags::POINTOPOINT, Class::Ignored("VPN/system tunnel")),
        ("awdl0", None, None, UPRUN, Class::Ignored("Apple Wireless Direct Link")),
        ("llw0", None, None, UPRUN, Class::Ignored("low-latency WLAN (AWDL companion)")),
        ("gif0", None, None, 0, Class::Ignored("generic tunnel")),
        ("stf0", None, None, 0, Class::Ignored("6to4 tunnel")),
        ("anpi0", None, None, UPRUN, Class::Ignored("Apple internal network pipe")),
        ("ap1", None, None, UPRUN, Class::Ignored("Wi-Fi access point (sharing)")),
        ("ipsec0", None, None, UPRUN, Class::Ignored("IPsec tunnel")),
        ("en5", None, None, UPRUN, Class::Ignored("not a SystemConfiguration network interface")),
        ("en9", Some("FireWire"), Some("FireWire"), UPRUN, Class::Ignored("other SystemConfiguration interface type")),
    ];
    for (bsd, t, d, f, want) in cases { assert_eq!(classify(bsd, t, d, f), want, "{bsd} {t:?} {d:?}"); }
}

fn botmachine_like(media_en0: Option<bool>) -> Snapshot {
    let raw = vec![
        RawIf { bsd: "lo0".into(), flags: flags::UP | flags::RUNNING | flags::LOOPBACK, ipv4: vec![Ipv4Addr::LOCALHOST], ipv6: vec!["::1".into()] },
        RawIf { bsd: "en0".into(), flags: UPRUN, ipv4: vec![Ipv4Addr::new(192, 168, 1, 40)], ipv6: vec!["fe80::1%en0".into()] },
        RawIf { bsd: "en7".into(), flags: UPRUN, ipv4: vec![Ipv4Addr::new(192, 168, 1, 41)], ipv6: vec![] },
        RawIf { bsd: "en1".into(), flags: UPRUN, ipv4: vec![], ipv6: vec![] },
        RawIf { bsd: "bridge0".into(), flags: UPRUN, ipv4: vec![], ipv6: vec![] },
        RawIf { bsd: "utun0".into(), flags: flags::UP | flags::RUNNING | flags::POINTOPOINT, ipv4: vec![], ipv6: vec!["fe80::2%utun0".into()] },
    ];
    let sc = vec![
        ScInfo { bsd: "en0".into(), sc_type: Some("IEEE80211".into()), display: Some("Wi-Fi".into()), active: Some(true) },
        ScInfo { bsd: "en7".into(), sc_type: Some("Ethernet".into()), display: Some("USB 10/100/1000 LAN".into()), active: Some(true) },
        ScInfo { bsd: "en1".into(), sc_type: Some("Ethernet".into()), display: Some("Thunderbolt 1".into()), active: None },
        ScInfo { bsd: "bridge0".into(), sc_type: Some("Bridge".into()), display: Some("Thunderbolt Bridge".into()), active: None },
    ];
    Snapshot::build(raw, &sc, &move |b: &str| match b { "bridge0" => Some(false), "en0" => media_en0, "en7" => Some(true), _ => None })
}

#[test]
fn snapshot_merges_flags_addresses_systemconfiguration_and_media_status() {
    let s = botmachine_like(Some(true));
    let get = |b: &str| -> &Iface { s.ifaces.iter().find(|i| i.bsd == b).unwrap() };
    assert_eq!(get("en7").link(), Some(ETH));
    assert!(get("en7").carrier());
    assert_eq!(get("en0").link(), Some(WIFI));
    assert_eq!(get("bridge0").link(), Some(TB));
    assert!(!get("bridge0").carrier(), "Thunderbolt Bridge with no cable: media inactive, no carrier");
    assert_eq!(get("lo0").class, Class::Ignored("loopback"));
    assert_eq!(s.links(), [false, true, true]);
    assert_eq!(s.preferred(), Some(ETH));
    let rep = s.report();
    assert!(rep.contains("IF en7 | sc_type=Ethernet | display=USB 10/100/1000 LAN | flags=UP,BROADCAST,RUNNING,MULTICAST | IFF_UP=yes IFF_RUNNING=yes | media=active | sc_link=active | carrier=up | ipv4=192.168.1.41 | ipv6=- | link=ETH"), "{rep}");
    assert!(rep.contains("IF bridge0 | sc_type=Bridge | display=Thunderbolt Bridge |"), "{rep}");
    // Wi-Fi off (media inactive) or SystemConfiguration says inactive: no carrier.
    assert_eq!(botmachine_like(Some(false)).links(), [false, true, false]);
    let mut down = botmachine_like(Some(true));
    for i in &mut down.ifaces { if i.bsd == "en7" { i.flags &= !flags::RUNNING; } }
    assert_eq!(down.links(), [false, false, true], "not RUNNING means no carrier");
}

#[test]
fn diff_reports_only_changes_in_preference_order() {
    assert!(diff([true, true, true], [true, true, true], 5).is_empty());
    assert_eq!(diff([true, false, true], [false, true, true], 7), vec![LinkEvent { kind: TB, up: false, at_ms: 7 }, LinkEvent { kind: ETH, up: true, at_ms: 7 }]);
    assert_eq!(LinkEvent { kind: WIFI, up: true, at_ms: 9 }.to_string(), "9 LINK WIFI up");
}

/// A snapshot with exactly these links carrying (bridge0 / en7 / en0).
fn snap(tb: bool, eth: bool, wifi: bool) -> Snapshot {
    let f = |up: bool| if up { UPRUN } else { flags::UP | flags::BROADCAST };
    let raw = vec![
        RawIf { bsd: "bridge0".into(), flags: f(tb), ipv4: vec![Ipv4Addr::new(169, 254, 7, 1)], ipv6: vec![] },
        RawIf { bsd: "en7".into(), flags: f(eth), ipv4: vec![], ipv6: vec![] },
        RawIf { bsd: "en0".into(), flags: f(wifi), ipv4: vec![], ipv6: vec![] },
    ];
    let sc = vec![
        ScInfo { bsd: "bridge0".into(), sc_type: Some("Bridge".into()), display: Some("Thunderbolt Bridge".into()), active: None },
        ScInfo { bsd: "en7".into(), sc_type: Some("Ethernet".into()), display: Some("USB 10/100/1000 LAN".into()), active: None },
        ScInfo { bsd: "en0".into(), sc_type: Some("IEEE80211".into()), display: Some("Wi-Fi".into()), active: None },
    ];
    Snapshot::build(raw, &sc, &|_: &str| None)
}

struct Rig { sel: LinkSelector, feed: DiscoveryFeed, now: u64, p: LinkPolicy, log: Vec<(u64, Option<LinkKind>, Option<LinkKind>, SwitchReason)> }

impl Rig {
    fn new() -> Rig { let p = LinkPolicy::default(); Rig { sel: LinkSelector::new(1, p), feed: DiscoveryFeed::new(), now: 0, p, log: Vec::new() } }
    /// Apply a discovery snapshot, then run ms of heartbeats with peer 2 heard on every link with carrier.
    fn run(&mut self, s: &Snapshot, ms: u64) {
        let (_, sw) = self.feed.apply(s, &mut self.sel, self.now);
        for x in sw { self.log.push((x.at_ms, x.from, x.to, x.reason)); }
        let end = self.now + ms;
        while self.now < end {
            self.now += self.p.heartbeat_ms;
            for k in LinkKind::PRIORITY { if self.sel.carrier_up(k) { for x in self.sel.heard(2, k, self.now) { self.log.push((x.at_ms, x.from, x.to, x.reason)); } } }
            for x in self.sel.tick(self.now) { self.log.push((x.at_ms, x.from, x.to, x.reason)); }
        }
    }
    fn active(&self) -> Option<LinkKind> { self.sel.active(2) }
    fn last(&self) -> (u64, Option<LinkKind>, Option<LinkKind>, SwitchReason) { *self.log.last().unwrap() }
}

#[test]
fn discovery_feed_drives_failover_tb_eth_wifi_all_down_and_failback_with_hysteresis() {
    let mut r = Rig::new();
    r.run(&snap(true, true, true), 300);
    assert_eq!(r.active(), Some(TB), "all links up: TB");
    // TB unplugged: immediate carrier failover to ETH.
    let t = r.now;
    r.run(&snap(false, true, true), 0);
    assert_eq!((r.active(), r.last().0, r.last().3), (Some(ETH), t, SwitchReason::Carrier));
    r.run(&snap(false, true, true), 200);
    // ETH unplugged: WIFI.
    r.run(&snap(false, false, true), 200);
    assert_eq!(r.active(), Some(WIFI));
    // Everything down: offline, HUD OFFLINE.
    r.run(&snap(false, false, false), 300);
    assert_eq!((r.active(), r.sel.hud_link()), (None, None));
    // WIFI back: recovered at once.
    r.run(&snap(false, false, true), 100);
    assert_eq!(r.active(), Some(WIFI));
    // ETH back: failback only after the hold time and probes.
    let back = r.now;
    r.run(&snap(false, true, true), r.p.hold_ms - 200);
    assert_eq!(r.active(), Some(WIFI), "no failback before the hold time");
    r.run(&snap(false, true, true), 600);
    assert_eq!(r.active(), Some(ETH));
    let (at, from, to, why) = r.last();
    assert_eq!((from, to, why), (Some(WIFI), Some(ETH), SwitchReason::Failback));
    assert!(at - back >= r.p.hold_ms && at - back <= r.p.hold_ms + 400, "failback after {} ms", at - back);
    // TB flaps (300 ms up / 200 ms down) x4: suppressed, never selected.
    let sup = r.sel.suppressed;
    for _ in 0..4 { r.run(&snap(true, true, true), 300); r.run(&snap(false, true, true), 200); }
    assert_eq!(r.active(), Some(ETH), "flapping TB never selected");
    assert!(r.sel.suppressed >= sup + 4, "flaps suppressed ({} -> {})", sup, r.sel.suppressed);
    // TB stable: failback to TB after the hold.
    r.run(&snap(true, true, true), r.p.hold_ms + 400);
    assert_eq!(r.active(), Some(TB));
    assert_eq!(r.feed.state(), [true, true, true]);
}

#[test]
fn live_read_only_discovery_smoke() {
    // Reads the real host (getifaddrs, and SystemConfiguration + media status on macOS). Changes nothing.
    let s = HostSource.snapshot().expect("getifaddrs");
    assert!(!s.ifaces.is_empty());
    for i in &s.ifaces {
        if i.flags & flags::LOOPBACK != 0 { assert_eq!(i.class, Class::Ignored("loopback")); }
        if i.bsd.starts_with("utun") || i.bsd.starts_with("awdl") || i.bsd.starts_with("llw") { assert!(i.link().is_none(), "{}", i.bsd); }
    }
    let rep = s.report();
    assert_eq!(rep.lines().count(), s.ifaces.len());
    println!("{rep}links={:?} preferred={:?}", s.links(), s.preferred());
}

#[test]
fn a_silent_link_records_its_last_beacon_and_detection_time() {
    // S5b: the live simulation checks silent failover against this record (more than dead_ms after the last beacon).
    let p = LinkPolicy::default();
    let mut sel = LinkSelector::new(1, p);
    for k in LinkKind::PRIORITY { sel.carrier(k, true, 0); }
    let mut now = 0;
    while now <= 500 { for k in [TB, ETH] { sel.heard(2, k, now); } sel.tick(now); now += p.heartbeat_ms; }
    assert_eq!(sel.active(2), Some(TB));
    let last = now - p.heartbeat_ms;
    while sel.active(2) == Some(TB) { sel.heard(2, ETH, now); sel.tick(now); now += 10; }
    let s = sel.silences.iter().find(|s| s.peer == 2 && s.link == TB).copied().expect("silence recorded");
    assert_eq!(s.last_rx_ms, last);
    assert!(s.at_ms - s.last_rx_ms > p.dead_ms && s.at_ms - s.last_rx_ms <= p.dead_ms + 10, "{s:?}");
    assert_eq!(sel.silences.iter().filter(|x| x.link == TB && x.last_rx_ms == last).count(), 1, "recorded once");
}
