//! SwarmHUD S9: any number of Macs (1..N) with user-chosen roles.
//!
//! Pure, I/O-free cluster layer. A node's roles come from its config (`roles=Owner,Doctor,Witness`, any non-empty
//! subset), its id is derived from its normalised host name (stable, no hard-wired id-to-role table), and peers come from
//! config (`peers=`) plus discovery. [HealCoordinator] decides, per Owner, whether a self-heal may proceed: it needs a
//! reachable Doctor and a reachable Witness on Macs other than the faulty Owner. Several Owners heal independently, the
//! first verified Doctor patch wins, and install commits only on a strict majority AGREE of the reachable off-host
//! Witnesses (a DISAGREE majority or a split vote rolls back and leaves the slot unchanged). A single Mac is `Local`:
//! the HUD works, self-heal is unavailable.
//!
//! The S4..S8 three-node runners (ids 1/2/3) are unchanged; this layer does not use their fixed ids.

use std::collections::BTreeMap;
use swarmhud_signing::sha::sha256;

/// One S9 role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum S9Role {
    /// Runs the repair slot and asks for help when it faults.
    Owner,
    /// Answers an SOS with a signed patch.
    Doctor,
    /// Re-verifies an installed patch and votes AGREE or DISAGREE.
    Witness,
}

impl S9Role {
    /// All roles in canonical order.
    pub const ALL: [S9Role; 3] = [S9Role::Owner, S9Role::Doctor, S9Role::Witness];
    /// Canonical spelling.
    pub fn as_str(self) -> &'static str { match self { S9Role::Owner => "Owner", S9Role::Doctor => "Doctor", S9Role::Witness => "Witness" } }
    fn bit(self) -> u8 { match self { S9Role::Owner => 1, S9Role::Doctor => 2, S9Role::Witness => 4 } }
}

/// A non-empty set of roles held by one Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RoleSet(u8);

impl RoleSet {
    /// Build from raw bits (1 Owner, 2 Doctor, 4 Witness); None for 0 or unknown bits.
    pub fn from_bits(b: u8) -> Option<RoleSet> { if b == 0 || b > 7 { None } else { Some(RoleSet(b)) } }
    /// Raw bits.
    pub fn bits(self) -> u8 { self.0 }
    /// Every non-empty subset (7 sets).
    pub fn all() -> Vec<RoleSet> { (1..=7).map(RoleSet).collect() }
    /// Does the set hold this role?
    pub fn has(self, r: S9Role) -> bool { self.0 & r.bit() != 0 }
    /// The roles, canonical order.
    pub fn roles(self) -> Vec<S9Role> { S9Role::ALL.iter().copied().filter(|r| self.has(*r)).collect() }
    /// Parse "Owner,Doctor,Witness" (any order, case-insensitive, spaces allowed). Empty, unknown or repeated names fail.
    pub fn parse(s: &str) -> Result<RoleSet, ConfigError> {
        let mut b = 0u8;
        for part in s.split(',') {
            let p = part.trim();
            let r = match p.to_ascii_lowercase().as_str() {
                "owner" => S9Role::Owner,
                "doctor" => S9Role::Doctor,
                "witness" => S9Role::Witness,
                _ => return Err(ConfigError::BadRole(p.to_string())),
            };
            if b & r.bit() != 0 { return Err(ConfigError::BadRole(format!("{p} (repeated)"))); }
            b |= r.bit();
        }
        RoleSet::from_bits(b).ok_or(ConfigError::NoRoles)
    }
}

impl std::fmt::Display for RoleSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let v: Vec<&str> = self.roles().iter().map(|r| r.as_str()).collect();
        f.write_str(&v.join(","))
    }
}

/// Config errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// No `roles=` line or an empty one.
    NoRoles,
    /// A role name that is not Owner, Doctor or Witness (or is repeated).
    BadRole(String),
    /// No `host=` (or `mac=`) line.
    NoHost,
    /// Two different hosts map to the same node id.
    IdCollision(String, String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::NoRoles => write!(f, "roles= needs one or more of Owner, Doctor, Witness"),
            ConfigError::BadRole(r) => write!(f, "unknown role '{r}' (Owner, Doctor, Witness)"),
            ConfigError::NoHost => write!(f, "host= (or mac=) is missing"),
            ConfigError::IdCollision(a, b) => write!(f, "hosts '{a}' and '{b}' map to the same node id"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Normalise a host name: trim, lowercase, drop a trailing dot and a trailing ".local".
pub fn normalize_host(h: &str) -> String {
    let mut s = h.trim().to_ascii_lowercase();
    while s.ends_with('.') { s.pop(); }
    if let Some(x) = s.strip_suffix(".local") { s = x.to_string(); }
    s
}

/// Stable node id for a host: the first 4 bytes (big-endian) of SHA-256("swarmhud-s9-node\0" + normalised host),
/// never 0. The same host always gets the same id on every Mac; ids do not depend on join order or on the peer count.
pub fn node_id_for_host(h: &str) -> u32 {
    let n = normalize_host(h);
    let mut m = b"swarmhud-s9-node\0".to_vec();
    m.extend_from_slice(n.as_bytes());
    let d = sha256(&m);
    let id = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
    if id == 0 { 1 } else { id }
}

/// One node's S9 config (`~/.config/swarmhud/node-s8.conf` lines). Legacy S8 lines (`node=`, `role=`) are ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeConfig {
    /// Normalised host name.
    pub host: String,
    /// Stable host-keyed id.
    pub node_id: u32,
    /// Roles this Mac holds.
    pub roles: RoleSet,
    /// Configured peer host names (normalised; discovery may add more).
    pub peers: Vec<String>,
}

impl NodeConfig {
    /// Build directly.
    pub fn new(host: &str, roles: RoleSet, peers: &[&str]) -> NodeConfig {
        let host = normalize_host(host);
        let peers = peers.iter().map(|p| normalize_host(p)).filter(|p| !p.is_empty() && *p != host).collect();
        NodeConfig { node_id: node_id_for_host(&host), host, roles, peers }
    }
    /// Parse key=value lines (# comments). Needs host= (or mac=) and roles=; peers= is an optional comma list.
    pub fn parse(text: &str) -> Result<NodeConfig, ConfigError> {
        let (mut host, mut mac, mut roles, mut peers) = (None, None, None, Vec::new());
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') { continue; }
            let Some((k, v)) = l.split_once('=') else { continue };
            match k.trim() {
                "host" => host = Some(v.trim().to_string()),
                "mac" => mac = Some(v.trim().to_string()),
                "roles" => roles = Some(RoleSet::parse(v)?),
                "peers" => peers = v.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect(),
                _ => {}
            }
        }
        let h = host.or(mac).filter(|h| !normalize_host(h).is_empty()).ok_or(ConfigError::NoHost)?;
        let roles = roles.ok_or(ConfigError::NoRoles)?;
        let pr: Vec<&str> = peers.iter().map(|s| s.as_str()).collect();
        Ok(NodeConfig::new(&h, roles, &pr))
    }
}

/// Where a peer entry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerSource {
    /// Listed in `peers=`.
    Config,
    /// Seen by discovery (beacon).
    Discovery,
}

/// A known peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// Normalised host.
    pub host: String,
    /// Stable id.
    pub id: u32,
    /// Roles it announced (None until discovery has seen it).
    pub roles: Option<RoleSet>,
    /// Currently reachable.
    pub reachable: bool,
    /// Origin.
    pub source: PeerSource,
}

/// Swarm mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One Mac, no peers: HUD works, self-heal unavailable.
    Local,
    /// Two or more Macs.
    Swarm,
}

/// Peers from config plus discovery, for 1..N nodes.
#[derive(Clone, Debug)]
pub struct Registry {
    me: NodeConfig,
    peers: BTreeMap<u32, Peer>,
}

impl Registry {
    /// Start from this Mac's config; configured peers are known but dark (no roles) until discovery sees them.
    pub fn new(me: NodeConfig) -> Result<Registry, ConfigError> {
        let mut r = Registry { me: me.clone(), peers: BTreeMap::new() };
        for p in &me.peers { r.insert(p, None, false, PeerSource::Config)?; }
        Ok(r)
    }
    fn insert(&mut self, host: &str, roles: Option<RoleSet>, reachable: bool, source: PeerSource) -> Result<u32, ConfigError> {
        let host = normalize_host(host);
        let id = node_id_for_host(&host);
        if host == self.me.host { return Ok(id); }
        if id == self.me.node_id { return Err(ConfigError::IdCollision(self.me.host.clone(), host)); }
        if let Some(p) = self.peers.get_mut(&id) {
            if p.host != host { return Err(ConfigError::IdCollision(p.host.clone(), host)); }
            if roles.is_some() { p.roles = roles; }
            p.reachable = reachable;
            if source == PeerSource::Discovery && p.source == PeerSource::Config { /* stays Config: listed and seen */ }
            return Ok(id);
        }
        self.peers.insert(id, Peer { host, id, roles, reachable, source });
        Ok(id)
    }
    /// Discovery saw (or a beacon refreshed) a peer with these roles: it joins (or re-joins) as reachable.
    pub fn observe(&mut self, host: &str, roles: RoleSet) -> Result<u32, ConfigError> { self.insert(host, Some(roles), true, PeerSource::Discovery) }
    /// A peer went dark (link lost / beacon timeout). Config peers stay known; discovered ones are kept but dark.
    pub fn dark(&mut self, host: &str) { if let Some(p) = self.peers.get_mut(&node_id_for_host(host)) { p.reachable = false; } }
    /// A peer left the swarm entirely.
    pub fn leave(&mut self, host: &str) { self.peers.remove(&node_id_for_host(host)); }
    /// This Mac.
    pub fn me(&self) -> &NodeConfig { &self.me }
    /// Known peers (id order).
    pub fn peers(&self) -> impl Iterator<Item = &Peer> { self.peers.values() }
    /// Reachable peers.
    pub fn reachable_peers(&self) -> usize { self.peers.values().filter(|p| p.reachable).count() }
    /// Local when no peer is known at all; Swarm otherwise.
    pub fn mode(&self) -> Mode { if self.peers.is_empty() { Mode::Local } else { Mode::Swarm } }
    /// Roles of a node id (this Mac or a reachable peer with known roles).
    pub fn roles_of(&self, id: u32) -> Option<RoleSet> {
        if id == self.me.node_id { return Some(self.me.roles); }
        self.peers.get(&id).filter(|p| p.reachable).and_then(|p| p.roles)
    }
    /// Reachable nodes holding role r on Macs other than owner (this Mac counts only when it is not the owner).
    pub fn off_host(&self, owner: u32, r: S9Role) -> Vec<u32> {
        let mut v = Vec::new();
        if self.me.node_id != owner && self.me.roles.has(r) { v.push(self.me.node_id); }
        for p in self.peers.values() {
            if p.id != owner && p.reachable && p.roles.is_some_and(|x| x.has(r)) { v.push(p.id); }
        }
        v.sort_unstable();
        v
    }
    /// All Owners (this Mac and reachable peers).
    pub fn owners(&self) -> Vec<u32> {
        let mut v: Vec<u32> = std::iter::once(self.me.node_id).chain(self.peers.keys().copied())
            .filter(|id| self.roles_of(*id).is_some_and(|r| r.has(S9Role::Owner))).collect();
        v.sort_unstable();
        v
    }
    /// Roles an Owner is missing for self-heal (Doctor and/or Witness off-host and reachable), canonical order.
    pub fn missing_roles(&self, owner: u32) -> Vec<S9Role> {
        [S9Role::Doctor, S9Role::Witness].into_iter().filter(|r| self.off_host(owner, *r).is_empty()).collect()
    }
}

/// What the HUD should show about self-heal (state model only; on-screen wording awaits David's OK).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HudSelfHeal {
    /// Single Mac: self-heal unavailable.
    LocalUnavailable,
    /// This Mac is not an Owner: nothing to heal here.
    NotOwner,
    /// Owner with an off-host Doctor and Witness reachable.
    Ready,
    /// Owner missing these roles: stays safe.
    Missing(Vec<S9Role>),
}

/// HUD self-heal state for this Mac.
pub fn hud_self_heal(reg: &Registry) -> HudSelfHeal {
    if reg.mode() == Mode::Local { return HudSelfHeal::LocalUnavailable; }
    let me = reg.me().node_id;
    if !reg.me().roles.has(S9Role::Owner) { return HudSelfHeal::NotOwner; }
    let m = reg.missing_roles(me);
    if m.is_empty() { HudSelfHeal::Ready } else { HudSelfHeal::Missing(m) }
}

/// One Owner's heal round state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoundState {
    /// Held safe: no install, slot unchanged; names the missing roles.
    Held(Vec<S9Role>),
    /// Self-heal unavailable (Local mode).
    Unavailable,
    /// SOS sent, waiting for the first verified Doctor patch.
    AwaitPatch,
    /// Patch staged (candidate bank), waiting for Witness votes.
    AwaitVotes,
    /// Majority AGREE: committed.
    Committed,
    /// DISAGREE majority or split vote: rolled back, slot unchanged.
    RolledBack,
}

impl RoundState {
    fn name(&self) -> &'static str {
        match self { RoundState::Held(_) => "held", RoundState::Unavailable => "unavailable", RoundState::AwaitPatch => "await_patch",
            RoundState::AwaitVotes => "await_votes", RoundState::Committed => "committed", RoundState::RolledBack => "rolled_back" }
    }
    /// Finished (committed or rolled back).
    pub fn done(&self) -> bool { matches!(self, RoundState::Committed | RoundState::RolledBack) }
}

/// The committed repair-slot view of one Owner (bank flips and gen increments only on commit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotView {
    /// Active bank: 'A' or 'B'.
    pub bank: char,
    /// Generation.
    pub gen: u32,
}

/// One Owner's round.
#[derive(Clone, Debug)]
pub struct Round {
    /// Owner id.
    pub owner: u32,
    /// Fault number (rounds are per Owner and per fault).
    pub fault: u32,
    /// State.
    pub state: RoundState,
    /// Doctor whose verified patch won.
    pub patch_from: Option<u32>,
    /// Witness votes (true = AGREE).
    pub votes: BTreeMap<u32, bool>,
    /// Committed slot.
    pub slot: SlotView,
}

/// Result of offering a Doctor patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchOutcome {
    /// First verified patch: staged.
    Accepted,
    /// A verified patch already won this round: ignored.
    IgnoredDuplicate,
    /// Failed verification (signature/self-test): ignored, still waiting.
    RejectedUnverified,
    /// Sender is not a reachable off-host Doctor.
    RejectedNotEligible,
    /// No open round waiting for a patch.
    NoRound,
}

/// Per-Owner heal decisions for 1..N nodes.
#[derive(Clone, Debug, Default)]
pub struct HealCoordinator {
    rounds: BTreeMap<u32, Round>,
}

impl HealCoordinator {
    /// Empty.
    pub fn new() -> HealCoordinator { HealCoordinator::default() }
    /// Round of an Owner.
    pub fn round(&self, owner: u32) -> Option<&Round> { self.rounds.get(&owner) }
    /// Committed slot of an Owner (A/1 before any heal).
    pub fn slot(&self, owner: u32) -> SlotView { self.rounds.get(&owner).map(|r| r.slot).unwrap_or(SlotView { bank: 'A', gen: 1 }) }
    /// An Owner self-test failed: open (or re-open) its round. Held (missing roles) or Unavailable rounds change nothing.
    pub fn fault(&mut self, reg: &Registry, owner: u32, fault: u32) -> RoundState {
        let slot = self.slot(owner);
        let state = if reg.mode() == Mode::Local { RoundState::Unavailable } else {
            let m = reg.missing_roles(owner);
            if m.is_empty() { RoundState::AwaitPatch } else { RoundState::Held(m) }
        };
        self.rounds.insert(owner, Round { owner, fault, state: state.clone(), patch_from: None, votes: BTreeMap::new(), slot });
        state
    }
    /// A Doctor offers a patch for an Owner's fault; verified = signature and both self-test passes OK.
    pub fn patch(&mut self, reg: &Registry, owner: u32, fault: u32, doctor: u32, verified: bool) -> PatchOutcome {
        let Some(r) = self.rounds.get_mut(&owner) else { return PatchOutcome::NoRound };
        if r.fault != fault { return PatchOutcome::NoRound; }
        if r.patch_from.is_some() { return PatchOutcome::IgnoredDuplicate; }
        if r.state != RoundState::AwaitPatch { return PatchOutcome::NoRound; }
        if !reg.off_host(owner, S9Role::Doctor).contains(&doctor) { return PatchOutcome::RejectedNotEligible; }
        if !verified { return PatchOutcome::RejectedUnverified; }
        r.patch_from = Some(doctor);
        r.state = RoundState::AwaitVotes;
        PatchOutcome::Accepted
    }
    /// A Witness votes. Only reachable off-host Witnesses count; returns the new state.
    pub fn vote(&mut self, reg: &Registry, owner: u32, witness: u32, agree: bool) -> RoundState {
        let Some(r) = self.rounds.get_mut(&owner) else { return RoundState::Unavailable };
        if r.state == RoundState::AwaitVotes && reg.off_host(owner, S9Role::Witness).contains(&witness) {
            r.votes.insert(witness, agree);
        }
        Self::decide(reg, r);
        r.state.clone()
    }
    /// Membership changed (join, leave, dark): re-check every open round.
    pub fn membership_changed(&mut self, reg: &Registry) {
        for r in self.rounds.values_mut() {
            match r.state {
                RoundState::AwaitPatch | RoundState::AwaitVotes => {
                    let m = reg.missing_roles(r.owner);
                    if !m.is_empty() { r.state = RoundState::Held(m); r.patch_from = None; r.votes.clear(); }
                    else if r.state == RoundState::AwaitVotes { Self::decide(reg, r); }
                }
                RoundState::Held(_) => {
                    let m = reg.missing_roles(r.owner);
                    if m.is_empty() { r.state = RoundState::AwaitPatch; } else { r.state = RoundState::Held(m); }
                }
                _ => {}
            }
        }
    }
    fn decide(reg: &Registry, r: &mut Round) {
        if r.state != RoundState::AwaitVotes { return; }
        let ws = reg.off_host(r.owner, S9Role::Witness);
        r.votes.retain(|w, _| ws.contains(w));
        let n = ws.len();
        if n == 0 { r.state = RoundState::Held(vec![S9Role::Witness]); r.patch_from = None; return; }
        let agree = r.votes.values().filter(|a| **a).count();
        let disagree = r.votes.values().filter(|a| !**a).count();
        if agree * 2 > n {
            r.state = RoundState::Committed;
            r.slot = SlotView { bank: if r.slot.bank == 'A' { 'B' } else { 'A' }, gen: r.slot.gen + 1 };
        } else if disagree * 2 > n || agree + disagree == n {
            r.state = RoundState::RolledBack;
        }
    }
}

fn roles_json(v: &[S9Role]) -> String {
    let s: Vec<String> = v.iter().map(|r| format!(r#""{}""#, r.as_str())).collect();
    format!("[{}]", s.join(", "))
}

/// GET /swarm/status body (S9 fields) for this Mac.
pub fn status_json(reg: &Registry, hc: &HealCoordinator) -> String {
    let me = reg.me();
    let mode = match reg.mode() { Mode::Local => "local", Mode::Swarm => "swarm" };
    let (self_heal, missing) = match hud_self_heal(reg) {
        HudSelfHeal::LocalUnavailable => ("unavailable", vec![]),
        HudSelfHeal::NotOwner => ("not_owner", vec![]),
        HudSelfHeal::Ready => ("ready", vec![]),
        HudSelfHeal::Missing(m) => ("held", m),
    };
    let mut owners = Vec::new();
    for o in reg.owners() {
        let m = reg.missing_roles(o);
        let (st, gen, bank) = match hc.round(o) { Some(r) => (r.state.name(), r.slot.gen, r.slot.bank), None => ("idle", 1, 'A') };
        owners.push(format!(r#"{{"id": "{o:08x}", "state": "{st}", "bank": "{bank}", "gen": {gen}, "missing_roles": {}}}"#, roles_json(&m)));
    }
    format!(r#"{{"stage": "S9", "mode": "{mode}", "self_heal": "{self_heal}", "host": "{}", "node_id": "{:08x}", "roles": {}, "peers_known": {}, "peers_reachable": {}, "missing_roles": {}, "owners": [{}]}}"#,
        me.host, me.node_id, roles_json(&me.roles.roles()), reg.peers().count(), reg.reachable_peers(), roles_json(&missing), owners.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_are_stable_and_normalised() {
        assert_eq!(node_id_for_host("AirHub"), node_id_for_host("airhub.local."));
        assert_ne!(node_id_for_host("airhub"), node_id_for_host("airclient"));
    }
}
