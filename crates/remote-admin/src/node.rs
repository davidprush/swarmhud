//! Target (the node being managed) and Commander (any instance sending commands).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use swarmhud_fit::{catalog, json_str, NodeFitReport, DEFAULT_MODEL};
use swarmhud_heal::cluster::{normalize_host, RoleSet};
use swarmhud_signing::sha::{ct_eq, hex, sha256};

use crate::audit::{AuditLog, AuditRecord};
use crate::{command_tag, parse_command, receipt_tag, redact, sign, split_tag, Action, Command, Link, RemoteAdminMode, TargetPolicy};
use crate::{AUDIT_CAPACITY, LOG_LINE_MAX, LOG_TAIL_MAX, MAX_TTL_MS, VERSION};

/// Engine state on a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineState { Running, Draining, Stopped }
impl EngineState {
    /// Label.
    pub fn as_str(self) -> &'static str { match self { EngineState::Running => "running", EngineState::Draining => "draining", EngineState::Stopped => "stopped" } }
}

/// A signed receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// Receipt id.
    pub receipt_id: String,
    /// Command id.
    pub command_id: String,
    /// Counter.
    pub counter: u64,
    /// HTTP-style status.
    pub status: u16,
    /// accepted or `refused:<reason>`.
    pub decision: String,
    /// Result (single-line; JSON for reads).
    pub result: String,
    /// Target host.
    pub target: String,
    /// Target boot id.
    pub target_boot: u64,
}

impl Receipt {
    fn canonical(&self) -> String {
        format!("SRR1\nversion={VERSION}\nreceipt_id={}\ncommand_id={}\ncounter={}\nstatus={}\ndecision={}\nresult={}\ntarget={}\ntarget_boot={:016x}\n",
            self.receipt_id, self.command_id, self.counter, self.status, self.decision, self.result, self.target, self.target_boot)
    }
    /// Signed bytes.
    pub fn sign(&self, key: &[u8; 32]) -> Vec<u8> {
        let c = self.canonical();
        format!("{c}tag={}\n", hex(&receipt_tag(key, c.as_bytes()))).into_bytes()
    }
    /// Verify and parse signed receipt bytes.
    pub fn verify(key: &[u8; 32], wire: &[u8]) -> Option<Receipt> {
        let (canon, tag) = split_tag(wire)?;
        if !ct_eq(&receipt_tag(key, canon), &tag) { return None; }
        let text = std::str::from_utf8(canon).ok()?;
        let mut it = text.strip_suffix('\n')?.split('\n');
        if it.next()? != "SRR1" { return None; }
        let mut f = |k: &str| it.next().and_then(|l| l.strip_prefix(k)).and_then(|l| l.strip_prefix('=')).map(str::to_string);
        if f("version")? != VERSION.to_string() { return None; }
        let r = Receipt { receipt_id: f("receipt_id")?, command_id: f("command_id")?, counter: f("counter")?.parse().ok()?, status: f("status")?.parse().ok()?,
            decision: f("decision")?, result: f("result")?, target: f("target")?, target_boot: u64::from_str_radix(&f("target_boot")?, 16).ok()? };
        (r.canonical().as_bytes() == canon).then_some(r)
    }
}

/// Target's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    /// HTTP-style status (200 accepted; 401 forged/replay/expired; 403 refused; 409 boot mismatch; 421 wrong target;
    /// 428 target confirmation needed; 400 malformed/bad args).
    pub status: u16,
    /// accepted, `refused:<reason>`, replay, expired, not opted in, ...
    pub decision: String,
    /// Signed receipt (None for forged, unenrolled, malformed or misdirected requests, which never touch a lane).
    pub receipt: Option<Vec<u8>>,
    /// This answer is the cached receipt of an exact retry.
    pub cached: bool,
}

#[derive(Clone, Debug, Default)]
struct Lane { src_boot: u64, last_issued_ms: u64, counter: u64, qhash: [u8; 32], receipt: Option<(u16, String, Vec<u8>)> }

/// The managed node.
#[derive(Clone, Debug)]
pub struct Target {
    /// Host (normalised).
    pub host: String,
    /// Boot id.
    pub boot: u64,
    key: [u8; 32],
    /// Local remote-management policy.
    pub policy: TargetPolicy,
    enrolled: BTreeSet<String>,
    lanes: BTreeMap<String, Lane>,
    /// Engine state.
    pub engine: EngineState,
    /// Running model.
    pub current_model: String,
    /// Stored default model.
    pub default_model: String,
    /// Roles.
    pub roles: RoleSet,
    roles_undo: Vec<RoleSet>,
    logs: VecDeque<String>,
    /// Fit report (S10a).
    pub fit: Option<NodeFitReport>,
    /// Audit log.
    pub audit: AuditLog,
    /// Count of real side effects (tests use it to prove at-most-once).
    pub side_effects: u64,
    /// Real engine hook (S10 pass 5): StopEngine calls it with false, StartEngine with true; Ok/Err carry the
    /// engine_state/engine_pid/engine_port/wiring detail for the signed receipt. None: node record only.
    pub engine_ctl: Option<fn(bool) -> Result<String, String>>,
    /// Live local engine port probe (S10 pass 17): detects externally started MLX engines (e.g. spawned by HUD).
    pub engine_probe: Option<fn() -> bool>,
    /// Optional GPU & load telemetry included in signed /swarm/status (S10 pass 21).
    pub telemetry: Option<crate::wire::NodeTelemetry>,
}

impl Target {
    /// New node: read-only, engine running, S3 default model.
    pub fn new(host: &str, boot: u64, key: [u8; 32], roles: RoleSet, enrolled: &[&str]) -> Target {
        Target { host: normalize_host(host), boot, key, policy: TargetPolicy::default(), enrolled: enrolled.iter().map(|h| normalize_host(h)).collect(),
            lanes: BTreeMap::new(), engine: EngineState::Running, current_model: DEFAULT_MODEL.into(), default_model: DEFAULT_MODEL.into(),
            roles, roles_undo: Vec::new(), logs: VecDeque::new(), fit: None, audit: AuditLog::new(AUDIT_CAPACITY), side_effects: 0, engine_ctl: None, engine_probe: None, telemetry: None }
    }
    /// Simulate a reboot: new boot id; lanes are cleared (counters are bound to boot ids).
    pub fn reboot(&mut self, new_boot: u64) { self.boot = new_boot; self.lanes.clear(); }
    /// Append a local log line (kept to 1,000 lines).
    pub fn log(&mut self, line: &str) { if self.logs.len() == 1000 { self.logs.pop_front(); } self.logs.push_back(line.to_string()); }
    /// Number of pending role-change undo layers.
    pub fn role_undo_depth(&self) -> usize { self.roles_undo.len() }

    /// Live engine state: if an external port probe is wired, report running whenever the configured MLX port is open.
    pub fn effective_engine(&self) -> EngineState {
        if let Some(probe) = self.engine_probe {
            let up = probe();
            if self.engine == EngineState::Draining {
                return if up { EngineState::Draining } else { EngineState::Stopped };
            }
            return if up { EngineState::Running } else { EngineState::Stopped };
        }
        self.engine
    }

    /// Status fragment for the node's signed /swarm/status JSON (fit included; no secrets).
    pub fn status_json(&self) -> String {
        let tel = self.telemetry.as_ref().map(crate::wire::NodeTelemetry::to_json_fields).unwrap_or_default();
        format!("{{\"host\":{},\"remote_admin\":{},\"log_sharing\":{},\"engine\":{},\"current_model\":{},\"default_model\":{},\"roles\":{},\"fit\":{},\"audit_len\":{},\"audit_head\":{}{tel}}}",
            json_str(&self.host), json_str(self.policy.mode.as_str()), self.policy.log_sharing, json_str(self.effective_engine().as_str()),
            json_str(&self.current_model), json_str(&self.default_model), json_str(&self.roles.to_string()),
            self.fit.as_ref().map(NodeFitReport::to_json).unwrap_or_else(|| "\"not available\"".into()), self.audit.len(), json_str(&hex(&self.audit.head())[..16]))
    }

    #[allow(clippy::too_many_arguments)] // private helper: one audit record field per argument
    fn record(&mut self, now: u64, src: &str, action: &str, args: &str, decision: &str, result: &str, receipt: &str, link: Link) {
        self.audit.append(AuditRecord { time_ms: now, src: src.into(), dst: self.host.clone(), action: action.into(), args: args.into(),
            decision: decision.into(), result: result.into(), receipt_id: receipt.into(), link: link.as_str().into() });
    }

    fn bare(&mut self, now: u64, src: &str, action: &str, status: u16, decision: &str, link: Link) -> Response {
        self.record(now, src, action, "", decision, "no receipt", "-", link);
        Response { status, decision: decision.into(), receipt: None, cached: false }
    }

    /// Handle signed command bytes that arrived on link at now_ms. target_confirm is the phrase typed on this Mac when
    /// the command asked for it (role changes).
    pub fn handle(&mut self, wire: &[u8], link: Link, now_ms: u64, target_confirm: Option<&str>) -> Response {
        let Some((canon, tag)) = split_tag(wire) else { return self.bare(now_ms, "?", "?", 400, "refused:malformed", link) };
        let Some(cmd) = parse_command(canon) else { return self.bare(now_ms, "?", "?", 400, "refused:malformed", link) };
        if !ct_eq(&command_tag(&self.key, canon), &tag) { return self.bare(now_ms, &cmd.src, cmd.action.name(), 401, "refused:forged", link); }
        // S10 pass 15: a node accepts its own validly HMAC-signed requests (self-management, e.g. swarmhud fleet start <self>).
        // Only enrolled sources (or this node itself) pass; policy (remote_admin / log_sharing) still applies in decide().
        if cmd.src != self.host && !self.enrolled.contains(&cmd.src) { return self.bare(now_ms, &cmd.src, cmd.action.name(), 403, "refused:unenrolled source", link); }
        if cmd.dst != self.host { return self.bare(now_ms, &cmd.src, cmd.action.name(), 421, "refused:wrong target", link); }
        if cmd.dst_boot != self.boot { return self.bare(now_ms, &cmd.src, cmd.action.name(), 409, "refused:boot mismatch (target rebooted; not confirmed)", link); }
        let qhash = sha256(wire);
        let lane = self.lanes.entry(cmd.src.clone()).or_default();
        if lane.counter > 0 && cmd.src_boot != lane.src_boot {
            if cmd.issued_at_ms > lane.last_issued_ms { *lane = Lane::default(); }
            else { return self.bare(now_ms, &cmd.src, cmd.action.name(), 401, "replay:old source boot", link); }
        }
        if cmd.counter == 0 || cmd.counter < lane.counter { return self.bare(now_ms, &cmd.src, cmd.action.name(), 401, "replay:stale counter", link); }
        if cmd.counter == lane.counter {
            if let Some((st, dec, bytes)) = lane.receipt.clone() {
                if ct_eq(&lane.qhash, &qhash) {
                    let rid = Receipt::verify(&self.key, &bytes).map(|r| r.receipt_id).unwrap_or_default();
                    self.record(now_ms, &cmd.src, cmd.action.name(), &cmd.action.args(), "replay:exact retry, cached receipt", &dec, &rid, link);
                    return Response { status: st, decision: dec, receipt: Some(bytes), cached: true };
                }
            }
            return self.bare(now_ms, &cmd.src, cmd.action.name(), 401, "replay:conflicting bytes on same counter", link);
        }
        if now_ms > cmd.expires_at_ms || cmd.expires_at_ms.saturating_sub(cmd.issued_at_ms) > MAX_TTL_MS {
            return self.bare(now_ms, &cmd.src, cmd.action.name(), 401, "expired", link);
        }
        *lane = Lane { src_boot: cmd.src_boot, last_issued_ms: cmd.issued_at_ms, counter: cmd.counter, qhash, receipt: None };
        let (status, decision, result) = self.decide(&cmd, target_confirm);
        let receipt = Receipt { receipt_id: hex(&sha256(&[&qhash[..], &self.boot.to_be_bytes()].concat()))[..16].to_string(),
            command_id: cmd.command_id.clone(), counter: cmd.counter, status, decision: decision.clone(), result: result.replace(['\n', '\r'], " "),
            target: self.host.clone(), target_boot: self.boot };
        let bytes = receipt.sign(&self.key);
        if let Some(l) = self.lanes.get_mut(&cmd.src) { l.receipt = Some((status, decision.clone(), bytes.clone())); }
        let shown = if cmd.action.is_mutating() { result.as_str() } else { "read" };
        self.record(now_ms, &cmd.src, cmd.action.name(), &cmd.action.args(), &decision, shown, &receipt.receipt_id, link);
        Response { status, decision, receipt: Some(bytes), cached: false }
    }

    fn decide(&mut self, cmd: &Command, confirm: Option<&str>) -> (u16, String, String) {
        let a = &cmd.action;
        if !a.is_mutating() {
            let body = match a {
                Action::Status => self.status_json(),
                Action::Roles => format!("{{\"roles\":{}}}", json_str(&self.roles.to_string())),
                Action::EngineState => format!("{{\"engine\":{}}}", json_str(self.effective_engine().as_str())),
                Action::CurrentModel => format!("{{\"current_model\":{},\"default_model\":{}}}", json_str(&self.current_model), json_str(&self.default_model)),
                Action::FitReport => self.fit.as_ref().map(NodeFitReport::to_json).unwrap_or_else(|| "{\"fit\":\"not available\"}".into()),
                Action::Logs { lines } => {
                    if !self.policy.log_sharing { return (403, "refused:log sharing off on target".into(), String::new()); }
                    let n = (*lines as usize).min(LOG_TAIL_MAX);
                    let tail: Vec<String> = self.logs.iter().skip(self.logs.len().saturating_sub(n)).map(|l| json_str(&redact(l))).collect();
                    format!("{{\"lines\":[{}],\"max\":{LOG_TAIL_MAX},\"line_max\":{LOG_LINE_MAX}}}", tail.join(","))
                }
                _ => unreachable!("read-only actions only"),
            };
            return (200, "accepted".into(), body);
        }
        if self.policy.mode != RemoteAdminMode::Manage { return (403, "refused:not opted in (remote_admin=read)".into(), String::new()); }
        let want = a.phrase(&self.host).unwrap_or_default();
        if cmd.phrase != want { return (403, "refused:commanding Mac phrase missing or wrong".into(), String::new()); }
        if a.needs_target_confirm() && confirm != Some(want.as_str()) { return (428, "refused:needs typed confirmation on target".into(), String::new()); }
        let mut effect = true;
        let result = match a {
            Action::Drain => match self.engine {
                EngineState::Running => { self.engine = EngineState::Draining; "draining".to_string() }
                EngineState::Draining => { effect = false; "already draining".into() }
                EngineState::Stopped => { effect = false; "engine stopped: nothing to drain".into() }
            },
            Action::StartEngine | Action::StopEngine if self.engine_ctl.is_some() => {
                let start = matches!(a, Action::StartEngine);
                match (self.engine_ctl.unwrap_or(|_| Err(String::new())))(start) {
                    Ok(d) => { self.engine = if start { EngineState::Running } else { EngineState::Stopped }; format!("{} {d}", if start { "started" } else { "stopped" }) }
                    Err(d) => return (500, format!("failed:engine {}{}", if start { "start" } else { "stop" }, if d.contains("wiring=unconfigured") { " wiring=unconfigured" } else { "" }), d),
                }
            }
            Action::StartEngine => if self.engine == EngineState::Running { effect = false; "already running".into() } else { self.engine = EngineState::Running; "started".into() },
            Action::StopEngine => if self.engine == EngineState::Stopped { effect = false; "already stopped".into() } else { self.engine = EngineState::Stopped; "stopped".into() },
            Action::RestartEngine => { self.engine = EngineState::Running; "restarted".into() }
            Action::SwitchModel { model, make_default } => {
                if !catalog(true).iter().any(|s| s.id == model) { return (400, "refused:unknown model".into(), String::new()); }
                if self.current_model == *model && (!make_default || self.default_model == *model) { effect = false; format!("already on {model}") }
                else {
                    self.current_model = model.clone();
                    if *make_default { self.default_model = model.clone(); format!("switched to {model}; default now {model}") }
                    else { format!("switched to {model}; default unchanged ({})", self.default_model) }
                }
            }
            Action::ChangeRoles { roles } => {
                if *roles == self.roles { effect = false; format!("already {roles}") }
                else { self.roles_undo.push(self.roles); self.roles = *roles; format!("roles now {roles}") }
            }
            Action::UndoRoleChange => match self.roles_undo.pop() {
                Some(r) => { self.roles = r; format!("roles restored to {r}") }
                None => { effect = false; "no role change to undo".into() }
            },
            _ => unreachable!("mutating actions only"),
        };
        if effect { self.side_effects += 1; }
        (200, "accepted".into(), result)
    }
}

/// Why a command was not issued (nothing sent, no counter used).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueError {
    /// Typed phrase on the commanding Mac did not match.
    PhraseMismatch { expected: String },
    /// Bad host or args.
    BadArgs,
    /// No such peer.
    NotAPeer,
}

/// A signed command ready to send (the bytes never change across retries and links).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedCommand {
    /// The record.
    pub command: Command,
    /// Signed bytes.
    pub bytes: Vec<u8>,
}

/// What a link did with the bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Target answered.
    Reply(Response),
    /// Link down or host unreachable on this link (not sent).
    LinkDown,
    /// Sent, but no answer in time (the target may have run it).
    Timeout,
}

/// Transport seam (UDP/HTTP in Pass 2; a simulator in tests).
pub trait Network {
    /// Deliver bytes to dst over one link.
    fn deliver(&mut self, dst: &str, link: Link, bytes: &[u8], now_ms: u64) -> Delivery;
}

/// Result of sending one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Signed receipt verified: accepted.
    Confirmed { receipt: Receipt, link: Link },
    /// Target refused (with a signed receipt, or an unsigned refusal for forged/unenrolled/boot-mismatch).
    Refused { status: u16, reason: String, link: Link },
    /// Sent but no receipt on any link: outcome unknown; target status read afterwards (None if that failed too).
    Unknown { target_status: Option<String> },
    /// No link reached the target; nothing queued.
    Offline,
}

/// Any SwarmHUD instance sending commands.
#[derive(Clone, Debug)]
pub struct Commander {
    /// Host (normalised).
    pub host: String,
    /// Boot id.
    pub boot: u64,
    key: [u8; 32],
    peers: BTreeSet<String>,
    counters: BTreeMap<String, u64>,
    /// Audit log of sent commands and receipts.
    pub audit: AuditLog,
    /// The last answer was the target's cached receipt (exact retry).
    pub last_cached: bool,
}

impl Commander {
    /// New commander for host with these peers.
    pub fn new(host: &str, boot: u64, key: [u8; 32], peers: &[&str]) -> Commander {
        Commander { host: normalize_host(host), boot, key, peers: peers.iter().map(|p| normalize_host(p)).collect(), counters: BTreeMap::new(), audit: AuditLog::new(AUDIT_CAPACITY), last_cached: false }
    }
    /// Peers.
    pub fn peers(&self) -> impl Iterator<Item = &String> { self.peers.iter() }
    /// Last counter used towards dst.
    pub fn counter(&self, dst: &str) -> u64 { self.counters.get(&normalize_host(dst)).copied().unwrap_or(0) }

    /// Build and sign a command. Mutating actions need the exact typed phrase; nothing is sent here.
    pub fn issue(&mut self, dst: &str, dst_boot: u64, action: Action, typed: Option<&str>, now_ms: u64, ttl_ms: u64) -> Result<SignedCommand, IssueError> {
        let dst = normalize_host(dst);
        if !self.peers.contains(&dst) { return Err(IssueError::NotAPeer); }
        let phrase = match action.phrase(&dst) {
            Some(p) => { if typed != Some(p.as_str()) { return Err(IssueError::PhraseMismatch { expected: p }); } p }
            None => String::new(),
        };
        let counter = self.counter(&dst) + 1;
        let id_src = format!("{}\0{}\0{:016x}\0{counter}", self.host, dst, self.boot);
        let command = Command { version: VERSION, command_id: hex(&sha256(id_src.as_bytes()))[..16].to_string(), action, src: self.host.clone(), dst: dst.clone(),
            src_boot: self.boot, dst_boot, counter, issued_at_ms: now_ms, expires_at_ms: now_ms + ttl_ms.min(MAX_TTL_MS), phrase };
        if !command.well_formed() || Action::parse(command.action.name(), &command.action.args()).as_ref() != Some(&command.action) { return Err(IssueError::BadArgs); }
        self.counters.insert(dst, counter);
        let bytes = sign(&self.key, &command);
        Ok(SignedCommand { command, bytes })
    }

    fn note(&mut self, now: u64, c: &Command, decision: &str, result: &str, receipt: &str, link: &str) {
        self.audit.append(AuditRecord { time_ms: now, src: self.host.clone(), dst: c.dst.clone(), action: c.action.name().into(), args: c.action.args(),
            decision: decision.into(), result: result.into(), receipt_id: receipt.into(), link: link.into() });
    }

    fn try_links(&mut self, net: &mut dyn Network, sc: &SignedCommand, now_ms: u64) -> (Option<Outcome>, bool) {
        let mut timed_out = false;
        for link in Link::ORDER {
            match net.deliver(&sc.command.dst, link, &sc.bytes, now_ms) {
                Delivery::LinkDown => { self.note(now_ms, &sc.command, "link down", "failover", "-", link.as_str()); }
                Delivery::Timeout => { timed_out = true; self.note(now_ms, &sc.command, "sent, no receipt", "failover with identical bytes", "-", link.as_str()); }
                Delivery::Reply(r) => {
                    self.last_cached = r.cached;
                    let rc = r.receipt.as_deref().and_then(|b| Receipt::verify(&self.key, b))
                        .filter(|x| x.command_id == sc.command.command_id && x.counter == sc.command.counter && x.target == sc.command.dst);
                    let out = match rc {
                        Some(rc) if rc.status == 200 => { self.note(now_ms, &sc.command, "receipt", &rc.result, &rc.receipt_id, link.as_str()); Outcome::Confirmed { receipt: rc, link } }
                        Some(rc) => { self.note(now_ms, &sc.command, "receipt refused", &rc.decision, &rc.receipt_id, link.as_str()); Outcome::Refused { status: rc.status, reason: rc.decision, link } }
                        None => { self.note(now_ms, &sc.command, "refused (unsigned)", &r.decision, "-", link.as_str()); Outcome::Refused { status: r.status, reason: r.decision, link } }
                    };
                    return (Some(out), timed_out);
                }
            }
        }
        (None, timed_out)
    }

    /// Send a signed command: Thunderbolt, then Ethernet, then Wi-Fi, always the identical bytes. No receipt on any
    /// link -> UNKNOWN plus a status read (target_boot is used for that read); never re-issued with a new counter for
    /// the same action, never queued.
    pub fn send(&mut self, net: &mut dyn Network, sc: &SignedCommand, now_ms: u64) -> Outcome {
        self.note(now_ms, &sc.command, "sent", &format!("counter {}", sc.command.counter), "-", "-");
        match self.try_links(net, sc, now_ms) {
            (Some(o), _) => o,
            (None, false) => { self.note(now_ms, &sc.command, "offline", "not queued", "-", "-"); Outcome::Offline }
            (None, true) => {
                let status = match self.issue(&sc.command.dst, sc.command.dst_boot, Action::Status, None, now_ms, MAX_TTL_MS) {
                    Ok(probe) => match self.try_links(net, &probe, now_ms) { (Some(Outcome::Confirmed { receipt, .. }), _) => Some(receipt.result), _ => None },
                    Err(_) => None,
                };
                self.note(now_ms, &sc.command, "unknown", if status.is_some() { "no receipt; target status read" } else { "no receipt; status unreadable" }, "-", "-");
                Outcome::Unknown { target_status: status }
            }
        }
    }
}

#[cfg(test)]
mod p17_probe_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    static PROBE_UP: AtomicBool = AtomicBool::new(false);
    fn test_probe() -> bool { PROBE_UP.load(Ordering::Relaxed) }

    #[test]
    fn engine_probe_overrides_stopped_when_listener_is_up() {
        let mut t = Target::new("node-a", 1, [7u8; 32], RoleSet::parse("Owner").unwrap(), &["node-b"]);
        t.engine = EngineState::Stopped;
        t.engine_probe = Some(test_probe);
        PROBE_UP.store(false, Ordering::Relaxed);
        assert_eq!(t.effective_engine(), EngineState::Stopped);
        assert!(t.status_json().contains("\"engine\":\"stopped\""));
        PROBE_UP.store(true, Ordering::Relaxed);
        assert_eq!(t.effective_engine(), EngineState::Running);
        assert!(t.status_json().contains("\"engine\":\"running\""));
    }
}
