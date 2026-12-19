//! S5b: read-only interface discovery: which real links (Thunderbolt Bridge, Ethernet, Wi-Fi) exist on this Mac and
//! whether they have carrier, fed to the S5 [LinkSelector] as carrier events.
//!
//! Strictly read-only. It only calls getifaddrs (flags and addresses), SystemConfiguration getters
//! (SCNetworkInterfaceCopyAll / GetBSDName / GetInterfaceType / GetLocalizedDisplayName, and SCDynamicStoreCopyValue
//! for "`State:/Network/Interface/<bsd>/Link`" Active), and the SIOCGIFMEDIA *get* ioctl (link status, as ifconfig
//! prints it) on an unbound datagram socket (no port is bound or opened for traffic). Nothing here sets an interface,
//! a preference or a service.
//!
//! The data types, classification, diff and selector feed are pure and platform-neutral. Only [HostSource] touches the
//! host, through the small swarmhud-netif crate (the FFI lives there so this crate keeps forbid(unsafe_code); macOS
//! SystemConfiguration and media status are skipped on other systems).

use crate::multilink::{rank, LinkSelector, Switch};
use crate::LinkKind;
use std::fmt;
use std::net::Ipv4Addr;

/// getifaddrs interface flags (BSD values, identical on macOS and Linux for these bits).
pub mod flags {
    /// Administratively up.
    pub const UP: u32 = 0x1;
    /// Broadcast capable.
    pub const BROADCAST: u32 = 0x2;
    /// Loopback.
    pub const LOOPBACK: u32 = 0x8;
    /// Point-to-point (tunnels).
    pub const POINTOPOINT: u32 = 0x10;
    /// Driver resources allocated (running).
    pub const RUNNING: u32 = 0x40;
    /// Multicast capable.
    pub const MULTICAST: u32 = 0x8000;
    /// Names of the set bits we report, in a fixed order.
    pub fn names(f: u32) -> String {
        let all = [(UP, "UP"), (BROADCAST, "BROADCAST"), (LOOPBACK, "LOOPBACK"), (POINTOPOINT, "POINTOPOINT"), (RUNNING, "RUNNING"), (MULTICAST, "MULTICAST")];
        let v: Vec<&str> = all.iter().filter(|(b, _)| f & b != 0).map(|(_, n)| *n).collect();
        if v.is_empty() { "-".into() } else { v.join(",") }
    }
}

pub use swarmhud_netif::{RawIf, ScInfo};

/// How an interface maps to SwarmHUD's links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// A swarm link of this kind.
    Link(LinkKind),
    /// Not a swarm link, with the reason.
    Ignored(&'static str),
}

impl fmt::Display for Class {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self { Class::Link(k) => write!(f, "{}", k.label()), Class::Ignored(r) => write!(f, "ignored ({r})") }
    }
}

const VIRTUAL: [(&str, &str); 12] = [
    ("utun", "VPN/system tunnel"), ("awdl", "Apple Wireless Direct Link"), ("llw", "low-latency WLAN (AWDL companion)"),
    ("gif", "generic tunnel"), ("stf", "6to4 tunnel"), ("anpi", "Apple internal network pipe"), ("ap", "Wi-Fi access point (sharing)"),
    ("ipsec", "IPsec tunnel"), ("ppp", "PPP"), ("vmenet", "virtual machine NIC"), ("vnic", "virtual machine NIC"), ("feth", "fake ethernet"),
];

/// Classify an interface. Rules (macOS naming and SystemConfiguration types):
/// - loopback (lo*, IFF_LOOPBACK) and tunnels/virtual (utun, awdl, llw, gif, stf, anpi, ap, ipsec, ppp, vmenet, ...) are ignored;
/// - bridge*: the Thunderbolt Bridge (display name containing "Thunderbolt", or SystemConfiguration type "Bridge" on
///   bridge0, which macOS creates for it) is Thunderbolt; other bridges (Internet Sharing, VMs: bridge100...) are ignored;
/// - type IEEE80211 is Wi-Fi;
/// - type Ethernet is Ethernet (built-in or USB adapters), except the Thunderbolt ports themselves ("Thunderbolt 1"...),
///   which are members of the Thunderbolt Bridge and are carried by bridge0;
/// - anything SystemConfiguration does not list as a network interface is ignored.
pub fn classify(bsd: &str, sc_type: Option<&str>, display: Option<&str>, iff: u32) -> Class {
    if iff & flags::LOOPBACK != 0 || bsd.starts_with("lo") { return Class::Ignored("loopback"); }
    if let Some((_, why)) = VIRTUAL.iter().find(|(p, _)| bsd.starts_with(p) && bsd[p.len()..].chars().all(|c| c.is_ascii_digit())) { return Class::Ignored(why); }
    let disp = display.unwrap_or("");
    if bsd.starts_with("bridge") {
        let tb = disp.contains("Thunderbolt") || (bsd == "bridge0" && sc_type == Some("Bridge") && display.is_none());
        return if tb { Class::Link(LinkKind::Thunderbolt) } else { Class::Ignored("bridge that is not the Thunderbolt Bridge") };
    }
    match sc_type {
        Some("IEEE80211") => Class::Link(LinkKind::WiFi),
        Some("Ethernet") if disp.starts_with("Thunderbolt") => Class::Ignored("Thunderbolt port (member of the Thunderbolt Bridge)"),
        Some("Ethernet") => Class::Link(LinkKind::Ethernet),
        Some(_) => Class::Ignored("other SystemConfiguration interface type"),
        None => Class::Ignored("not a SystemConfiguration network interface"),
    }
}

/// One discovered interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Iface {
    /// BSD name.
    pub bsd: String,
    /// SystemConfiguration type, if listed.
    pub sc_type: Option<String>,
    /// SystemConfiguration display name, if listed.
    pub display: Option<String>,
    /// IFF_* flags.
    pub flags: u32,
    /// SIOCGIFMEDIA status: Some(active) when the driver reports a valid link status.
    pub media_active: Option<bool>,
    /// SCDynamicStore Link Active, when published.
    pub sc_active: Option<bool>,
    /// IPv4 addresses.
    pub ipv4: Vec<Ipv4Addr>,
    /// IPv6 addresses.
    pub ipv6: Vec<String>,
    /// Mapping to a swarm link.
    pub class: Class,
}

impl Iface {
    /// IFF_UP.
    pub fn up(&self) -> bool { self.flags & flags::UP != 0 }
    /// IFF_RUNNING.
    pub fn running(&self) -> bool { self.flags & flags::RUNNING != 0 }
    /// Carrier: up, running, and neither the media status nor SystemConfiguration says the link is inactive.
    pub fn carrier(&self) -> bool { self.up() && self.running() && self.media_active != Some(false) && self.sc_active != Some(false) }
    /// The swarm link, if any.
    pub fn link(&self) -> Option<LinkKind> { match self.class { Class::Link(k) => Some(k), Class::Ignored(_) => None } }
}

/// A host snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Every interface, in getifaddrs order.
    pub ifaces: Vec<Iface>,
}

fn opt_b(b: Option<bool>) -> &'static str { match b { Some(true) => "active", Some(false) => "inactive", None => "n/a" } }

impl Snapshot {
    /// Merge getifaddrs entries with SystemConfiguration and media status, then classify.
    pub fn build(raw: Vec<RawIf>, sc: &[ScInfo], media: &dyn Fn(&str) -> Option<bool>) -> Snapshot {
        let ifaces = raw.into_iter().map(|r| {
            let s = sc.iter().find(|s| s.bsd == r.bsd);
            let sc_type = s.and_then(|s| s.sc_type.clone());
            let display = s.and_then(|s| s.display.clone());
            let class = classify(&r.bsd, sc_type.as_deref(), display.as_deref(), r.flags);
            Iface { media_active: media(&r.bsd), sc_active: s.and_then(|s| s.active), bsd: r.bsd, sc_type, display, flags: r.flags, ipv4: r.ipv4, ipv6: r.ipv6, class }
        }).collect();
        Snapshot { ifaces }
    }
    /// Carrier per link kind (rank order TB, ETH, WIFI): any interface of that kind with carrier.
    pub fn links(&self) -> [bool; 3] {
        let mut v = [false; 3];
        for i in &self.ifaces { if let Some(k) = i.link() { if i.carrier() { v[rank(k)] = true; } } }
        v
    }
    /// The best link with carrier (TB > ETH > WIFI), before any peer is heard.
    pub fn preferred(&self) -> Option<LinkKind> { let l = self.links(); LinkKind::PRIORITY.into_iter().find(|k| l[rank(*k)]) }
    /// A human-readable report of every interface.
    pub fn report(&self) -> String {
        let mut s = String::new();
        for i in &self.ifaces {
            s.push_str(&format!(
                "IF {} | sc_type={} | display={} | flags={} | IFF_UP={} IFF_RUNNING={} | media={} | sc_link={} | carrier={} | ipv4={} | ipv6={} | link={}\n",
                i.bsd, i.sc_type.as_deref().unwrap_or("-"), i.display.as_deref().unwrap_or("-"), flags::names(i.flags),
                if i.up() { "yes" } else { "no" }, if i.running() { "yes" } else { "no" }, opt_b(i.media_active), opt_b(i.sc_active),
                if i.carrier() { "up" } else { "down" },
                if i.ipv4.is_empty() { "-".into() } else { i.ipv4.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(",") },
                if i.ipv6.is_empty() { "-".into() } else { i.ipv6.join(",") }, i.class));
        }
        s
    }
}

/// A carrier change found by diffing two snapshots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkEvent {
    /// Link kind.
    pub kind: LinkKind,
    /// Carrier now.
    pub up: bool,
    /// When (ms, caller's clock).
    pub at_ms: u64,
}

impl fmt::Display for LinkEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{} LINK {} {}", self.at_ms, self.kind.label(), if self.up { "up" } else { "down" }) }
}

/// Carrier changes between two per-kind states.
pub fn diff(prev: [bool; 3], next: [bool; 3], at_ms: u64) -> Vec<LinkEvent> {
    LinkKind::PRIORITY.into_iter().filter(|k| prev[rank(*k)] != next[rank(*k)]).map(|k| LinkEvent { kind: k, up: next[rank(k)], at_ms }).collect()
}

/// Feeds discovery snapshots into a [LinkSelector] as carrier events (the selector applies the TB > ETH > WIFI
/// preference, immediate failover and failback hysteresis).
#[derive(Clone, Debug, Default)]
pub struct DiscoveryFeed {
    last: [bool; 3],
}

impl DiscoveryFeed {
    /// Every link starts without carrier.
    pub fn new() -> DiscoveryFeed { DiscoveryFeed::default() }
    /// Carrier state last fed.
    pub fn state(&self) -> [bool; 3] { self.last }
    /// Diff snap against the last state and feed the changes to sel. Returns the events and the selector's switches.
    pub fn apply(&mut self, snap: &Snapshot, sel: &mut LinkSelector, now: u64) -> (Vec<LinkEvent>, Vec<Switch>) {
        let next = snap.links();
        let ev = diff(self.last, next, now);
        let mut sw = Vec::new();
        for e in &ev { sw.extend(sel.carrier(e.kind, e.up, now)); }
        sw.extend(sel.tick(now));
        self.last = next;
        (ev, sw)
    }
}

/// A source of host snapshots.
pub trait InterfaceSource {
    /// Read the current interfaces.
    fn snapshot(&mut self) -> std::io::Result<Snapshot>;
}

/// The live host, read-only.
#[derive(Clone, Copy, Debug, Default)]
pub struct HostSource;

impl InterfaceSource for HostSource {
    fn snapshot(&mut self) -> std::io::Result<Snapshot> {
        let raw = swarmhud_netif::ifaddrs()?;
        let sc = swarmhud_netif::sc_interfaces();
        Ok(Snapshot::build(raw, &sc, &swarmhud_netif::media_active))
    }
}

